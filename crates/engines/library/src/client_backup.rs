//! Only a paired client runs this worker. Do not hold Library while awaiting Server.
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Worker {
    task: tokio::task::JoinSet<()>,
    status: Arc<Mutex<Value>>,
}
pub(super) async fn original_preview(
    engine: &mut LibraryEngine,
    ctx: &Ctx,
    id: &str,
) -> Result<Value, ApiError> {
    let i = engine.index.lookup(id)?;
    let l = &engine.index.locations[i];
    let profile = ctx.data_dir().parent().ok_or_else(bad)?.to_owned();
    if !eligible(&engine.index, l, &profile) || engine.book_roots.covers(l) {
        return Err(missing());
    }
    let Outcome::Ok(Value::String(source)) = ctx.ask("server", "catalog_source", json!({})).await
    else {
        return Err(missing());
    };
    let row = json!({"id":id,"stamp":stamp(l)});
    let (r, done) = receipt(
        &open(&ctx.data_dir().join("client-backup.sqlite3"))?,
        &source,
        &row,
    )?
    .ok_or_else(missing)?;
    if r["exact"] == false {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "A matching recording is not an exact backup.",
        ));
    }
    let remote = format!("server:{source}:{}", r["song_id"].as_str().ok_or_else(bad)?);
    let path = l.root.join(&l.relative);
    if path.canonicalize().map_err(|_| missing())? != path {
        return Err(missing());
    }
    let hash = cleanup::verified(ctx, &remote, path.clone()).await?;
    if r["id"] != hash {
        return Err(missing());
    }
    Ok(
        json!({"id":id,"backed_up":true,"analyzed":done,"server_id":remote,"sha256":hash,"path":path,"bytes":l.size,"android_confirmation":true}),
    )
}
fn stamp(l: &Location) -> Value {
    json!([l.size, l.modified])
}
fn eligible(index: &Index, l: &Location, profile: &Path) -> bool {
    index.privacy.shared(l)
        && !l.root.starts_with(profile)
        && !network::network(&l.root.to_string_lossy())
        && !network::network(&l.folder.to_string_lossy())
        && l.modified.is_some()
        && l.size > 0
}
// An explicit server-specific selection permits reads only, never cleanup or tag writes.
fn selected(settings: &Value, source: &str, id: &str) -> bool {
    source.len() == 64
        && source.bytes().all(|b| b.is_ascii_hexdigit())
        && settings["backup_selection"][source][id] == true
}
impl LibraryEngine {
    pub(super) async fn backup_method(
        &mut self,
        ctx: &Ctx,
        req: Request,
    ) -> Result<Value, ApiError> {
        let p = req.params;
        let caller = match &req.origin {
            Origin::Engine { engine } => engine.as_str(),
            Origin::LocalUi => "ui",
            _ => "",
        };
        match (caller, req.method.as_str()) {
            ("ui", "backup_status") => Ok(self.backup.status.lock().map_err(|_| failed())?.clone()),
            ("library", "backup_page") => {
                self.pump(ctx);
                let offset = p["offset"].as_u64().ok_or_else(bad)? as usize;
                let profile = ctx.data_dir().parent().ok_or_else(bad)?.to_owned();
                let settings = ctx.settings().get();
                let source = p["source"].as_str().ok_or_else(bad)?;
                let rows = self
                    .index
                    .locations
                    .iter()
                    .skip(offset)
                    .take(128)
                    .filter(|l| {
                        !self.book_roots.covers(l)
                            && (eligible(&self.index, l, &profile)
                                || (selected(&settings, source, &l.id)
                                    && self.index.privacy.shared(l)
                                    && !l.root.starts_with(&profile)
                                    && l.modified.is_some()
                                    && l.size > 0))
                    })
                    .map(|l| json!({"id":l.id,"stamp":stamp(l),"read_only":!eligible(&self.index,l,&profile)}))
                    .collect::<Vec<_>>();
                Ok(
                    json!({"rows":rows,"more":offset.saturating_add(128)<self.index.locations.len()}),
                )
            }
            ("server", "backup_match") => {
                let remote: visibility::audio_id::AudioId = parse(p["audio_id"].clone())?;
                if remote.fp.len() > 16384 {
                    return Err(bad());
                }
                for (l, t) in self.index.locations.iter().zip(&self.index.library.tracks) {
                    if !self.index.privacy.shared(l) {
                        continue;
                    }
                    let Some(v) = t.preparation.extensions.get("audio_id") else {
                        continue;
                    };
                    if let Ok(local) = parse::<visibility::audio_id::AudioId>(v.clone())
                        && local.duration_ms.abs_diff(remote.duration_ms) < 1500
                        && visibility::audio_id::match_audio(&local, &remote)
                            == visibility::audio_id::Match::Version
                        && l.root.join(&l.relative).is_file()
                    {
                        return Ok(json!(l.id));
                    }
                }
                Ok(Value::Null)
            }
            ("library", "backup_item" | "backup_apply") => {
                let item = req.method == "backup_item";
                let id = p["id"].as_str().ok_or_else(bad)?;
                let i = self.index.lookup(id)?;
                let l = &self.index.locations[i];
                let profile = ctx.data_dir().parent().ok_or_else(bad)?.to_owned();
                let requested = item
                    && !l.root.starts_with(&profile)
                    && self.index.privacy.shared(l)
                    && l.modified.is_some()
                    && l.size > 0
                    && selected(
                        &ctx.settings().get(),
                        p["source"].as_str().unwrap_or_default(),
                        id,
                    );
                if (!eligible(&self.index, l, &profile) && !requested)
                    || self.book_roots.covers(l)
                    || stamp(l) != p["stamp"]
                {
                    return Err(missing());
                }
                let path = l.root.join(&l.relative);
                let t = &self.index.library.tracks[i];
                if item {
                    let ext = &t.preparation.extensions;
                    return Ok(
                        json!({"title":t.title,"path":path,"size":l.size,"audio_id":ext.get("audio_id"),"audio_hash":ext.get("audio_hash")}),
                    );
                }
                let meta = path.symlink_metadata().map_err(|_| missing())?;
                if !meta.is_file()
                    || meta.len() != l.size
                    || meta.modified().ok() != l.modified
                    || path.canonicalize().map_err(|_| missing())? != path
                {
                    return Err(missing());
                }
                if !matches!(
                    analysis::state(&t.preparation),
                    Analysis::Waiting | Analysis::Failed
                ) {
                    return Ok(Value::Null);
                }
                let fields = &p["fields"];
                if !fields
                    .as_object()
                    .is_some_and(|m| m.values().any(|v| v["source"] == "deep"))
                {
                    return Err(bad());
                }
                self.analysis_request(
                    "apply_analysis",
                    json!({"id":id,"state":"done","fields":fields}),
                    ctx,
                )
                .await
            }
            _ => Err(ApiError::new(ErrorCode::Denied, "Access was denied.")),
        }
    }
}
fn open(path: &Path) -> Result<Connection, ApiError> {
    let db = Connection::open(path).map_err(|_| failed())?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS receipts(source TEXT,id TEXT,stamp TEXT,receipt TEXT,done INTEGER,PRIMARY KEY(source,id))").map_err(|_|failed())?;
    Ok(db)
}
fn receipt(db: &Connection, source: &str, row: &Value) -> Result<Option<(Value, bool)>, ApiError> {
    let result: Option<(String, bool)> = db
        .query_row(
            "SELECT receipt,done FROM receipts WHERE source=? AND id=? AND stamp=?",
            params![
                source,
                row["id"].as_str().ok_or_else(bad)?,
                row["stamp"].to_string()
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|_| failed())?;
    result
        .map(|(s, b)| Ok((serde_json::from_str(&s).map_err(|_| failed())?, b)))
        .transpose()
}
pub(super) fn aliases(
    index: &Index,
    path: &Path,
    source: &str,
    links: Value,
) -> Result<Value, ApiError> {
    let mut result = json!({});
    let links = links.as_object().ok_or_else(bad)?;
    if links.is_empty() || !path.try_exists().map_err(|_| failed())? {
        return Ok(result);
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| failed())?;
    for (old, current) in links {
        let Some(id) = current.as_str() else { continue };
        let loc = &index.locations[index.lookup(id)?];
        if loc.modified.is_none() || loc.size == 0 {
            continue;
        }
        let revision = stamp(loc);
        let Some((r, true)) = receipt(&db, source, &json!({"id":old,"stamp":revision}))? else {
            continue;
        };
        if r["exact"] == false
            || receipt(&db, source, &json!({"id":id,"stamp":revision}))?.is_some()
        {
            continue;
        }
        result[id] = if result.get(id).is_none() {
            json!(old)
        } else {
            Value::Null
        };
    }
    Ok(result)
}
fn save(db: &Connection, source: &str, row: &Value, r: &Value, done: bool) -> Result<(), ApiError> {
    db.execute(
        "INSERT OR REPLACE INTO receipts VALUES (?,?,?,?,?)",
        params![
            source,
            row["id"].as_str().ok_or_else(bad)?,
            row["stamp"].to_string(),
            r.to_string(),
            done
        ],
    )
    .map_err(|_| failed())?;
    Ok(())
}
fn publish(ctx: &Ctx, status: &Mutex<Value>, v: Value) {
    if let Ok(mut s) = status.lock()
        && *s != v
    {
        *s = v.clone();
        ctx.announce("library.backup", v)
    }
}
fn server_only_result(row: &Value, fields: &Value) -> bool {
    row["read_only"] == true
        && fields
            .as_object()
            .is_some_and(|m| m.values().any(|v| v["source"] == "deep"))
}
async fn sync_lists(ctx: &Ctx, source: &str, state: &mut Value) {
    let (count, error) = match ctx
        .ask("server", "backup_playlists", json!({"source": source}))
        .await
    {
        Outcome::Ok(v) => (v["playlists"].clone(), Value::Null),
        Outcome::Error(e) => (Value::Null, json!(e.message)),
    };
    state["playlists"] = count;
    state["playlist_error"] = error;
}
async fn cycle(ctx: &Ctx, status: &Mutex<Value>) -> Result<(), ApiError> {
    let Outcome::Ok(Value::String(source)) = ctx.ask("server", "catalog_source", json!({})).await
    else {
        return Err(missing());
    };
    if source.len() != 64 || !source.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let db = open(&ctx.data_dir().join("client-backup.sqlite3"))?;
    let (mut offset, mut backed, mut same_version, mut pending, mut analyzed) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut state = json!({"state":"checking","verified":0,"pending":0,"analyzed":0,"matched":0});
    sync_lists(ctx, &source, &mut state).await;
    publish(ctx, status, state.clone());
    let mut last_sync = std::time::Instant::now();
    loop {
        let Outcome::Ok(page) = ctx
            .ask(
                "library",
                "backup_page",
                json!({"offset":offset,"source":source}),
            )
            .await
        else {
            return Err(failed());
        };
        for row in page["rows"].as_array().ok_or_else(bad)? {
            // A full audio pass can take hours. Keep lists current between uploads.
            if last_sync.elapsed() >= Duration::from_secs(30) {
                sync_lists(ctx, &source, &mut state).await;
                publish(ctx, status, state.clone());
                last_sync = std::time::Instant::now();
            }
            let (r, done) = match receipt(&db, &source, row)? {
                Some(pair) => pair,
                None => {
                    let mut request = row.clone();
                    request["source"] = json!(source);
                    state["state"] = json!("uploading");
                    state["id"] = row["id"].clone();
                    publish(ctx, status, state.clone());
                    // Resolve before entering Server. Library may itself be waiting on Server.
                    let Outcome::Ok(song) = ctx.ask("library", "backup_item", &request).await
                    else {
                        pending += 1;
                        continue;
                    };
                    request["song"] = song;
                    let Outcome::Ok(r) = ctx.ask("server", "backup_audio", request).await else {
                        pending += 1;
                        continue;
                    };
                    if !r["song_id"].is_string()
                        || (r["exact"] != false
                            && !r["id"].as_str().is_some_and(|s| {
                                s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
                            }))
                    {
                        return Err(bad());
                    }
                    save(&db, &source, row, &r, false)?;
                    (r, false)
                }
            };
            if r["exact"] == false {
                same_version += 1
            } else {
                backed += 1
            }
            if done {
                analyzed += 1
            } else if let Outcome::Ok(reply) = ctx
                .ask(
                    "server",
                    "upload_result",
                    json!({"source":source,"song_id":r["song_id"]}),
                )
                .await
                && reply["song_id"] == r["song_id"]
                && reply["source"] == source
                && reply["fields"].is_object()
            {
                let mut update = row.clone();
                update["fields"] = reply["fields"].clone();
                // Explicit NAS selections allow upload but never local metadata writes.
                if server_only_result(row, &reply["fields"])
                    || (row["read_only"] != true
                        && matches!(
                            ctx.ask("library", "backup_apply", update).await,
                            Outcome::Ok(_)
                        ))
                {
                    save(&db, &source, row, &r, true)?;
                    analyzed += 1
                }
            }
            state["verified"] = json!(backed);
            state["matched"] = json!(same_version);
            state["analyzed"] = json!(analyzed);
        }
        if page["more"] != true {
            break;
        }
        offset += 128;
    }
    state["pending"] = json!(pending);
    state["id"] = Value::Null;
    state["state"] = json!(if pending > 0 || state["playlists"].is_null() {
        "retrying"
    } else if analyzed < backed + same_version {
        "analyzing"
    } else {
        "complete"
    });
    publish(ctx, status, state);
    Ok(())
}
impl Worker {
    pub(super) fn start(&mut self, ctx: Ctx) {
        let status = self.status.clone();
        self.task.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                if cycle(&ctx, &status).await.is_err() {
                    publish(&ctx, &status, json!({"state":"waiting_for_server"}))
                }
            }
        });
    }
    pub(super) fn stop(&mut self) {
        self.task.abort_all()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn backup_resolves_song_before_calling_server() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), tmp.path().to_owned());
        let song = json!({"path":"fixture.wav","size":5});
        for (key, value) in [
            ("server.catalog_source", json!("a".repeat(64))),
            (
                "library.backup_page",
                json!({"rows":[{"id":"s","stamp":[5,17]}]}),
            ),
            ("library.backup_item", song.clone()),
        ] {
            core.replies
                .lock()
                .unwrap()
                .insert(key.into(), Outcome::Ok(value));
        }
        cycle(&ctx, &Mutex::default()).await.unwrap();
        let calls = core.calls.lock().unwrap();
        let upload = calls.iter().find(|r| r.method == "backup_audio").unwrap();
        assert_eq!(upload.params["song"], song);
        assert_eq!(upload.params["stamp"], json!([5, 17]));
    }
    #[tokio::test]
    async fn playlist_retry_clears_previous_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), tmp.path().to_owned());
        let mut state = json!({});
        let method = "server.backup_playlists";
        core.replies.lock().unwrap().insert(
            method.into(),
            Outcome::Error(ApiError::new(ErrorCode::Busy, "Storage full")),
        );
        sync_lists(&ctx, "source", &mut state).await;
        assert_eq!(state["playlist_error"], "Storage full");
        core.replies
            .lock()
            .unwrap()
            .insert(method.into(), Outcome::Ok(json!({"playlists":10})));
        sync_lists(&ctx, "source", &mut state).await;
        assert_eq!(state["playlists"], 10);
        assert!(state["playlist_error"].is_null());
    }

    #[test]
    fn only_complete_network_results_skip_local_writes() {
        let network = json!({"read_only":true});
        let deep = json!({"grid":{"source":"deep"}});
        assert!(server_only_result(&network, &deep));
        assert!(!server_only_result(
            &network,
            &json!({"bpm":{"source":"quick"}})
        ));
        assert!(!server_only_result(&json!({"read_only":false}), &deep));
    }
    #[test]
    fn selection_only_applies_to_the_requested_server_and_song() {
        let source = "a".repeat(64);
        let settings = json!({"backup_selection":{(source.clone()):{"s":true}}});
        assert!(selected(&settings, &source, "s"));
        assert!(!selected(&settings, &"b".repeat(64), "s"));
        assert!(!selected(&settings, &source, "other"));
    }
    #[test]
    fn backup_alias_requires_unique_completed_receipt_for_current_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("db");
        let db = open(&file).unwrap();
        let mut index = Index::default();
        index.locations.push(Location {
            art: None,
            folder: tmp.path().into(),
            root: tmp.path().into(),
            relative: "a.wav".into(),
            id: "new".into(),
            size: 10,
            modified: Some(std::time::UNIX_EPOCH),
        });
        index.ids.insert("new".into(), 0);
        let row = |id: &str| json!({"id":id,"stamp":stamp(&index.locations[0])});
        let r = json!({"song_id":"s"});
        let resolve = |source| aliases(&index, &file, source, json!({"old":"new"})).unwrap();
        save(&db, "peer", &row("old"), &r, false).unwrap();
        assert_eq!(resolve("peer"), json!({}));
        save(&db, "peer", &row("old"), &r, true).unwrap();
        assert_eq!(resolve("peer"), json!({"new":"old"}));
        assert_eq!(resolve("other"), json!({}));
        save(&db, "peer", &row("second"), &r, true).unwrap();
        assert!(
            aliases(&index, &file, "peer", json!({"old":"new","second":"new"})).unwrap()["new"]
                .is_null()
        );
        save(&db, "peer", &row("new"), &r, true).unwrap();
        assert_eq!(resolve("peer"), json!({}));
    }
    #[test]
    fn receipts_are_scoped_to_server_and_file_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("db");
        let row = json!({"id":"a","stamp":[5,17]});
        let r = json!({"id":"hash","song_id":"song"});
        save(&open(&file).unwrap(), "server1", &row, &r, false).unwrap();
        let db = open(&file).unwrap();
        assert_eq!(receipt(&db, "server1", &row).unwrap(), Some((r, false)));
        assert_eq!(receipt(&db, "server2", &row).unwrap(), None);
        assert_eq!(
            receipt(&db, "server1", &json!({"id":"a","stamp":[5,18]})).unwrap(),
            None
        );
    }
}
