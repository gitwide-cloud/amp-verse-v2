//! Client metadata only. The server re-authorizes every conditional read.
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(super) struct Mirror {
    pub(super) scope: Option<String>,
    pulls: std::collections::HashMap<String, tokio::task::JoinHandle<()>>,
    job: Option<tokio::task::JoinHandle<()>>,
    // A foreground refresh may replace or revoke a page during a long catalog pull.
    page_epoch: Arc<std::sync::Mutex<u64>>,
    sources: Option<tokio::task::JoinHandle<Outcome>>,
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

pub(super) fn db(dir: &std::path::Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(dir.join("metadata.sqlite3"))?;
    db.execute_batch("PRAGMA secure_delete=ON;
        CREATE TABLE IF NOT EXISTS recent_lists(scope TEXT,owner TEXT,list TEXT,used INTEGER,PRIMARY KEY(scope,owner,list));
        CREATE TABLE IF NOT EXISTS hitlist(id INTEGER PRIMARY KEY CHECK(id=1),scope TEXT NOT NULL,data TEXT NOT NULL);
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

fn revalidate_page(request: &mut Value, cached: &Value) {
    // mirror_version identifies the owner's edits, not the viewer's rating
    // filter or the current mapping from uploaded tracks to server recordings.
    request["_catalog_digest"] = json!(dj_identity("metadata-1", &cached.to_string()));
}

fn offline_page(request: &Value, cached: Option<Value>, error: ApiError) -> Result<Value> {
    if !transport::disconnected(&error) {
        return Err(error);
    }
    cached
        .filter(|v| v["mirror_version"] == request["mirror_version"])
        .ok_or(error)
}

fn page_prefix(owner: &str, device: &str, id: &str) -> String {
    let mut prefix = json!(["page", owner, device, id]).to_string();
    prefix.pop();
    prefix.push(',');
    prefix
}

fn evict_pages(dir: &std::path::Path, scope: &str, prefix: &str) -> rusqlite::Result<()> {
    db(dir)?.execute(
        "DELETE FROM catalog WHERE scope=?1 AND instr(query,?2)=1",
        params![scope, prefix],
    )?;
    Ok(())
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
        let recent =
            recent_lists(&self.ctx.data_dir(), &self.scope, now()).map_err(|_| failed())?;
        for profile in profiles.as_array().ok_or_else(failed)? {
            let owner = profile["id"].as_str().ok_or_else(failed)?;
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
                // Sync the linked profile before its first mix. Other profiles stay on demand.
                if profile["this_device"] != true
                    && profile["me"] != true
                    && !recent.contains(&(owner.to_owned(), format!("{device}:{id}")))
                {
                    continue;
                }
                let mut offset = 0;
                let mut stamp = None;
                loop {
                    let p = json!({"device":device,"id":id,"from_profile":owner,"offset":offset,"limit":200});
                    let page = match self.get("device_playlists", p).await {
                        Err(e) if matches!(e.code, ErrorCode::Denied | ErrorCode::NotFound) => {
                            // A grant may disappear between pages. Never publish a partial list.
                            let prefix = page_prefix(owner, device, id);
                            self.generation.upgrade().ok_or_else(denied)?;
                            evict_pages(&self.ctx.data_dir(), &self.scope, &prefix)
                                .map_err(|_| failed())?;
                            self.rows.retain(|key, _| !key.starts_with(&prefix));
                            break;
                        }
                        other => other?,
                    };
                    let total = page["total"]
                        .as_u64()
                        .filter(|n| *n <= 100000)
                        .ok_or_else(failed)?;
                    let count = page["song_ids"].as_array().ok_or_else(failed)?.len() as u64;
                    let next = (total, page["revision"].clone());
                    if stamp.as_ref().is_some_and(|v| v != &next)
                        || page["device"] != device
                        || page["id"] != id
                        || count > 200
                        || offset + count > total
                    {
                        return Err(failed());
                    }
                    stamp = Some(next);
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

fn recent_lists(
    dir: &std::path::Path,
    scope: &str,
    time: u64,
) -> rusqlite::Result<std::collections::HashSet<(String, String)>> {
    let conn = db(dir)?;
    conn.execute(
        "DELETE FROM recent_lists WHERE scope=? AND used<=?",
        params![scope, time.saturating_sub(7 * 86400)],
    )?;
    let mut stmt = conn.prepare("SELECT owner,list FROM recent_lists WHERE scope=?")?;
    stmt.query_map([scope], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn save_summary(
    dir: &std::path::Path,
    scope: &str,
    key: &str,
    rows: &Value,
) -> rusqlite::Result<()> {
    db(dir)?.execute(
        "INSERT INTO catalog VALUES(?,?,?) ON CONFLICT(scope,query) DO UPDATE SET data=excluded.data WHERE data<>excluded.data",
        params![scope, key, rows.to_string()],
    )?;
    Ok(())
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
                    && item["name"].is_string()
                    && item["hosts"].as_array().is_some_and(|hosts| {
                        !hosts.is_empty() && hosts.iter().all(Value::is_string)
                    })
                    && item.get("path_prefixes").is_none_or(|paths| {
                        paths
                            .as_array()
                            .is_some_and(|paths| paths.iter().all(Value::is_string))
                    })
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

pub(super) async fn export_sources(ctx: &Ctx, first: bool, manual: bool) -> Option<Value> {
    if !first {
        return None;
    }
    // An absent or busy add-on must not hold up music sync or erase a valid offline snapshot.
    let Outcome::Ok(mut data) = tokio::time::timeout(
        std::time::Duration::from_millis(if manual { 3500 } else { 400 }),
        ctx.ask("downloader", "export_sources", json!({})),
    )
    .await
    .ok()?
    else {
        return None;
    };
    // Unversioned catalogs from older hosts use the same four-field rule format.
    if data.get("source_schema").is_some_and(|v| v != 1) {
        return None;
    }
    let sources = data.get_mut("sources")?.take();
    portable(&sources).then_some(sources)
}

impl Server {
    // A disabled Downloader may have missed both a full sync and a revoke.
    pub(super) fn source_snapshot(&self, ctx: &Ctx) -> Value {
        let scope = self
            .catalog_sync
            .mirror
            .scope
            .as_deref()
            .unwrap_or_default();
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
        json!({"source_schema":1,"scope":scope,"sources":cached.unwrap_or_else(||json!([]))})
    }
    pub(super) fn apply_sources(&mut self, ctx: &Ctx, sources: Value) {
        if !portable(&sources) {
            return;
        }
        if let Some(old) = self.catalog_sync.mirror.sources.take() {
            old.abort();
        }
        let ctx = ctx.clone();
        let generation = Arc::downgrade(&self.catalog_sync.catalog_generation);
        let scope = self.catalog_sync.mirror.scope.clone().unwrap_or_default();
        if let Ok(conn) = db(&ctx.data_dir()) {
            if scope.is_empty() {
                let _ = conn.execute("DELETE FROM sources", []);
            } else {
                let _ = conn.execute("INSERT INTO sources VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET scope=excluded.scope,data=excluded.data WHERE scope<>excluded.scope OR data<>excluded.data",params![scope,sources.to_string()]);
            }
        }
        self.catalog_sync.mirror.sources = Some(tokio::spawn(async move {
            if generation.upgrade().is_some() {
                ctx.ask(
                    "downloader",
                    "sync_sources",
                    json!({"source_schema":1,"sources":sources,"scope":scope}),
                )
                .await
            } else {
                Outcome::Error(denied())
            }
        }));
    }
    async fn finish_sources(&mut self) -> Result<Value> {
        let job = self.catalog_sync.mirror.sources.take().ok_or_else(failed)?;
        ok(job.await.map_err(|_| failed())?)
    }
    pub(super) async fn metadata_handshake(&mut self, ctx: &Ctx, mut p: Value) -> Result<Value> {
        // Only an explicit local refresh waits for Downloader to persist its rules.
        let refresh =
            p.as_object_mut().and_then(|o| o.remove("refresh_sources")) == Some(json!(true));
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
        if cfg["metadata_policy"] != *policy || self.catalog_sync.mirror.scope.is_none() {
            cfg["metadata_policy"] = policy.clone();
            cfg["metadata_revoked"] = json!(false);
            if changed {
                cfg["catalog_epoch"] = json!(format!("{:032x}", rand::random::<u128>()));
            }
            ctx.settings().set(cfg)?;
        }
        if changed || self.catalog_sync.mirror.scope.is_none() {
            self.attach_catalog(ctx, false);
        } else if first {
            self.refresh_metadata(ctx, false);
        }
        if first && let Some(rows) = result.as_object_mut().and_then(|o| o.remove("hitlist")) {
            // Optional metadata must never interrupt playback or catalog sync.
            let _ = self.hitlist(ctx, Some(rows));
        }
        if let Some(sources) = result
            .as_object_mut()
            .and_then(|page| page.remove("downloader_sources"))
            && first
            && self.catalog_sync.mirror.scope.is_some()
        {
            if result.get("source_schema").is_some_and(|v| v != 1) || !portable(&sources) {
                if refresh {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Unsupported source catalog. Update Downloader on both devices.",
                    ));
                }
                return Ok(result);
            }
            self.apply_sources(ctx, sources);
            if refresh {
                result["source_count"] = self.finish_sources().await?["count"].clone();
            }
        } else if refresh {
            return Err(ApiError::new(
                ErrorCode::NotInstalled,
                "No source catalog received. Check Downloader on the server and try again.",
            ));
        }
        Ok(result)
    }
    // A single read transaction pins permissions and pages to the same handshake.
    // A missing snapshot never triggers a network request from the DJ picker.
    pub(super) fn dj_sources(&self, ctx: &Ctx, p: &Value, snapshot: bool) -> Result<Value> {
        use sha2::{Digest, Sha256};
        let list = p.as_object().ok_or_else(bad)?.is_empty();
        let absent = || {
            if list {
                Ok(json!([]))
            } else if snapshot {
                Ok(Value::Null)
            } else {
                Err(denied())
            }
        };
        let (Some(scope), Some(peer)) = (
            self.catalog_sync.mirror.scope.as_deref(),
            self.peer.as_ref(),
        ) else {
            return absent();
        };
        if self.host || scope.is_empty() || ctx.settings().get()["metadata_revoked"] == true {
            return absent();
        }
        let mut conn = db(&ctx.data_dir()).map_err(|_| failed())?;
        let tx = conn.transaction().map_err(|_| failed())?;
        let mut stmt = tx
            .prepare("SELECT data FROM catalog WHERE scope=? AND query=?")
            .map_err(|_| failed())?;
        let mut cached = |key: Value| -> Result<Value> {
            let data = stmt
                .query_row(params![scope, key.to_string()], |r| r.get::<_, String>(0))
                .optional()
                .map_err(|_| failed())?;
            data.map(|s| serde_json::from_str(&s).map_err(|_| failed()))
                .unwrap_or(Ok(Value::Null))
        };
        let profiles = cached(json!(["profiles"]))?;
        let mut out = Vec::new();
        for profile in profiles.as_array().into_iter().flatten() {
            let owner = profile["id"].as_str().ok_or_else(failed)?;
            if !list && p["owner"] != owner {
                continue;
            }
            let shares = cached(json!(["shares", owner]))?;
            for share in shares.as_array().into_iter().flatten() {
                if share["can_copy"] != true
                    || share["owner"] != owner
                    || !matches!(share["kind"].as_str(), Some("playlist" | "crate"))
                    || (!list && share["id"] != p["id"])
                {
                    continue;
                }
                let Some((device, id)) = share["id"].as_str().and_then(|key| key.split_once(':'))
                else {
                    continue;
                };
                if share["device"] != device {
                    continue;
                }
                let mut page = |start: usize| cached(json!(["page", owner, device, id, start]));
                let mut first = page(0)?;
                if first.is_null() && list {
                    first = json!({"device":device,"id":id,"kind":share["kind"],"total":share["count"].as_u64().unwrap_or(0)});
                }
                if first["device"] != device
                    || first["id"] != id
                    || !matches!(first["kind"].as_str(), Some("playlist" | "crate" | "smart"))
                {
                    continue;
                }
                let total = first["total"]
                    .as_u64()
                    .filter(|n| *n <= 100000)
                    .ok_or_else(failed)? as usize;
                if list {
                    let device_name = profile["devices"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|d| d["id"] == device)
                        .and_then(|d| d["name"].as_str());
                    // The share index uses playlist + smart before a station page is cached.
                    let kind = if share["kind"] == "playlist" && share["smart"] == true {
                        json!("smart")
                    } else {
                        first["kind"].clone()
                    };
                    let mut row = json!({"id":share["id"],"owner":owner,"owner_name":profile["name"],"device":device,"name":share["name"],"kind":kind,"total":total});
                    if let Some(name) = device_name {
                        row["device_name"] = json!(name);
                    }
                    out.push(row);
                    continue;
                }
                let (mut offset, end) = if snapshot {
                    if (share["mirrored"] == true && !share["mirror_version"].is_string())
                        || share["mirror_version"] != first["mirror_version"]
                    {
                        return absent();
                    }
                    (0, total)
                } else {
                    let offset = p["offset"]
                        .as_u64()
                        .filter(|n| *n <= total as u64)
                        .ok_or_else(bad)? as usize;
                    let limit = p["limit"]
                        .as_u64()
                        .filter(|n| (1..=200).contains(n))
                        .ok_or_else(bad)? as usize;
                    (offset, (offset + limit).min(total))
                };
                let prefix = format!("server:{:x}:", Sha256::digest(peer.certificate.as_bytes()));
                let mut ids = Vec::new();
                while offset < end {
                    let start = offset / 200 * 200;
                    let later;
                    let data = if start == 0 {
                        &first
                    } else {
                        later = page(start)?;
                        &later
                    };
                    if data["device"] != device
                        || data["id"] != id
                        || data["revision"] != first["revision"]
                        || data["total"] != first["total"]
                        || data["kind"] != first["kind"]
                        || data["mirror_version"] != first["mirror_version"]
                    {
                        return absent();
                    }
                    let stop = end.min(start + 200);
                    let chunk = data["song_ids"]
                        .as_array()
                        .and_then(|a| a.get(offset - start..stop - start))
                        .ok_or_else(failed)?;
                    for song in chunk
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|v| playback_sessions::valid_id(v))
                    {
                        ids.push(format!("{prefix}{song}"));
                    }
                    offset = stop;
                }
                if snapshot {
                    if ids.is_empty() {
                        return absent();
                    }
                    let mut playlist = share.clone();
                    if first["kind"] == "smart" || share["smart"] == true {
                        playlist["kind"] = json!("smart");
                        playlist["smart"] = json!(true);
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO recent_lists VALUES(?,?,?,?)",
                        params![scope, owner, share["id"].as_str(), now()],
                    )
                    .map_err(|_| failed())?;
                    drop(stmt);
                    tx.commit().map_err(|_| failed())?;
                    return Ok(json!({"playlist":playlist,"song_ids":ids}));
                }
                return Ok(
                    json!({"song_ids":ids,"total":total,"next_offset":end,"revision":first["revision"]}),
                );
            }
        }
        if list {
            Ok(Value::Array(out))
        } else {
            absent()
        }
    }

    // Refresh only the requested summary without waiting for track pages or books.
    pub(super) async fn checkout_summary(
        &mut self,
        ctx: &Ctx,
        p: &Value,
        cached: Option<Value>,
    ) -> Result<Value> {
        let key = query("profile_call", p).ok_or_else(bad)?;
        let request =
            json!({"method":p["method"],"params":{"from_profile":p["params"]["from_profile"]}});
        let mut task = Fetch {
            ctx: ctx.clone(),
            peer: self.peer.clone().ok_or_else(denied)?,
            key: self.key.clone().ok_or_else(denied)?,
            scope: self.catalog_sync.mirror.scope.clone().ok_or_else(denied)?,
            generation: Arc::downgrade(&self.catalog_sync.catalog_generation),
            rows: Default::default(),
        };
        self.catalog_sync
            .mirror
            .pulls
            .retain(|_, job| !job.is_finished());
        let name = key.clone();
        let ctx = ctx.clone();
        let notify = ctx.clone();
        let shares = p["method"] == "share_items";
        let background = p["params"]["wait"] != true;
        let pull = async move {
            let result = task.get("profile_call", request).await;
            task.generation.upgrade().ok_or_else(denied)?;
            match result {
                Ok(rows) if rows.is_array() => {
                    save_summary(&ctx.data_dir(), &task.scope, &key, &rows)
                        .map_err(|_| failed())?;
                    Ok(rows)
                }
                Ok(_) => Err(bad()),
                Err(e) => {
                    if e.code == ErrorCode::Denied && shares {
                        save_summary(&ctx.data_dir(), &task.scope, &key, &json!([]))
                            .map_err(|_| failed())?;
                    } else if e.code == ErrorCode::Denied {
                        let _ = publish(&ctx.data_dir(), &task.scope, &Default::default());
                    }
                    Err(e)
                }
            }
        };
        if background {
            let ctx = notify;
            if let std::collections::hash_map::Entry::Vacant(entry) =
                self.catalog_sync.mirror.pulls.entry(name)
            {
                let old = cached.clone();
                entry.insert(tokio::spawn(async move {
                    match pull.await {
                        Ok(rows) if old.as_ref() == Some(&rows) => (),
                        Ok(_) => ctx.announce("server.summary_changed", json!({})),
                        Err(e) => ctx.announce(
                            "server.summary_changed",
                            json!({"error":e.message,"denied":e.code==ErrorCode::Denied}),
                        ),
                    }
                }));
            }
            return Ok(cached.unwrap_or_else(|| json!([])));
        }
        if let Some(job) = self.catalog_sync.mirror.pulls.remove(&name) {
            job.abort();
        }
        pull.await
    }
    pub(super) async fn playlist_page(
        &self,
        ctx: &Ctx,
        p: Value,
        revalidate: bool,
    ) -> Result<Value> {
        let Some(scope) = self.catalog_sync.mirror.scope.as_deref() else {
            return self.send(ctx, "device_playlists", p).await;
        };
        let key = query("device_playlists", &p).ok_or_else(bad)?;
        let dir = ctx.data_dir();
        let owner = p["from_profile"].as_str().ok_or_else(bad)?;
        let list = format!(
            "{}:{}",
            p["device"].as_str().ok_or_else(bad)?,
            p["id"].as_str().ok_or_else(bad)?
        );
        let mut request = p.clone();
        let cached = read(&dir, scope, &key);
        let page = if !revalidate
            && cached
                .as_ref()
                .is_some_and(|v| v["mirror_version"] == p["mirror_version"])
        {
            cached.ok_or_else(failed)?
        } else {
            if revalidate && let Some(value) = &cached {
                revalidate_page(&mut request, value);
            }
            match self.send(ctx, "device_playlists", request).await {
                Ok(data) if data["_unchanged"] == true => cached.ok_or_else(failed)?,
                Err(e) if matches!(e.code, ErrorCode::Denied | ErrorCode::NotFound) => {
                    let prefix = page_prefix(
                        owner,
                        p["device"].as_str().ok_or_else(bad)?,
                        p["id"].as_str().ok_or_else(bad)?,
                    );
                    let mut epoch = self
                        .catalog_sync
                        .mirror
                        .page_epoch
                        .lock()
                        .map_err(|_| failed())?;
                    *epoch = epoch.wrapping_add(1);
                    evict_pages(&dir, scope, &prefix).map_err(|_| failed())?;
                    return Err(e);
                }
                Err(e) => offline_page(&p, cached, e)?,
                Ok(data) => {
                    if data["device"] != p["device"]
                        || data["id"] != p["id"]
                        || data["song_ids"].as_array().is_none_or(|a| a.len() > 200)
                    {
                        return Err(failed());
                    }
                    let mut epoch = self
                        .catalog_sync
                        .mirror
                        .page_epoch
                        .lock()
                        .map_err(|_| failed())?;
                    *epoch = epoch.wrapping_add(1);
                    save_summary(&dir, scope, &key, &data).map_err(|_| failed())?;
                    data
                }
            }
        };
        db(&dir)
            .and_then(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO recent_lists VALUES(?,?,?,?)",
                    params![scope, owner, list, now()],
                )
            })
            .map_err(|_| failed())?;
        Ok(page)
    }

    pub(super) fn mirrored(&self, ctx: &Ctx, m: &str, p: &Value) -> Option<Value> {
        read(
            &ctx.data_dir(),
            self.catalog_sync.mirror.scope.as_deref()?,
            &query(m, p)?,
        )
    }
    pub(super) fn refresh_metadata(&mut self, ctx: &Ctx, reset: bool) {
        if let Some(old) = self.catalog_sync.mirror.job.take() {
            if !reset && !old.is_finished() {
                self.catalog_sync.mirror.job = Some(old);
                return;
            }
            old.abort();
        }
        let generation = Arc::downgrade(&self.catalog_sync.catalog_generation);
        let scope = self.catalog_sync.mirror.scope.clone();
        let ctx = ctx.clone();
        let auth = self.peer.clone().zip(self.key.clone());
        let fetch = scope.clone().zip(auth);
        let page_epoch = self.catalog_sync.mirror.page_epoch.clone();
        if reset {
            let _ = db(&ctx.data_dir()).and_then(|db| db.execute("DELETE FROM catalog", []));
        }
        self.catalog_sync.mirror.job = Some(tokio::spawn(async move {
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
            // Preserve newer summary checkouts while track pages are arriving.
            let dir = task.ctx.data_dir();
            let scope = task.scope.clone();
            let summaries = || -> rusqlite::Result<std::collections::BTreeMap<String, String>> {
                let conn = db(&dir)?;
                let mut stmt = conn.prepare(r#"SELECT query,data FROM catalog WHERE scope=? AND (query='["profiles"]' OR query LIKE '["shares",%')"#)?;
                stmt.query_map([&scope], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            };
            let Ok(start_epoch) = page_epoch.lock().map(|v| *v) else {
                return;
            };
            let Ok(before) = summaries() else { return };
            let result = task.collect().await;
            if task.generation.upgrade().is_none() {
                return;
            }
            if result.is_ok() {
                let Ok(current) = summaries() else { return };
                if before.keys().any(|k| !current.contains_key(k)) {
                    return;
                }
                for (key, data) in current {
                    if before.get(&key) != Some(&data) {
                        let Ok(value) = serde_json::from_str(&data) else {
                            return;
                        };
                        task.rows.insert(key, value);
                    }
                }
            }
            match result {
                Ok(()) => {
                    // Serialize the comparison and publication with foreground writes.
                    if let Ok(epoch) = page_epoch.lock()
                        && *epoch == start_epoch
                    {
                        let _ = publish(&task.ctx.data_dir(), &task.scope, &task.rows);
                    }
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
    #[test]
    fn roster_checkout_keeps_other_cached_data_and_isolates_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let key = query("profile_call", &json!({"method":"profiles"})).unwrap();
        publish(
            dir.path(),
            "one",
            &[(String::from("songs"), json!([1]))].into(),
        )
        .unwrap();
        save_summary(dir.path(), "one", &key, &json!([{"name":"Before"}])).unwrap();
        save_summary(dir.path(), "one", &key, &json!([{"name":"After"}])).unwrap();
        assert_eq!(read(dir.path(), "one", &key).unwrap()[0]["name"], "After");
        assert_eq!(read(dir.path(), "one", "songs"), Some(json!([1])));
        assert!(read(dir.path(), "two", &key).is_none());
    }

    #[test]
    fn only_recent_details_are_refreshed() {
        let dir = tempfile::tempdir().unwrap();
        db(dir.path())
            .unwrap()
            .execute("INSERT INTO recent_lists VALUES('a','p','d:l',10)", [])
            .unwrap();
        assert_eq!(
            recent_lists(dir.path(), "a", 9 + 7 * 86400).unwrap().len(),
            1
        );
        assert!(
            recent_lists(dir.path(), "a", 10 + 7 * 86400)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn dj_sources_stays_local_and_requires_active_scope_share_and_matching_pages() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), dir.path().into());
        std::fs::create_dir_all(ctx.data_dir()).unwrap();
        let mut client = Server::new(false);
        client.peer = Some(Peer {
            address: "127.0.0.1:1".parse().unwrap(),
            certificate: "test".into(),
            device: "p".into(),
        });
        client.catalog_sync.mirror.scope = Some("one".into());
        let req = |params| Request {
            id: 1,
            engine: "server".parse().unwrap(),
            method: "dj_sources".into(),
            params,
            origin: Origin::LocalUi,
        };
        let detail = json!({"owner":"u","id":"host:a","offset":198,"limit":4});
        assert!(client.run(&ctx, req(detail.clone())).await.is_err());
        let mut first = vec![json!("s"); 200];
        first[199] = Value::Null;
        let page = |offset| {
            query(
                "device_playlists",
                &json!({"from_profile":"u","device":"host","id":"a","offset":offset,"limit":200}),
            )
            .unwrap()
        };
        let mut rows = std::collections::BTreeMap::from([
            (
                json!(["profiles"]).to_string(),
                json!([{"id":"u","name":"Owner","devices":[{"id":"host","name":"Desktop"}]}]),
            ),
            (
                json!(["shares", "u"]).to_string(),
                json!([{"owner":"u","id":"host:a","device":"host","name":"Dance","kind":"playlist","can_copy":true}]),
            ),
            (
                page(0),
                json!({"device":"host","id":"a","kind":"smart","total":202,"song_ids":first,"revision":"1"}),
            ),
            (
                page(200),
                json!({"device":"host","id":"a","kind":"smart","total":202,"song_ids":["x","s"],"revision":"1"}),
            ),
        ]);
        publish(&ctx.data_dir(), "one", &rows).unwrap();
        let list = client.run(&ctx, req(json!({}))).await.unwrap();
        assert_eq!(
            list,
            json!([{"owner":"u","owner_name":"Owner","device":"host","device_name":"Desktop","id":"host:a","name":"Dance","kind":"smart","total":202}])
        );
        let got = client.run(&ctx, req(detail.clone())).await.unwrap();
        let id = |s: &str| format!("server:{:x}:{s}", Sha256::digest(b"test"));
        assert_eq!(got["song_ids"], json!([id("s"), id("x"), id("s")]));
        assert_eq!(got["next_offset"], 202);
        let snapshot = || Request {
            origin: Origin::Engine {
                engine: "playlists".parse().unwrap(),
            },
            ..req(json!({"owner":"u","id":"host:a"}))
        };
        assert!(client.run(&ctx, snapshot()).await.is_err());
        ctx.settings()
            .set(json!({"dj_source":{"peer":dj_identity("test","p"),"owner":"dad"}}))
            .unwrap();
        let mix = client.run(&ctx, snapshot()).await.unwrap();
        assert_eq!(mix["playlist"]["kind"], "smart");
        assert_eq!(mix["song_ids"].as_array().unwrap().len(), 201);
        assert_eq!(mix["song_ids"][199], id("x"));
        assert!(mix["dj_scope"].is_string());
        rows.get_mut(&page(200)).unwrap()["revision"] = json!("2");
        publish(&ctx.data_dir(), "one", &rows).unwrap();
        assert!(client.run(&ctx, snapshot()).await.unwrap().is_null());
        rows.get_mut(&page(200)).unwrap()["revision"] = json!("1");
        publish(&ctx.data_dir(), "one", &rows).unwrap();
        let mut untrusted = req(detail.clone());
        untrusted.origin = Origin::Engine {
            engine: "dj".parse().unwrap(),
        };
        assert!(client.run(&ctx, untrusted).await.is_err());
        client.catalog_sync.mirror.scope = Some("two".into());
        assert!(client.run(&ctx, snapshot()).await.unwrap().is_null());
        assert_eq!(client.run(&ctx, req(json!({}))).await.unwrap(), json!([]));
        assert!(client.run(&ctx, req(detail.clone())).await.is_err());
        client.catalog_sync.mirror.scope = Some("one".into());
        let key = json!(["shares", "u"]).to_string();
        rows.get_mut(&key).unwrap()[0]["mirror_version"] = json!("v2");
        publish(&ctx.data_dir(), "one", &rows).unwrap();
        assert!(client.run(&ctx, snapshot()).await.unwrap().is_null());
        rows.get_mut(&key).unwrap()[0]["mirror_version"] = Value::Null;
        rows.remove(&page(200));
        publish(&ctx.data_dir(), "one", &rows).unwrap();
        assert!(client.run(&ctx, snapshot()).await.unwrap().is_null());
        assert!(client.run(&ctx, req(detail.clone())).await.is_err());
        rows.remove(&page(0));
        rows.get_mut(&json!(["shares", "u"]).to_string()).unwrap()[0]["smart"] = json!(true);
        publish(&ctx.data_dir(), "one", &rows).unwrap();
        let uncached = client.run(&ctx, req(json!({}))).await.unwrap();
        assert_eq!(uncached[0]["kind"], "smart");
        rows.get_mut(&json!(["shares", "u"]).to_string()).unwrap()[0]["can_copy"] = json!(false);
        publish(&ctx.data_dir(), "one", &rows).unwrap();
        assert_eq!(client.run(&ctx, req(json!({}))).await.unwrap(), json!([]));
        assert!(
            client
                .run(
                    &ctx,
                    req(json!({"owner":"u","id":"host:a","offset":0,"limit":1}))
                )
                .await
                .is_err()
        );
        assert!(fake.calls.lock().unwrap().is_empty());
    }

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
        assert!(export_sources(&ctx, false, false).await.is_none());
        assert!(fake.calls.lock().unwrap().is_empty());
        let page = sync_device(&ctx, params(), "phone").await.unwrap();
        assert_eq!(page["downloader_sources"], sources);
        assert_eq!(page["source_schema"], 1);
        assert!(!page.to_string().contains("private"));
        reply(json!({"sources":[{"amp_runtime":"direct","run":["python"]}]}));
        assert!(export_sources(&ctx, true, true).await.is_none());
        reply(json!({"source_schema":2,"sources":[]}));
        assert!(export_sources(&ctx, true, true).await.is_none());
        assert!(!portable(&json!([{"amp_runtime":"direct","name":"video",
            "hosts":[{"secret":"private"}]}])));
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
        client.catalog_sync.mirror.scope = Some("one".into());
        fake.replies.lock().unwrap().insert(
            "downloader.sync_sources".into(),
            Outcome::Ok(json!({"count":1})),
        );
        client.apply_sources(&ctx, page["downloader_sources"].clone());
        assert_eq!(client.finish_sources().await.unwrap()["count"], 1);
        let mut reconnect = Server::new(false);
        reconnect.catalog_sync.mirror.scope = Some("one".into());
        assert_eq!(reconnect.source_snapshot(&ctx)["sources"], sources);
        reconnect.catalog_sync.mirror.scope = Some("two".into());
        assert_eq!(reconnect.source_snapshot(&ctx)["sources"], json!([]));
        client.attach_catalog(&ctx, false);
        reconnect.catalog_sync.mirror.scope = Some("one".into());
        assert_eq!(reconnect.source_snapshot(&ctx)["sources"], json!([]));
        assert!(client.finish_sources().await.is_ok());
        let calls = fake.calls.lock().unwrap();
        let updates: Vec<_> = calls
            .iter()
            .filter(|r| r.method == "sync_sources")
            .map(|r| &r.params)
            .collect();
        assert_eq!(updates.len(), 2);
        assert_eq!(
            updates[0],
            &json!({"source_schema":1,"sources":sources,"scope":"one"})
        );
        assert_eq!(updates[1]["sources"], json!([]));
    }
    #[test]
    fn regular_page_revalidates_same_count_replacement() {
        let old = json!({"total":2,"song_ids":["a","b"]});
        let new = json!({"total":2,"song_ids":["a","c"]});
        let mut request = json!({"mirror_version":null});
        revalidate_page(&mut request, &old);
        let reordered = json!({"total":2,"song_ids":["b","a"]});
        assert_eq!(conditional(&request, reordered.clone()), reordered);
        assert_eq!(conditional(&request, old), json!({"_unchanged":true}));
        assert_eq!(conditional(&request, new.clone()), new);
        let mut versioned = json!({"mirror_version":"v1"});
        let original = json!({"mirror_version":"v1","total":2,"song_ids":["a", null]});
        let changed = json!({"mirror_version":"v1","total":2,"song_ids":["a","b"]});
        revalidate_page(&mut versioned, &original);
        assert_eq!(
            conditional(&versioned, original.clone()),
            json!({"_unchanged":true})
        );
        assert_eq!(conditional(&versioned, changed.clone()), changed);
        let disconnected =
            || ApiError::new(ErrorCode::Failed, "The secure server connection failed.");
        assert_eq!(
            offline_page(&versioned, Some(original.clone()), disconnected()).unwrap(),
            original
        );
        assert!(offline_page(&versioned, Some(original.clone()), denied()).is_err());
        versioned["mirror_version"] = json!("v2");
        assert!(offline_page(&versioned, Some(original), disconnected()).is_err());
    }

    #[test]
    fn revoked_list_evicts_all_pages_only_for_its_profile_and_scope() {
        let dir = tempfile::tempdir().unwrap();
        let key = |owner, id, start| json!(["page", owner, "pc", id, start]).to_string();
        let first = key("dad", "a_%", 0);
        let second = key("dad", "a_%", 200);
        let other = key("dad", "a_%2", 0);
        let sibling = key("mom", "a_%", 0);
        let row = json!({"song_ids":["a","b"]});
        for item in [&first, &second, &other, &sibling] {
            save_summary(dir.path(), "one", item, &row).unwrap();
        }
        save_summary(dir.path(), "two", &first, &row).unwrap();
        evict_pages(dir.path(), "one", &page_prefix("dad", "pc", "a_%")).unwrap();
        for item in [&first, &second] {
            assert!(read(dir.path(), "one", item).is_none());
        }
        for item in [&other, &sibling] {
            assert_eq!(read(dir.path(), "one", item), Some(row.clone()));
        }
        assert_eq!(read(dir.path(), "two", &first), Some(row));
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
