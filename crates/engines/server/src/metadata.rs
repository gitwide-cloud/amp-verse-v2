//! Client metadata only. The server re-authorizes every conditional read.
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(super) struct Mirror {
    pub(super) scope: Option<String>,
    job: Option<tokio::task::JoinHandle<()>>,
    sources: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Mirror {
    fn drop(&mut self) {
        if let Some(task) = self.sources.take() {
            task.abort();
        }
        if let Some(job) = self.job.take() {
            job.abort();
        }
    }
}

fn db(dir: &std::path::Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(dir.join("metadata.sqlite3"))?;
    db.execute_batch("PRAGMA secure_delete=ON;
        CREATE TABLE IF NOT EXISTS sources(id INTEGER PRIMARY KEY CHECK(id=1),scope TEXT NOT NULL,data TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS catalog(scope TEXT,query TEXT,data TEXT NOT NULL,PRIMARY KEY(scope,query));")?;
    Ok(db)
}

fn query(method: &str, p: &Value) -> Option<String> {
    let key = match method {
        "profile_call" if p["method"] == "profiles" => json!(["profiles"]),
        "profile_call" if p["method"] == "share_items" => {
            json!(["shares", p["params"]["from_profile"].as_str()?])
        }
        "podcast_state"
            if p.as_object()?
                .keys()
                .all(|k| matches!(k.as_str(), "as_profile" | "local_only")) =>
        {
            json!(["podcasts", p["as_profile"]])
        }
        "device_playlists" if p["limit"] == 200 => json!([
            "page",
            p["from_profile"].as_str()?,
            p["device"].as_str()?,
            p["id"].as_str()?,
            p["offset"].as_u64()?
        ]),
        _ => return None,
    };
    Some(key.to_string())
}

fn read(dir: &std::path::Path, scope: &str, key: &str) -> Option<Value> {
    let text: String = db(dir)
        .ok()?
        .query_row(
            "SELECT data FROM catalog WHERE scope=? AND query=?",
            params![scope, key],
            |r| r.get(0),
        )
        .optional()
        .ok()??;
    serde_json::from_str(&text).ok()
}

pub(super) fn conditional(p: &Value, answer: Value) -> Value {
    if let Some(expected) = p["_catalog_digest"].as_str()
        && expected == dj_identity("metadata-1", &answer.to_string())
    {
        return json!({"_unchanged":true});
    }
    // Only compare the already-authorized projection. No hidden IDs enter the response.
    if let (Some(hashes), Some(rows)) = (p["_known"].as_array(), answer.as_array())
        && hashes.len() <= 2048
        && rows.len() <= 2048
    {
        let known: std::collections::BTreeMap<_, _> = hashes
            .iter()
            .enumerate()
            .filter_map(|(i, h)| h.as_str().map(|h| (h, i)))
            .collect();
        let patch = rows
            .iter()
            .map(|row| {
                let hash = dj_identity("row-1", &row.to_string());
                known
                    .get(hash.as_str())
                    .map_or_else(|| row.clone(), |i| json!(i))
            })
            .collect::<Vec<_>>();
        return json!({"_rows":patch});
    }
    answer
}

fn restore_rows(old: &Value, patch: &Value) -> Result<Value> {
    let previous = old.as_array().ok_or_else(bad)?;
    let mut rows = Vec::new();
    for v in patch
        .as_array()
        .filter(|a| a.len() <= 2048)
        .ok_or_else(bad)?
    {
        let row = if let Some(i) = v.as_u64() {
            previous
                .get(usize::try_from(i).map_err(|_| bad())?)
                .ok_or_else(bad)?
        } else {
            v
        };
        if !row.is_object() {
            return Err(bad());
        }
        rows.push(row.clone());
    }
    Ok(Value::Array(rows))
}

fn merge_progress(mut old: Value, mut delta: Value) -> Result<Value> {
    if old["owner"] != delta["owner"]
        || delta["revision"].as_u64().ok_or_else(bad)? < old["revision"].as_u64().ok_or_else(bad)?
    {
        return Err(denied());
    }
    for field in ["progress", "feeds", "saves", "notes"] {
        if let Some(map) = delta[field].as_object() {
            for (key, value) in map {
                old[field][key] = value.clone();
            }
        }
    }
    old["revision"] = delta["revision"].take();
    Ok(old)
}

// A fresh, authorized first page proves the whole snapshot is unchanged. Reuse only a
// complete sequence from the current scope. A legacy server without the new stamp falls back
// to conditional requests for every page.
fn unchanged_tail(
    first: &Value,
    mut read_page: impl FnMut(u64) -> Option<Value>,
) -> Option<Vec<(u64, Value)>> {
    let revision = first["snapshot_revision"].as_str()?;
    let total = first["total"].as_u64()?;
    let mut offset = first["song_ids"].as_array()?.len() as u64;
    if offset > total || (offset == 0 && total != 0) {
        return None;
    }
    let mut tail = Vec::new();
    while offset < total {
        let page = read_page(offset)?;
        let count = page["song_ids"].as_array()?.len() as u64;
        if page["snapshot_revision"] != revision
            || page["total"] != total
            || page["device"] != first["device"]
            || page["id"] != first["id"]
            || count == 0
            || count > 200
            || offset + count > total
        {
            return None;
        }
        tail.push((offset, page));
        offset += count;
    }
    Some(tail)
}

struct Fetch {
    ctx: Ctx,
    peer: Peer,
    key: SigningKey,
    scope: String,
    generation: Weak<()>,
    rows: std::collections::BTreeMap<String, Value>,
}

impl Fetch {
    async fn get(&mut self, method: &str, mut p: Value) -> Result<Value> {
        self.generation.upgrade().ok_or_else(denied)?;
        let key = query(method, &p).ok_or_else(bad)?;
        let old = read(&self.ctx.data_dir(), &self.scope, &key);
        if method == "podcast_state"
            && let Some(v) = &old
            && v["revision"].is_u64()
        {
            p["since"] = v["revision"].clone();
            p["expected_owner"] = v["owner"].clone();
        } else if let Some(v) = &old {
            p["_catalog_digest"] = json!(dj_identity("metadata-1", &v.to_string()));
            if let Some(rows) = v.as_array().filter(|r| r.len() <= 2048) {
                p["_known"] = Value::Array(
                    rows.iter()
                        .map(|r| json!(dj_identity("row-1", &r.to_string())))
                        .collect(),
                );
            }
        }
        let packet = auth::sign(&self.key, &self.peer.device, method, p, now());
        let value = transport::send_paired(&self.ctx, &self.peer, packet).await?;
        let value = if method == "podcast_state" && value["delta"] == true {
            merge_progress(old.ok_or_else(failed)?, value)?
        } else if let Some(patch) = value.get("_rows") {
            restore_rows(&old.ok_or_else(failed)?, patch)?
        } else if value["_unchanged"] == true {
            old.ok_or_else(failed)?
        } else {
            value
        };
        self.rows.insert(key, value.clone());
        Ok(value)
    }

    async fn podcast(&mut self, owner: Value) -> Result<()> {
        match self.get("podcast_state", json!({"as_profile":owner})).await {
            Ok(_) => Ok(()),
            Err(e)
                if matches!(
                    e.code,
                    ErrorCode::Denied
                        | ErrorCode::NotInstalled
                        | ErrorCode::NotImplemented
                        | ErrorCode::NotFound
                ) =>
            {
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
    async fn collect(&mut self) -> Result<()> {
        let profiles = self
            .get("profile_call", json!({"method":"profiles","params":{}}))
            .await?;
        self.podcast(Value::Null).await?;
        for profile in profiles.as_array().ok_or_else(failed)? {
            let owner = profile["id"].as_str().ok_or_else(failed)?;
            if profile["can_view"] == true && profile["me"] != true {
                self.podcast(json!(owner)).await?;
            }
            let items = match self
                .get(
                    "profile_call",
                    json!({"method":"share_items","params":{"from_profile":owner}}),
                )
                .await
            {
                Err(e) if e.code == ErrorCode::Denied => continue,
                other => other?,
            };
            for item in items.as_array().ok_or_else(failed)? {
                if item["can_copy"] != true
                    || !matches!(item["kind"].as_str(), Some("playlist" | "crate"))
                {
                    continue;
                }
                let Some((device, id)) = item["id"].as_str().and_then(|s| s.split_once(':')) else {
                    continue;
                };
                let mut offset = 0;
                let mut stamp = None;
                loop {
                    let p = json!({"device":device,"id":id,"from_profile":owner,"offset":offset,"limit":200});
                    let page = match self.get("device_playlists", p).await {
                        Err(e) if matches!(e.code, ErrorCode::Denied | ErrorCode::NotFound) => {
                            break;
                        }
                        other => other?,
                    };
                    let total = page["total"]
                        .as_u64()
                        .filter(|n| *n <= 100000)
                        .ok_or_else(failed)?;
                    let count = page["song_ids"].as_array().ok_or_else(failed)?.len() as u64;
                    let next = (
                        total,
                        page["revision"].clone(),
                        page["snapshot_revision"].clone(),
                    );
                    if stamp.as_ref().is_some_and(|v| v != &next)
                        || page["device"] != device
                        || page["id"] != id
                        || count > 200
                        || offset + count > total
                    {
                        return Err(failed());
                    }
                    stamp = Some(next);
                    if offset == 0
                        && let Some(tail) = unchanged_tail(&page, |at| {
                            let p = json!({"device":device,"id":id,"from_profile":owner,"offset":at,"limit":200});
                            read(
                                &self.ctx.data_dir(),
                                &self.scope,
                                &query("device_playlists", &p)?,
                            )
                        })
                    {
                        for (at, cached) in tail {
                            let p = json!({"device":device,"id":id,"from_profile":owner,"offset":at,"limit":200});
                            self.rows
                                .insert(query("device_playlists", &p).ok_or_else(bad)?, cached);
                        }
                        break;
                    }
                    offset += count;
                    if offset == total {
                        break;
                    }
                    if count == 0 {
                        return Err(failed());
                    }
                }
            }
        }
        Ok(())
    }
}

fn publish(
    dir: &std::path::Path,
    scope: &str,
    rows: &std::collections::BTreeMap<String, Value>,
) -> rusqlite::Result<()> {
    let mut db = db(dir)?;
    let tx = db.transaction()?;
    tx.execute_batch("CREATE TEMP TABLE visible(query TEXT PRIMARY KEY);")?;
    for (k, v) in rows {
        tx.execute("INSERT INTO visible VALUES(?)", [k])?;
        tx.execute("INSERT INTO catalog VALUES(?,?,?) ON CONFLICT(scope,query) DO UPDATE SET data=excluded.data WHERE data<>excluded.data",params![scope,k,v.to_string()])?;
    }
    tx.execute(
        "DELETE FROM catalog WHERE scope<>? OR query NOT IN (SELECT query FROM visible)",
        [scope],
    )?;
    tx.commit()
}

// Keep the network envelope data-only. Downloader revalidates the manifest and URL rules.
fn portable(sources: &Value) -> bool {
    sources.as_array().is_some_and(|list| {
        list.len() <= 128
            && list.iter().all(|item| {
                matches!(item["amp_runtime"].as_str(), Some("direct" | "extractor"))
                    && item.as_object().is_some_and(|map| {
                        map.keys().all(|key| {
                            matches!(
                                key.as_str(),
                                "name" | "amp_runtime" | "hosts" | "path_prefixes"
                            )
                        })
                    })
            })
            && sources.to_string().len() <= 128 * 1024
    })
}

pub(super) async fn export_sources(ctx: &Ctx, first: bool) -> Option<Value> {
    if !first {
        return None;
    }
    // An absent or busy add-on must not hold up music sync or erase a valid offline snapshot.
    let Outcome::Ok(mut data) = tokio::time::timeout(
        std::time::Duration::from_millis(400),
        ctx.ask("downloader", "export_sources", json!({})),
    )
    .await
    .ok()?
    else {
        return None;
    };
    let sources = data.get_mut("sources")?.take();
    portable(&sources).then_some(sources)
}

impl Server {
    // A disabled Downloader may have missed both a full sync and a revoke.
    pub(super) fn source_snapshot(&self, ctx: &Ctx) -> Value {
        let scope = self.mirror.scope.as_deref().unwrap_or_default();
        let cached = if scope.is_empty() || self.host {
            None
        } else {
            db(&ctx.data_dir())
                .ok()
                .and_then(|conn| {
                    conn.query_row(
                        "SELECT data FROM sources WHERE id=1 AND scope=?1",
                        [scope],
                        |row| row.get::<_, String>(0),
                    )
                    .ok()
                })
                .and_then(|body| serde_json::from_str::<Value>(&body).ok())
                .filter(portable)
        };
        json!({"scope":scope,"sources":cached.unwrap_or_else(||json!([]))})
    }
    pub(super) fn apply_sources(&mut self, ctx: &Ctx, sources: Value) {
        if !portable(&sources) {
            return;
        }
        if let Some(old) = self.mirror.sources.take() {
            old.abort();
        }
        let ctx = ctx.clone();
        let generation = Arc::downgrade(&self.catalog_generation);
        let scope = self.mirror.scope.clone().unwrap_or_default();
        if let Ok(conn) = db(&ctx.data_dir()) {
            if scope.is_empty() {
                let _ = conn.execute("DELETE FROM sources", []);
            } else {
                let _ = conn.execute("INSERT INTO sources VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET scope=excluded.scope,data=excluded.data WHERE scope<>excluded.scope OR data<>excluded.data",params![scope,sources.to_string()]);
            }
        }
        self.mirror.sources = Some(tokio::spawn(async move {
            if generation.upgrade().is_some() {
                ctx.ask(
                    "downloader",
                    "sync_sources",
                    json!({"sources":sources,"scope":scope}),
                )
                .await;
            }
        }));
    }
    pub(super) async fn metadata_handshake(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        let first = p["catalog_offset"].as_u64().unwrap_or(0) == 0;
        let mut result = match self.send(ctx, "sync", p).await {
            Err(e) if e.code == ErrorCode::Denied => {
                let mut cfg = ctx.settings().get();
                cfg["catalog_epoch"] = json!(format!("{:032x}", rand::random::<u128>()));
                cfg["metadata_revoked"] = json!(true);
                ctx.settings().set(cfg)?;
                self.attach_catalog(ctx, false);
                return Err(e);
            }
            other => other?,
        };
        let mut cfg = ctx.settings().get();
        if let Some(remote) = result.get("remote")
            && cfg["remote"] != *remote
        {
            cfg["remote"] = remote.clone();
            ctx.settings().set(cfg.clone())?;
        }
        let policy = result.get("metadata_policy").unwrap_or(&result["dj_owner"]);
        let changed = cfg["metadata_policy"].is_string() && cfg["metadata_policy"] != *policy;
        if cfg["metadata_policy"] != *policy || self.mirror.scope.is_none() {
            cfg["metadata_policy"] = policy.clone();
            cfg["metadata_revoked"] = json!(false);
            if changed {
                cfg["catalog_epoch"] = json!(format!("{:032x}", rand::random::<u128>()));
            }
            ctx.settings().set(cfg)?;
        }
        if changed || self.mirror.scope.is_none() {
            self.attach_catalog(ctx, false);
        } else if first {
            self.refresh_metadata(ctx, false);
        }
        if let Some(sources) = result
            .as_object_mut()
            .and_then(|page| page.remove("downloader_sources"))
            && first
            && self.mirror.scope.is_some()
        {
            self.apply_sources(ctx, sources);
        }
        Ok(result)
    }
    pub(super) fn mirrored(&self, ctx: &Ctx, m: &str, p: &Value) -> Option<Value> {
        read(
            &ctx.data_dir(),
            self.mirror.scope.as_deref()?,
            &query(m, p)?,
        )
    }
    pub(super) fn refresh_metadata(&mut self, ctx: &Ctx, reset: bool) {
        if let Some(old) = self.mirror.job.take() {
            if !reset && !old.is_finished() {
                self.mirror.job = Some(old);
                return;
            }
            old.abort();
        }
        let generation = Arc::downgrade(&self.catalog_generation);
        let scope = self.mirror.scope.clone();
        let ctx = ctx.clone();
        let auth = self.peer.clone().zip(self.key.clone());
        let fetch = scope.clone().zip(auth);
        if reset {
            let _ = db(&ctx.data_dir()).and_then(|db| db.execute("DELETE FROM catalog", []));
        }
        self.mirror.job = Some(tokio::spawn(async move {
            if reset {
                ctx.ask("bookshelf", "invalidate_catalog", json!({})).await;
            }
            let Some((scope, (peer, key))) = fetch else {
                return;
            };
            if generation.upgrade().is_none() {
                return;
            }
            ctx.ask("bookshelf", "sync_catalog", json!({"profile":scope}))
                .await;
            if !lan(peer.address.ip()) {
                return;
            }
            let mut task = Fetch {
                ctx,
                peer,
                key,
                scope,
                generation,
                rows: Default::default(),
            };
            let result = task.collect().await;
            if task.generation.upgrade().is_none() {
                return;
            }
            match result {
                Ok(()) => {
                    let _ = publish(&task.ctx.data_dir(), &task.scope, &task.rows);
                }
                Err(e) if e.code == ErrorCode::Denied => {
                    let _ = publish(&task.ctx.data_dir(), &task.scope, &Default::default());
                }
                _ => {}
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn portable_sources_only_on_paired_handshake_and_purge_on_detach() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), dir.path().into());
        let reply = |v| {
            fake.replies
                .lock()
                .unwrap()
                .insert("downloader.export_sources".into(), Outcome::Ok(v));
        };
        let sources = json!([{"name":"radio","amp_runtime":"direct","hosts":["media.example"]}]);
        reply(json!({"sources":sources,"local_path":"private"}));
        let params = || parse(json!({"since":0})).unwrap();
        assert!(
            sync_page(&ctx, params())
                .await
                .unwrap()
                .get("downloader_sources")
                .is_none()
        );
        assert!(export_sources(&ctx, false).await.is_none());
        assert!(fake.calls.lock().unwrap().is_empty());
        let page = sync_device(&ctx, params(), "phone").await.unwrap();
        assert_eq!(page["downloader_sources"], sources);
        assert!(!page.to_string().contains("private"));
        reply(json!({"sources":[{"amp_runtime":"direct","run":["python"]}]}));
        assert!(export_sources(&ctx, true).await.is_none());
        assert!(portable(
            &json!([{"amp_runtime":"extractor","name":"video","hosts":["video.example"]}])
        ));
        assert!(!portable(&json!([{"amp_runtime":"python"}])));
        assert!(!portable(&json!(vec![sources[0].clone(); 129])));
        assert!(!portable(
            &json!([{"amp_runtime":"direct","name":"a".repeat(131072)}])
        ));
        let mut client = Server::new(false);
        std::fs::create_dir_all(ctx.data_dir()).unwrap();
        client.mirror.scope = Some("one".into());
        client.apply_sources(&ctx, page["downloader_sources"].clone());
        client.mirror.sources.take().unwrap().await.unwrap();
        let mut reconnect = Server::new(false);
        reconnect.mirror.scope = Some("one".into());
        assert_eq!(reconnect.source_snapshot(&ctx)["sources"], sources);
        reconnect.mirror.scope = Some("two".into());
        assert_eq!(reconnect.source_snapshot(&ctx)["sources"], json!([]));
        client.attach_catalog(&ctx, false);
        reconnect.mirror.scope = Some("one".into());
        assert_eq!(reconnect.source_snapshot(&ctx)["sources"], json!([]));
        client.mirror.sources.take().unwrap().await.unwrap();
        let calls = fake.calls.lock().unwrap();
        let updates: Vec<_> = calls
            .iter()
            .filter(|r| r.method == "sync_sources")
            .map(|r| &r.params)
            .collect();
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0], &json!({"sources":sources,"scope":"one"}));
        assert_eq!(updates[1]["sources"], json!([]));
    }
    #[test]
    fn snapshot_is_scoped_ordered_and_purges_hidden_rows() {
        let dir = tempfile::tempdir().unwrap();
        let params = json!({"from_profile":"dad","device":"pc","id":"mix","offset":0,"limit":200});
        let page = query("device_playlists", &params).unwrap();
        let row = json!({"song_ids":["b","a","b"],"revision":"1"});
        let rows = [(page.clone(), row.clone())].into_iter().collect();
        publish(dir.path(), "a", &rows).unwrap();
        assert_eq!(read(dir.path(), "a", &page), Some(row.clone()));
        assert!(read(dir.path(), "b", &page).is_none());
        let digest = json!({"_catalog_digest":dj_identity("metadata-1",&row.to_string())});
        assert_eq!(conditional(&digest, row), json!({"_unchanged":true}));
        assert_eq!(conditional(&digest, json!([])), json!([]));
        publish(dir.path(), "a", &Default::default()).unwrap();
        assert!(read(dir.path(), "a", &page).is_none());
        assert!(query("profile_call", &json!({"method":"profile_link"})).is_none());
    }

    #[test]
    fn unchanged_playlist_reuses_complete_pages_only() {
        let first = json!({"snapshot_revision":"a","total":3,"device":"pc","id":"mix","song_ids":["a","b"]});
        let tail =
            json!({"snapshot_revision":"a","total":3,"device":"pc","id":"mix","song_ids":["c"]});
        assert_eq!(
            unchanged_tail(&first, |at| (at == 2).then(|| tail.clone())),
            Some(vec![(2, tail.clone())])
        );
        assert!(unchanged_tail(&first, |_| None).is_none());
        let mut changed = tail.clone();
        changed["snapshot_revision"] = json!("b");
        assert!(unchanged_tail(&first, |_| Some(changed.clone())).is_none());
        changed = first.clone();
        changed["snapshot_revision"] = Value::Null;
        assert!(unchanged_tail(&changed, |_| Some(tail.clone())).is_none());
    }

    #[test]
    fn only_changed_profile_rows_cross_the_wire() {
        let a = json!({"id":"a","name":"Dad"});
        let old = json!([{"id":"gone"},a]);
        let expected = json!([a,{"id":"new"}]);
        let digest = json!({"_known":["obsolete",dj_identity("row-1",&a.to_string())]});
        let delta = conditional(&digest, expected.clone());
        assert_eq!(delta["_rows"], json!([1,{"id":"new"}]));
        assert_eq!(restore_rows(&old, &delta["_rows"]).unwrap(), expected);
        assert!(restore_rows(&old, &json!([2])).is_err());
    }

    #[test]
    fn podcast_changes_cannot_cross_owners_or_roll_back() {
        let old = json!({"owner":"a","revision":4,"progress":{"one":10,"two":7}});
        let mut delta = json!({"owner":"b","revision":5,"progress":{"two":13}});
        assert!(merge_progress(old.clone(), delta.clone()).is_err());
        delta["owner"] = json!("a");
        let updated = merge_progress(old, delta.clone()).unwrap();
        assert_eq!(updated["progress"], json!({"one":10,"two":13}));
        delta["revision"] = json!(3);
        assert!(merge_progress(updated, delta).is_err());
    }
}
