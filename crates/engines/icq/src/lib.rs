//! Private server-side messaging. Only the server may assemble the envelope
//! from its authenticated session and current AMP profile records. Forward only
//! the client's input field. Never pass client-supplied profiles to this engine.
mod accounts;
mod albums;
mod folder;
mod forum;
mod transfer;
use amp_engine_sdk::*;
use async_trait::async_trait;
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Default)]
pub struct Icq(
    Option<Connection>,
    Option<tokio::task::JoinHandle<()>>,
    accounts::Accounts,
);

#[derive(Deserialize)]
struct Profile {
    id: String,
    name: String,
    child: bool,
    parents: Vec<String>,
    #[serde(default)]
    provisional: bool,
    #[serde(default)]
    admin: bool,
}

impl Profile {
    fn valid(&self) -> bool {
        !self.provisional && !self.id.trim().is_empty() && !self.name.trim().is_empty()
    }
    fn permits(&self, signer: Option<String>) -> bool {
        !self.child || signer.is_some_and(|id| self.parents.contains(&id))
    }
}

#[derive(Deserialize)]
struct EnvelopeData {
    actor: Profile,
    peer: Option<Profile>,
    child: Option<Profile>,
    #[serde(default)]
    input: Value,
}

fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the contact, message or offer.")
}
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "This action needs authorization.")
}
fn failed(_: rusqlite::Error) -> ApiError {
    ApiError::new(ErrorCode::Failed, "Could not access the message store.")
}

#[async_trait]
impl Engine for Icq {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "icq".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: "request accept decline approve contacts send history forum offer respond upload download received folder integrations albums album_add album_remove"
                .split_whitespace()
                .map(|name| {
                    let mut spec = MethodSpec::local(name);
                    spec.allowed = vec![OriginKind::Engine];
                    spec
                })
                .chain(accounts::Accounts::methods())
                .collect(),
            module: None,
            topics: vec!["icq.profiles".into()],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        std::fs::create_dir_all(ctx.data_dir())
            .map_err(|_| ApiError::new(ErrorCode::Failed, "Could not open the message folder."))?;
        accounts::migrate(&ctx)?;
        let db = Connection::open(ctx.data_dir().join("icq.sqlite")).map_err(failed)?;
        install(&db).map_err(failed)?;
        transfer::expire(&db).map_err(failed)?;
        std::fs::create_dir_all(ctx.data_dir().join("hosted")).map_err(|_| denied())?;
        let path = ctx.data_dir().join("icq.sqlite");
        self.1 = Some(tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                let Ok(db) = Connection::open(&path) else {
                    continue;
                };
                if transfer::install(&db).is_ok() {
                    let _ = transfer::expire(&db);
                }
            }
        }));
        self.0 = Some(db);
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        if accounts::profiles::METHODS.contains(&req.method.as_str()) {
            return self.2.handle(ctx, req).await;
        }
        match self.dispatch(req) {
            Ok(data) => Outcome::Ok(data),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        if let Some(task) = self.1.take() {
            task.abort();
            let _ = task.await;
        }
        self.0 = None;
    }
}

fn install(db: &Connection) -> rusqlite::Result<()> {
    transfer::install(db)?;
    folder::install(db)?;
    db.execute_batch("
    PRAGMA foreign_keys=ON;
    CREATE TABLE IF NOT EXISTS integrations(
      id INTEGER PRIMARY KEY CHECK(id=1), immich INTEGER NOT NULL, origin TEXT NOT NULL,
      google INTEGER NOT NULL, allow_share INTEGER NOT NULL);
    INSERT OR IGNORE INTO integrations VALUES(1,0,'',0,0);
    CREATE TABLE IF NOT EXISTS albums(
      id INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT NOT NULL, title TEXT NOT NULL,
      url TEXT NOT NULL, provider TEXT NOT NULL, origin TEXT NOT NULL,
      created INTEGER NOT NULL DEFAULT(unixepoch()));
    CREATE TABLE IF NOT EXISTS contacts(
      id INTEGER PRIMARY KEY AUTOINCREMENT, sender TEXT NOT NULL, recipient TEXT NOT NULL,
      accepted INTEGER NOT NULL DEFAULT 0, sender_parent TEXT, recipient_parent TEXT);
    CREATE UNIQUE INDEX IF NOT EXISTS pair ON contacts(min(sender,recipient),max(sender,recipient));
    CREATE INDEX IF NOT EXISTS outgoing ON contacts(sender);
    CREATE INDEX IF NOT EXISTS incoming ON contacts(recipient);
    CREATE TABLE IF NOT EXISTS messages(
      id INTEGER PRIMARY KEY AUTOINCREMENT, contact INTEGER REFERENCES contacts(id) ON DELETE SET NULL,
      board INTEGER NOT NULL, sender TEXT NOT NULL, name TEXT NOT NULL, body TEXT NOT NULL,
      bytes INTEGER, accepted INTEGER, created INTEGER NOT NULL DEFAULT(unixepoch()));
    CREATE TABLE IF NOT EXISTS seen(
      profile TEXT NOT NULL, thread INTEGER NOT NULL, last INTEGER NOT NULL,
      PRIMARY KEY(profile,thread));
    CREATE INDEX IF NOT EXISTS thread ON messages(board,contact,id);
    ")?;
    forum::install(db)
}

impl Icq {
    fn dispatch(&self, req: Request) -> Result<Value, ApiError> {
        if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
            return Err(denied());
        }
        let EnvelopeData {
            actor,
            peer,
            child,
            input,
        } = serde_json::from_value(req.params).map_err(|_| bad())?;
        if !actor.valid()
            || peer
                .as_ref()
                .is_some_and(|p| !p.valid() || (p.id == actor.id && req.method != "approve"))
        {
            return Err(denied());
        }
        let db = self.0.as_ref().ok_or_else(denied)?;
        let me = &actor.id;
        let method = req.method.as_str();
        if matches!(
            method,
            "integrations" | "albums" | "album_add" | "album_remove"
        ) {
            return albums::handle(db, &actor, method, input);
        }
        if method == "forum" {
            return forum::handle(db, &actor, &input);
        }
        if method == "contacts" && input["unread"] == true && child.is_none() {
            let mut stmt = db.prepare(
                "SELECT m.sender,m.board<>0,m.bytes IS NOT NULL,count(*) FROM messages m
                 LEFT JOIN contacts c ON c.id=m.contact
                 LEFT JOIN forum_threads t ON t.id=m.board
                 LEFT JOIN forum_topics f ON f.id=t.topic
                 LEFT JOIN seen s ON s.profile=?1 AND s.thread=coalesce(m.contact,1-m.board)
                 WHERE m.sender<>?1 AND m.id>coalesce(s.last,0)
                 AND ((f.id IS NOT NULL AND (f.members IS NULL OR ?1 IN (SELECT value FROM json_each(f.members)))) OR (c.accepted=1 AND (c.sender=?1 OR c.recipient=?1)
                   AND (?2=0 OR (CASE WHEN c.sender=?1 THEN c.sender_parent ELSE c.recipient_parent END) IS NOT NULL)))
                 AND (m.bytes IS NULL OR m.created+259200>unixepoch())
                 GROUP BY m.sender,m.board<>0,m.bytes IS NOT NULL"
            ).map_err(failed)?;
            let counts = stmt
                .query_map(params![me, actor.child], |r| {
                    Ok(json!({
                        "sender":r.get::<_,String>(0)?, "board":r.get::<_,bool>(1)?,
                        "file":r.get::<_,bool>(2)?, "count":r.get::<_,i64>(3)?
                    }))
                })
                .map_err(failed)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(failed)?;
            return Ok(json!({"profile":me,"counts":counts}));
        }
        if method == "contacts" {
            let owner = match child {
                Some(c) if c.valid() && c.child && !actor.child && c.parents.contains(me) => c.id,
                Some(_) => return Err(denied()),
                None => actor.id,
            };
            let mut stmt = db
                .prepare(
                    "SELECT id,sender,recipient,accepted,sender_parent,recipient_parent
                  FROM contacts WHERE (sender=?1 OR recipient=?1) AND id>?2 ORDER BY id LIMIT 100",
                )
                .map_err(failed)?;
            let contacts = stmt
                .query_map(params![owner, input["after"].as_i64().unwrap_or(0)], |r| {
                    Ok(json!({
                        "id": r.get::<_,i64>(0)?,
                        "sender": r.get::<_,String>(1)?,
                        "recipient": r.get::<_,String>(2)?,
                        "accepted": r.get::<_,bool>(3)?,
                        "sender_approved": r.get::<_,Option<String>>(4)?.is_some(),
                        "recipient_approved": r.get::<_,Option<String>>(5)?.is_some()}))
                })
                .map_err(failed)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(failed)?;
            return Ok(json!({"contacts":contacts}));
        }
        let changed = |n: rusqlite::Result<usize>| match n.map_err(failed)? {
            1 => Ok(json!({"ok":true})),
            _ => Err(denied()),
        };
        let target = peer.as_ref().map(|p| p.id.clone());
        let root = || {
            db.path()
                .and_then(|s| std::path::Path::new(s).parent())
                .map(|d| d.join("hosted"))
                .unwrap_or_default()
        };
        if method == "folder" && peer.is_none() {
            return folder::handle(db, &actor, None, None, &input, &root());
        }
        let contact = if let Some(other) = peer {
            let them = &other.id;
            match method {

                "request" => return changed(db.execute(
                    "INSERT INTO contacts(sender,recipient) VALUES(?,?) ON CONFLICT DO NOTHING",
                    [me,them])),
                "accept" => return changed(db.execute(
                    "UPDATE contacts SET accepted=1 WHERE sender=? AND recipient=? AND accepted=0",
                    [them,me])),
                "decline" => return changed(db.execute(
                    "DELETE FROM contacts WHERE (sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1)",
                    [me,them])),
                _ => {}
            }
            let owner = if method == "approve" {
                child
                    .as_ref()
                    .filter(|c| c.valid() && c.child && !actor.child && c.parents.contains(me))
                    .ok_or_else(denied)?
            } else {
                &actor
            };
            let (id, sender, accepted, a, b): (i64, String, bool, Option<String>, Option<String>) =
                db.query_row(
                    "SELECT id,sender,accepted,sender_parent,recipient_parent FROM contacts
                  WHERE (sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1)",
                    [&owner.id, them],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .map_err(|_| denied())?;
            if method == "approve" {
                let expected = input["id"].as_i64().ok_or_else(bad)?;
                if expected != id {
                    return Err(denied());
                }
                return changed(db.execute(
                    if sender == owner.id {
                        "UPDATE contacts SET sender_parent=? WHERE id=?"
                    } else {
                        "UPDATE contacts SET recipient_parent=? WHERE id=?"
                    },
                    params![me, id],
                ));
            }
            let (mine, theirs) = if sender == owner.id { (a, b) } else { (b, a) };
            if !accepted || !owner.permits(mine) || !other.permits(theirs) {
                return Err(denied());
            }
            Some(id)
        } else {
            if input["board"] != true || !matches!(method, "send" | "history") {
                return Err(denied());
            }
            forum::authorize(db, me, 1)?;
            None
        };
        match method {
            "folder" => folder::handle(db, &actor, contact, target.as_deref(), &input, &root()),
            "upload" | "download" | "received" => {
                transfer::handle(db, contact.ok_or_else(denied)?, me, method, &input)
            }
            "send" | "offer" => {
                let offer = method == "offer";
                let body = input[if offer { "filename" } else { "text" }]
                    .as_str()
                    .ok_or_else(bad)?
                    .trim();
                if body.is_empty() || body.len() > 8192 || body.contains('\0') {
                    return Err(bad());
                }
                let bytes = if offer {
                    if body.len() > 255
                        || body.contains(['/', '\\', ':'])
                        || body.chars().any(char::is_control)
                        || matches!(body, "." | "..")
                    {
                        return Err(bad());
                    }
                    Some(
                        input["bytes"]
                            .as_i64()
                            .filter(|n| (0..=transfer::MAX).contains(n))
                            .ok_or_else(bad)?,
                    )
                } else {
                    None
                };
                db.execute("INSERT INTO messages(contact,board,sender,name,body,bytes) VALUES(?,?,?,?,?,?)",
                    params![contact,contact.is_none(),me,actor.name,body,bytes]).map_err(failed)?;
                Ok(json!({"id":db.last_insert_rowid()}))
            }
            "respond" => {
                let tx = db.unchecked_transaction().map_err(failed)?;
                let result = changed(tx.execute(
                    "UPDATE messages SET accepted=? WHERE id=? AND contact=?
                      AND sender<>? AND bytes IS NOT NULL AND accepted IS NULL AND created+259200>unixepoch()",
                    params![
                        input["accept"].as_bool().ok_or_else(bad)?,
                        input["id"].as_i64().ok_or_else(bad)?,
                        contact,
                        me
                    ],
                ))?;
                if input["accept"] == false {
                    transfer::clear(&tx, input["id"].as_i64().ok_or_else(bad)?)?;
                }
                tx.commit().map_err(failed)?;
                Ok(result)
            }
            "history" => {
                if let Some(last) = input["seen"].as_i64() {
                    db.execute(
                        "INSERT INTO seen(profile,thread,last)
                      SELECT ?1,?2,id FROM messages WHERE id=?3 AND board=?4 AND contact IS ?5
                      ON CONFLICT(profile,thread) DO UPDATE SET last=max(last,excluded.last)",
                        params![me, contact.unwrap_or(0), last, contact.is_none(), contact],
                    )
                    .map_err(failed)?;
                }
                let after = input["after"].as_i64().unwrap_or(0);
                let mut stmt = db
                    .prepare(
                        "SELECT id,sender,name,body,bytes,accepted,created,CASE WHEN bytes IS NOT NULL AND created+259200<=unixepoch() AND NOT EXISTS(SELECT 1 FROM spool.files WHERE message=messages.id AND state='delivered') THEN 'expired' ELSE (SELECT state FROM spool.files WHERE message=messages.id) END,EXISTS(SELECT 1 FROM folder_links WHERE message=messages.id) FROM messages
                       WHERE board=? AND contact IS ? AND id>? ORDER BY id LIMIT 50",
                    )
                    .map_err(failed)?;
                let messages = stmt
                    .query_map(params![contact.is_none(), contact, after], |r| {
                        Ok(json!({
                        "id": r.get::<_,i64>(0)?,
                        "sender": r.get::<_,String>(1)?,
                        "name": r.get::<_,String>(2)?,
                        "body": r.get::<_,String>(3)?,
                        "bytes": r.get::<_,Option<i64>>(4)?,
                        "accepted": r.get::<_,Option<bool>>(5)?,
                        "folder":r.get::<_,bool>(8)?, "transfer":r.get::<_,Option<String>>(7)?, "created": r.get::<_,i64>(6)?}))
                    })
                    .map_err(failed)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(failed)?;
                Ok(json!({"messages":messages}))
            }
            _ => Err(bad()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(id: &str) -> Value {
        json!({"id":id,"name":format!("User {id}"),"child":id=="kid","parents":["parent"]})
    }
    fn request(method: &str, me: &str, peer: &str, input: Value) -> Request {
        Request {
            id: 1,
            engine: "icq".parse().unwrap(),
            method: method.into(),
            params: json!({"actor":profile(me),"peer":(!peer.is_empty()).then(||profile(peer)),"child":profile("kid"),"input":input}),
            origin: Origin::Engine {
                engine: "server".parse().unwrap(),
            },
        }
    }
    fn open(path: &std::path::Path) -> Icq {
        let db = Connection::open(path).unwrap();
        install(&db).unwrap();
        Icq(Some(db), None, Default::default())
    }
    #[test]
    fn folder_grants_and_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir.path().join("icq.sqlite"));
        std::fs::create_dir(dir.path().join("hosted")).unwrap();
        let call = |op, who, to, input| db.dispatch(request(op, who, to, input));
        call("request", "a", "b", json!({})).unwrap();
        call("accept", "b", "a", json!({})).unwrap();
        let folder = |who, to, input| call("folder", who, to, input);
        let id = folder("a", "", json!({"action":"create","name":"x.zip","size":3})).unwrap()["id"]
            .clone();
        assert!(
            folder(
                "a",
                "",
                json!({"action":"create","name":"big","size":250000000})
            )
            .is_err()
        );
        folder(
            "a",
            "",
            json!({"action":"write","id":id,"at":0,"data":"YWJj"}),
        )
        .unwrap();
        let own = json!({"action":"read","id":id,"at":0});
        assert_eq!(folder("a", "", own.clone()).unwrap()["data"], "YWJj");
        assert!(folder("b", "", own).is_err());
        let received =
            |who| folder(who, "", json!({"action":"received"})).unwrap()["folders"].clone();
        let read = json!({"action":"read","link":1,"id":id,"at":0});
        assert!(folder("b", "a", read.clone()).is_err());
        folder("a", "b", json!({"action":"share"})).unwrap();
        assert_eq!(received("b"), json!([{"owner":"a","link":1}]));
        assert_eq!(received("a"), json!([]));
        assert_eq!(folder("b", "a", read.clone()).unwrap()["data"], "YWJj");
        folder("a", "b", json!({"action":"revoke"})).unwrap();
        assert_eq!(received("b"), json!([]));
        assert!(folder("b", "a", read).is_err());
        assert!(folder("b", "a", json!({"action":"remove","id":id})).is_err());
        folder("a", "", json!({"action":"remove","id":id})).unwrap();
        let id = call("offer", "a", "b", json!({"filename":"x","bytes":3})).unwrap()["id"].clone();
        call("upload", "a", "b", json!({"id":id,"at":0,"data":"YWJj"})).unwrap();
        call("respond", "b", "a", json!({"id":id,"accept":true})).unwrap();
        let conn = db.0.as_ref().unwrap();
        conn.execute("UPDATE messages SET created=unixepoch()-259200", [])
            .unwrap();
        assert!(call("download", "b", "a", json!({"id":id,"at":0})).is_err());
        transfer::expire(conn).unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM spool.parts", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn only_recipient_receipt_removes_file() {
        let db = open(std::path::Path::new(":memory:"));
        let call = |op, who, to, input| db.dispatch(request(op, who, to, input));
        call("request", "a", "b", json!({})).unwrap();
        call("accept", "b", "a", json!({})).unwrap();
        let id = call("offer", "a", "b", json!({"filename":"track.mp3","bytes":3})).unwrap()["id"]
            .clone();
        let part = json!({"id":id,"at":0,"data":"YWJj"});
        assert!(call("upload", "b", "a", part.clone()).is_err());
        call("upload", "a", "b", part.clone()).unwrap();
        assert!(call("download", "b", "a", part.clone()).is_err());
        call("respond", "b", "a", json!({"id":id,"accept":true})).unwrap();
        let data = call("download", "b", "a", part.clone()).unwrap();
        assert_eq!(data["data"], "YWJj");
        let ack = json!({"id":id,"receipt":data["receipt"]});
        assert!(call("received", "a", "b", ack.clone()).is_err());
        assert!(call("received", "b", "a", part.clone()).is_err());
        call("download", "b", "a", part.clone()).unwrap();
        call("received", "b", "a", ack.clone()).unwrap();
        call("received", "b", "a", ack).unwrap();
        assert!(call("download", "b", "a", part.clone()).is_err());
        assert_eq!(
            db.0.as_ref()
                .unwrap()
                .query_row("SELECT count(*) FROM spool.parts", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn private_history_survives_restart_and_never_leaks_to_board() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("test.sqlite");
        let db = open(&file);
        let mut forged = request("send", "a", "", json!({"board":true,"text":"spoofed"}));
        forged.origin = Origin::LocalUi;
        assert_eq!(db.dispatch(forged).unwrap_err().code, ErrorCode::Denied);
        db.dispatch(request("request", "a", "b", json!({})))
            .unwrap();
        assert!(db.dispatch(request("accept", "a", "b", json!({}))).is_err());
        db.dispatch(request("accept", "b", "a", json!({}))).unwrap();
        db.dispatch(request(
            "send",
            "a",
            "b",
            json!({"text":"secret","sender":"c"}),
        ))
        .unwrap();
        db.dispatch(request("send", "c", "", json!({"board":true,"text":"hi"})))
            .unwrap();
        drop(db);
        let db = open(&file);
        let history = db
            .dispatch(request("history", "b", "a", json!({})))
            .unwrap();
        let counts = || {
            let mut query = request("contacts", "b", "", json!({"unread":true}));
            query.params["child"] = Value::Null;
            db.dispatch(query).unwrap()
        };
        assert_eq!(counts()["counts"].as_array().unwrap().len(), 2);
        db.dispatch(request(
            "history",
            "b",
            "a",
            json!({"seen":history["messages"][0]["id"]}),
        ))
        .unwrap();
        assert_eq!(counts()["counts"].as_array().unwrap().len(), 1);
        assert_eq!(counts()["counts"][0]["board"], true);
        assert_eq!(history["messages"][0]["name"], "User a");
        assert_eq!(history["messages"][0]["body"], "secret");
        assert!(
            db.dispatch(request("history", "c", "a", json!({})))
                .is_err()
        );
        db.dispatch(request("decline", "a", "b", json!({})))
            .unwrap();
        assert!(
            db.dispatch(request("history", "b", "a", json!({})))
                .is_err()
        );
        let board = db
            .dispatch(request("history", "c", "", json!({"board":true})))
            .unwrap();
        assert_eq!(board["messages"].as_array().unwrap().len(), 1);
        assert_eq!(board["messages"][0]["body"], "hi");
        let public = db
            .dispatch(request("history", "kid", "", json!({"board":true})))
            .unwrap();
        assert_eq!(public, board);
    }

    #[test]
    fn approval_tracks_parent_and_only_recipient_can_respond_once() {
        let db = open(std::path::Path::new(":memory:"));
        db.dispatch(request("request", "a", "kid", json!({})))
            .unwrap();
        db.dispatch(request("accept", "kid", "a", json!({})))
            .unwrap();
        let offer = request(
            "offer",
            "kid",
            "a",
            json!({"filename":"item.zip","bytes":50}),
        );
        assert!(db.dispatch(offer.clone()).is_err());

        db.dispatch(request(
            "send",
            "kid",
            "",
            json!({"board":true,"text":"hello"}),
        ))
        .unwrap();
        assert!(
            db.dispatch(request("approve", "b", "a", json!({"id":1})))
                .is_err()
        );
        db.dispatch(request("approve", "parent", "a", json!({"id":1})))
            .unwrap();
        let mut changed = offer.clone();
        changed.params["actor"]["parents"] = json!([]);
        assert!(db.dispatch(changed).is_err());
        let id = db.dispatch(offer).unwrap()["id"].clone();
        let reply = json!({"id":id,"accept":true});
        assert!(
            db.dispatch(request("respond", "kid", "a", reply.clone()))
                .is_err()
        );
        db.dispatch(request("respond", "a", "kid", reply.clone()))
            .unwrap();
        assert!(db.dispatch(request("respond", "a", "kid", reply)).is_err());
        db.dispatch(request("decline", "a", "kid", json!({})))
            .unwrap();
        db.dispatch(request("request", "a", "kid", json!({})))
            .unwrap();
        assert!(
            db.dispatch(request("approve", "parent", "a", json!({"id":1})))
                .is_err()
        );
    }
    #[test]
    fn both_children_need_a_current_parent_signature() {
        let db = open(std::path::Path::new(":memory:"));
        let call = |method: &str, actor: &str, peer: &str, child: &str| {
            let mut req = request(method, actor, peer, json!({"id":1,"text":"hi"}));
            for (field, id) in [("actor", actor), ("peer", peer), ("child", child)] {
                if id == "kid2" {
                    req.params[field] = profile(id);
                    req.params[field]["child"] = json!(true);
                    req.params[field]["parents"] = json!(["other"]);
                }
            }
            db.dispatch(req)
        };
        call("request", "kid", "kid2", "kid").unwrap();
        call("accept", "kid2", "kid", "kid").unwrap();
        let requests = call("contacts", "parent", "", "kid").unwrap();
        assert_eq!(requests["contacts"][0]["recipient"], "kid2");
        assert!(call("contacts", "other", "", "kid").is_err());
        call("approve", "parent", "kid2", "kid").unwrap();
        assert!(call("send", "kid2", "kid", "kid").is_err());
        call("approve", "other", "kid", "kid2").unwrap();
        call("send", "kid2", "kid", "kid").unwrap();
    }

    #[test]
    fn albums_follow_provider_permissions_and_survive_restarts() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("albums.sqlite");
        let db = open(&file);
        let call = |engine: &Icq, method: &str, user: &str, input: Value| {
            let mut req = request(method, user, "", input);
            req.params["actor"]["admin"] = json!(user == "admin");
            engine.dispatch(req)
        };
        let mut settings = json!({"immich":true,"origin":"https://photos.test:8443/","google":true,"allow_share":false});
        let immich = json!({"title":"Weekend","url":"https://photos.test:8443/share/pictures_1"});
        assert!(call(&db, "integrations", "adult", settings.clone()).is_err());
        assert!(call(&db, "album_add", "admin", immich.clone()).is_err());
        call(&db, "integrations", "admin", settings.clone()).unwrap();
        assert!(call(&db, "album_add", "adult", immich.clone()).is_err());
        settings["allow_share"] = json!(true);
        call(&db, "integrations", "admin", settings.clone()).unwrap();
        assert!(call(&db, "album_add", "kid", immich.clone()).is_err());
        let id = call(&db, "album_add", "adult", immich).unwrap();
        for url in [
            "https://photos.app.goo.gl/ABC123",
            "https://photos.google.com/share/album?key=secret",
        ] {
            call(&db, "album_add", "admin", json!({"title":"Trip","url":url})).unwrap();
        }
        drop(db);
        let db = open(&file);
        let count = || {
            call(&db, "albums", "adult", json!({})).unwrap()["albums"]
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(count(), 3);
        assert!(call(&db, "albums", "kid", json!({})).is_err());
        settings["google"] = json!(false);
        call(&db, "integrations", "admin", settings.clone()).unwrap();
        assert_eq!(count(), 1);
        settings["origin"] = json!("https://replacement.test");
        call(&db, "integrations", "admin", settings).unwrap();
        assert_eq!(count(), 0);
        assert!(call(&db, "album_remove", "other", id.clone()).is_err());
        call(&db, "album_remove", "adult", id).unwrap();
    }

    #[test]
    fn rejects_non_share_links_and_credentials() {
        let db = open(std::path::Path::new(":memory:"));
        let mut req = request(
            "integrations",
            "admin",
            "",
            json!({"immich":true,"origin":"https://server.test","google":true,"allow_share":true}),
        );
        req.params["actor"]["admin"] = json!(true);
        db.dispatch(req).unwrap();
        for url in [
            "http://server.test/share/abc",
            "https://server.test:8443/share/abc",
            "https://server.test/admin",
            "https://server.test/share/",
            "https://server.test/share/path%2Fadmin",
            "https://user:pw@server.test/share/abc",
            "https://photos.app.goo.gl.evil.test/abc",
            "https://photos.google.com/share/abc?redirect=https://evil.test",
            "https://photos.google.com/share/abc#fragment",
            "https://photos.google.com/album/abc",
        ] {
            assert!(
                db.dispatch(request(
                    "album_add",
                    "adult",
                    "",
                    json!({"title":"Trip","url":url})
                ))
                .is_err()
            );
        }
    }
}
