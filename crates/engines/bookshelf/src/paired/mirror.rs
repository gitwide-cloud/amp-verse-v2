//! Server change cursors and a durable, profile-scoped metadata mirror.
use super::*;

pub(super) fn install(db: &Connection) -> R<()> {
    db.execute_batch("
    CREATE TABLE IF NOT EXISTS shelf_access(id INTEGER PRIMARY KEY,generation INTEGER);
    INSERT OR IGNORE INTO shelf_access VALUES(1,0);
    CREATE TABLE IF NOT EXISTS shelf_authority(id INTEGER PRIMARY KEY, token TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shelf_epoch(id INTEGER PRIMARY KEY, salt TEXT);
    INSERT OR IGNORE INTO shelf_epoch VALUES(1,hex(randomblob(16)));
    CREATE TABLE IF NOT EXISTS shelf_revision(
        rev INTEGER PRIMARY KEY AUTOINCREMENT, peer TEXT NOT NULL, id TEXT NOT NULL, UNIQUE(peer,id));

    CREATE INDEX IF NOT EXISTS shelf_revision_id ON shelf_revision(id);
    INSERT OR IGNORE INTO shelf_revision(peer,id) SELECT '',id FROM books
        WHERE NOT EXISTS (SELECT 1 FROM shelf_revision);
    CREATE TRIGGER IF NOT EXISTS shelf_revision_add AFTER INSERT ON books BEGIN
        DELETE FROM shelf_revision WHERE peer='' AND id=NEW.id;
        INSERT INTO shelf_revision(peer,id) VALUES('',NEW.id);
    END;
    CREATE TRIGGER IF NOT EXISTS shelf_revision_update AFTER UPDATE ON books
        WHEN OLD.data IS NOT NEW.data OR OLD.tracks IS NOT NEW.tracks BEGIN
        DELETE FROM shelf_revision WHERE peer='' AND id=NEW.id;
        INSERT INTO shelf_revision(peer,id) VALUES('',NEW.id);
    END;
    CREATE TRIGGER IF NOT EXISTS shelf_revision_delete AFTER DELETE ON books BEGIN
        DELETE FROM shelf_revision WHERE id=OLD.id;
        INSERT INTO shelf_revision(peer,id) VALUES('',OLD.id);
    END;
    CREATE TRIGGER IF NOT EXISTS shelf_revision_progress AFTER INSERT ON shelf_peers
        WHEN json_type(NEW.state,'$.updated') IS NOT NULL BEGIN
        DELETE FROM shelf_revision WHERE peer=NEW.peer AND id=NEW.id;
        INSERT INTO shelf_revision(peer,id) VALUES(NEW.peer,NEW.id);
    END;
    CREATE TABLE IF NOT EXISTS shelf_mirror(id TEXT PRIMARY KEY, data TEXT NOT NULL, search TEXT NOT NULL,kind TEXT NOT NULL,finished INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS shelf_mirror_token ON shelf_mirror(json_extract(data,'$._token'));
    CREATE INDEX IF NOT EXISTS shelf_mirror_search ON shelf_mirror(search,id,kind,finished);
    CREATE TABLE IF NOT EXISTS shelf_checkpoint(singleton INTEGER PRIMARY KEY,source TEXT,name TEXT,scope TEXT,cursor INTEGER,profile TEXT);
    CREATE TEMP VIEW IF NOT EXISTS shelf_revoked AS
      SELECT s.id FROM shelf_peers s WHERE json_extract(s.state,'$.offline')='done'
      AND NOT EXISTS(SELECT 1 FROM shelf_mirror m JOIN shelf_checkpoint c ON c.source=s.peer
        WHERE m.id=s.id AND json_extract(s.state,'$.owner') IS json_extract(m.data,'$.owner'));
    ").map_err(fail)
}

pub(super) fn changes(db: &Connection, p: &V, peer: &str, view: Option<&str>) -> R<V> {
    let epoch: String = db
        .query_row("SELECT salt FROM shelf_epoch WHERE id=1", [], |r| r.get(0))
        .map_err(fail)?;
    let scope = format!(
        "{:x}",
        Sha256::digest(
            json!([epoch, peer, p["_limits"], p["_ratings"], p["_hidden_hash"]]).to_string()
        )
    );
    let since = if p["scope"] == scope {
        p["cursor"].as_i64().filter(|&n| n >= 0).ok_or_else(bad)?
    } else {
        0
    };
    // Read both global book edits and this listener's progress in revision order.
    let mut q=db.prepare_cached("SELECT rev,id FROM shelf_revision NOT INDEXED WHERE peer IN ('',?) AND rev>? ORDER BY rev LIMIT 257").map_err(fail)?;
    let rows = q
        .query_map((peer, since), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(fail)?;
    let mut cursor = since;
    let mut books = Vec::new();
    let mut removed = Vec::new();
    let mut more = false;
    let mut size = 0;
    for (i, row) in rows.enumerate() {
        if i == 256 || size > 256 * 1024 {
            more = true;
            break;
        }
        let (rev, key) = row.map_err(fail)?;
        cursor = rev;
        if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        // A removal must not disclose a hidden book's raw ID.
        let token = || format!("{:x}", Sha256::digest(format!("{epoch}:{peer}:{key}")));
        if let Some(mut book) = shared_row(db, &key, p, peer, view)? {
            book["_token"] = json!(token());
            book["cover"] = V::Null;
            size += serde_json::to_vec(&book).map_err(fail)?.len();
            books.push(book);
        } else if p["scope"] == scope && p["initial"] != true {
            removed.push(token());
        }
    }
    Ok(
        json!({"scope":scope,"cursor":cursor,"more":more,"books":books,"removed":removed,"view_profile":view}),
    )
}

#[derive(Default)]
pub(super) struct Pull {
    pub source: String,
    scope: String,
    pub cursor: i64,
    generation: i64,
    first: bool,
    initial: bool,
    profile: String,
}
fn generation(db: &Connection) -> R<i64> {
    db.query_row("SELECT generation FROM shelf_access WHERE id=1", [], |r| {
        r.get(0)
    })
    .map_err(fail)
}
pub(super) fn clear(db: &Connection) -> R<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
        UPDATE shelf_access SET generation=generation+1 WHERE id=1;
        DELETE FROM shelf_checkpoint; DELETE FROM shelf_mirror; COMMIT;",
    )
    .map_err(fail)
}
impl Pull {
    pub fn open(db: &Connection) -> R<Self> {
        db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS incoming(id TEXT PRIMARY KEY,data TEXT,search TEXT);DELETE FROM incoming;").map_err(fail)?;
        let mut state = db
            .query_row(
                "SELECT source,scope,cursor,profile FROM shelf_checkpoint",
                [],
                |r| {
                    Ok(Self {
                        source: r.get(0)?,
                        scope: r.get(1)?,
                        cursor: r.get(2)?,
                        profile: r.get(3)?,
                        ..Self::default()
                    })
                },
            )
            .optional()
            .map_err(fail)?
            .unwrap_or_default();
        state.first = true;
        state.initial = state.source.is_empty();
        state.generation = generation(db)?;
        Ok(state)
    }
    pub fn request(&self, offset: u64) -> V {
        json!({"op":"list","catalog_api":1,"offset":offset,"scope":self.scope,"cursor":self.cursor,"initial":self.initial})
    }
    pub fn accept(&mut self, db: &Connection, page: &V, source: &str) -> R<()> {
        let scope = page["scope"].as_str().unwrap_or("");
        let profile = page["view_profile"].as_str().unwrap_or("");
        let changed = self.source != source || self.scope != scope || self.profile != profile;
        if changed || (self.first && scope.is_empty()) {
            if !self.first || generation(db)? != self.generation {
                return Err(bad());
            }
            if !self.source.is_empty() {
                clear(db)?;
                self.generation += 1;
            }
            self.initial = true;
            self.cursor = 0;
            self.source = source.into();
            self.scope = scope.into();
            self.profile = profile.into();
        }
        self.first = false;
        if !scope.is_empty() {
            let cursor = page["cursor"].as_i64().ok_or_else(bad)?;
            if cursor < self.cursor || (page["more"] == true && cursor == self.cursor) {
                return Err(bad());
            }
            self.cursor = cursor;
        }
        if let Some(keys) = page["removed"].as_array() {
            let mut del = db
                .prepare_cached("INSERT OR REPLACE INTO incoming(id) SELECT id FROM shelf_mirror WHERE json_extract(data,'$._token')=?1 UNION SELECT id FROM incoming WHERE json_extract(data,'$._token')=?1")
                .map_err(fail)?;
            for key in keys {
                del.execute([key.as_str().ok_or_else(bad)?]).map_err(fail)?;
            }
        }
        Ok(())
    }
    pub fn stage(db: &Connection, book: &V) -> R<()> {
        let key = id(book)?;
        shelf::validate(book, key).map_err(|_| bad())?;
        let text = ["title", "author", "series", "narrator"]
            .map(|k| book[k].as_str().unwrap_or(""))
            .join(" ")
            .to_lowercase();
        db.prepare_cached("INSERT OR REPLACE INTO incoming VALUES(?,?,?)")
            .map_err(fail)?
            .execute((key, book.to_string(), text))
            .map_err(fail)?;
        Ok(())
    }
    pub fn publish(&self, db: &mut Connection, name: &str) -> R<()> {
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(fail)?;
        if generation(&tx)? != self.generation {
            return Err(bad());
        }
        tx.execute_batch("DELETE FROM shelf_mirror WHERE id IN (SELECT id FROM incoming WHERE data IS NULL);
            INSERT OR REPLACE INTO shelf_mirror SELECT id,data,search,coalesce(json_extract(data,'$.kind'),''),coalesce(json_extract(data,'$.finished'),0) FROM incoming WHERE data IS NOT NULL;").map_err(fail)?;
        tx.execute(
            "INSERT OR REPLACE INTO shelf_checkpoint VALUES(1,?,?,?,?,?)",
            (&self.source, name, &self.scope, self.cursor, &self.profile),
        )
        .map_err(fail)?;
        tx.commit().map_err(fail)
    }
}
pub(crate) fn revoked(db: &Connection, key: &str) -> bool {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM shelf_revoked WHERE id=?)",
        [key],
        |r| r.get(0),
    )
    .unwrap_or(true)
}
pub(crate) fn contains(db: &Connection, key: &str) -> bool {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM shelf_mirror WHERE id=?)",
        [key],
        |r| r.get(0),
    )
    .unwrap_or(false)
}
pub(super) fn source(db: &Connection) -> R<Option<String>> {
    db.query_row("SELECT source FROM shelf_checkpoint", [], |r| r.get(0))
        .optional()
        .map_err(fail)
}
pub(super) fn read(db: &Connection, p: &V) -> R<V> {
    let Some((src, name)) = db
        .query_row("SELECT source,name FROM shelf_checkpoint", [], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()
        .map_err(fail)?
    else {
        return Ok(V::Null);
    };
    let query = p["query"].as_str().unwrap_or("").trim().to_lowercase();
    let offset = p["offset"].as_i64().unwrap_or(0);
    let limit = p["limit"].as_i64().unwrap_or(100);
    if offset < 0 || !(1..=500).contains(&limit) {
        return Err(bad());
    }
    let kind = p["kind"].as_str().unwrap_or("all");
    let exclude = p["exclude_local"] == true;
    // Filter the effective progress before COUNT and LIMIT. A stream may have a
    // newer local position awaiting the next sync, scoped to this server/profile.
    let status = p["status"].as_str().unwrap_or("any");
    let mut filter = String::from("FROM shelf_mirror AS m INDEXED BY shelf_mirror_search ");
    if status != "any" {
        filter.push_str("LEFT JOIN shelf_peers AS s ON s.peer=?4 AND s.id=m.id
          AND json_type(s.state,'$.pending')='object'
          AND (json_type(s.state,'$.owner') IS NULL OR json_extract(s.state,'$.owner') IS json_extract(m.data,'$.owner')) ");
    }
    filter.push_str(
        "WHERE (?1='' OR instr(search,?1)>0)
          AND (?2='all' OR kind=?2 OR (?2='finished' AND finished=1))
          AND (NOT ?3 OR m.id NOT IN (SELECT id FROM books EXCEPT SELECT id FROM shelf_revoked))",
    );
    if status != "any" {
        filter.push_str(" AND CASE
           WHEN coalesce(json_extract(s.state,'$.pending.finished'),m.finished) THEN 'done'
           WHEN coalesce(json_extract(s.state,'$.pending.position'),json_extract(m.data,'$.position'),0)>0 THEN 'going'
           ELSE 'new' END = ?5");
    } else {
        filter.push_str(" AND ?4 IS NOT NULL AND ?5='any'");
    }
    let total: i64 = db
        .prepare_cached(&format!("SELECT count(*) {filter}"))
        .map_err(fail)?
        .query_row((&query, kind, exclude, &src, status), |r| r.get(0))
        .map_err(fail)?;
    let mut q = db
        .prepare_cached(&format!(
            "SELECT data {filter} ORDER BY search,m.id LIMIT ?6 OFFSET ?7"
        ))
        .map_err(fail)?;
    let mut books = Vec::new();
    for row in q
        .query_map((&query, kind, exclude, &src, status, limit, offset), |r| {
            r.get::<_, String>(0)
        })
        .map_err(fail)?
    {
        let mut b: V = serde_json::from_str(&row.map_err(fail)?).map_err(fail)?;
        b.as_object_mut().ok_or_else(bad)?.remove("_token");
        let state = read_state(db, &src, id(&b)?)?;
        let same_owner = state.get("owner").is_none() || state["owner"] == b["owner"];
        let offline = if same_owner {
            state["offline"].as_str().unwrap_or("none")
        } else {
            "none"
        };
        b["offline"] = json!(offline);
        b["got"] = json!(if same_owner {
            state["got"].as_u64().unwrap_or_default()
        } else {
            0
        });
        b["here"] = json!(offline == "done");
        if same_owner && state["pending"].is_object() {
            b["position"] = state["pending"]["position"].clone();
            b["last_played"] = state["pending"]["updated"].clone();
            b["finished"] = state["pending"]["finished"].clone();
        }
        cover::ensure(&mut b);
        books.push(b);
    }
    let next = offset + books.len() as i64;
    Ok(json!({"name":name,"books":books,"total":total,"next":(next<total).then_some(next)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn database(path: &Path) -> Connection {
        let db = Connection::open(path).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS books(id TEXT PRIMARY KEY,data TEXT,tracks TEXT);",
        )
        .unwrap();
        super::super::install(&db).unwrap();
        db
    }
    fn sync(
        host: &Connection,
        local: &mut Connection,
        profile: &str,
        limit: &str,
    ) -> (usize, usize) {
        let mut pull = Pull::open(local).unwrap();
        let mut changed = 0;
        let mut removed = 0;
        loop {
            let mut req = pull.request(0);
            req["device"] = json!("fixture");
            req["profile"] = json!(profile);
            req["_limits"] = json!({"max_rating":limit});
            let page = share(host, &req).unwrap();
            pull.accept(local, &page, &"a".repeat(64)).unwrap();
            let rows = page["books"].as_array().unwrap();
            changed += rows.len();
            removed += page["removed"].as_array().unwrap().len();
            for book in rows {
                Pull::stage(local, book).unwrap()
            }
            if page["more"] == false {
                break;
            }
        }
        pull.publish(local, "Test server").unwrap();
        (changed, removed)
    }
    #[test]
    fn status_pages_include_short_streams_and_pending_progress_only_for_current_owner() {
        let mut local = database(Path::new(":memory:"));
        let host = database(Path::new(":memory:"));
        host.execute_batch(r#"WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<100)
            INSERT INTO books SELECT printf('%064x',x),json_object('book',json_object('title',printf('Book %05d',x),'kind','audiobook','author','Author','duration',1500,'rating','adult','locked',json('false'))),'[]' FROM n;"#).unwrap();
        assert_eq!(sync(&host, &mut local, "reader", "adult"), (100, 0));
        local.execute_batch("UPDATE shelf_mirror SET data=json_set(data,'$.position',9) WHERE id=printf('%064x',98);").unwrap();
        let owner =
            read(&local, &json!({"query":"Book 00099"})).unwrap()["books"][0]["owner"].clone();
        for (n, who) in [(99, owner), (100, json!("another profile"))] {
            save(
                &local,
                &"a".repeat(64),
                &format!("{n:064x}"),
                &json!({"owner":who,"pending":{"position":3,"finished":false}}),
            )
            .unwrap();
        }
        let page = read(
            &local,
            &json!({"status":"going","kind":"audiobook","limit":1,"exclude_local":true}),
        )
        .unwrap();
        assert_eq!(page["total"], 2);
        assert_eq!(page["next"], 1);
        assert_eq!(page["books"][0]["position"], 9);
        let next = read(&local, &json!({"status":"going","offset":1})).unwrap();
        assert_eq!(next["books"][0]["position"], 3);
        assert!(next["next"].is_null());
        assert_eq!(read(&local, &json!({"status":"new"})).unwrap()["total"], 98);
    }
    #[test]
    fn mirror_cold_restart_delta_and_revocation() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("client.db");
        let mut local = database(&path);
        let host = database(Path::new(":memory:"));
        host.execute_batch(r#"WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<50000)
            INSERT INTO books SELECT printf('%064x',x),json_object('book',json_object('title',printf('Book %05d',x),'author','Author','duration',1500,'rating','adult','locked',json('false'))),'[]' FROM n;"#).unwrap();
        assert_eq!(sync(&host, &mut local, "reader", "adult"), (50000, 0));
        assert_eq!(sync(&host, &mut local, "reader", "adult"), (0, 0));
        drop(local);
        let mut local = database(&path);
        let started = Instant::now();
        let last = read(&local, &json!({"query":"book 50000"})).unwrap();
        let elapsed = started.elapsed();
        eprintln!("50k offline book search {elapsed:?}");
        assert!(elapsed.as_millis() < 200, "{elapsed:?}");
        assert_eq!(last["total"], 1);
        assert_eq!(last["books"][0]["title"], "Book 50000");
        assert_eq!(
            read(&local, &json!({"offset":49990})).unwrap()["books"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
        host.execute_batch("UPDATE books SET data=json_set(data,'$.book.title','Renamed') WHERE id=printf('%064x',10);
            DELETE FROM books WHERE id=printf('%064x',11);").unwrap();
        assert_eq!(sync(&host, &mut local, "reader", "adult"), (1, 1));
        assert_eq!(
            read(&local, &json!({"query":"Renamed"})).unwrap()["total"],
            1
        );
        assert_eq!(read(&local, &json!({})).unwrap()["total"], 49999);
        let old = Pull::open(&local).unwrap();
        clear(&local).unwrap();
        assert!(old.publish(&mut local, "Old profile").is_err());
        assert_eq!(sync(&host, &mut local, "child", "all"), (0, 0));
        assert_eq!(read(&local, &json!({})).unwrap()["total"], 0);
    }
}
