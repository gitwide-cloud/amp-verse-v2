use amp_engine_sdk::*;
use async_trait::async_trait;
use lofty::{
    file::{AudioFile, TaggedFileExt},
    tag::Accessor,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(all(test, not(target_os = "android")))]
mod analysis_tests;
#[path = "../../chapters.rs"]
mod chapters;
mod cover;
mod detect;
#[cfg(not(target_os = "android"))]
mod episode;
mod export;
mod folders;
#[cfg(not(target_os = "android"))]
mod jobs;
#[cfg(not(target_os = "android"))]
mod made;
mod organize;
mod paired;
#[path = "../../quicktime.rs"]
mod quicktime;
mod scan;
mod search;
mod shelf;
mod storage;
#[cfg(target_os = "android")]
pub use storage::set_book_tree;
mod silence;
mod transcript;
const METHODS: &str = "repair_copy advisory_candidates organize_transfer organize_sources server_list sync_catalog invalidate_catalog download download_series share read_track set_download_on_mobile_data find_chapters export settings set_auto_transcribe add_folder folders remove_folder list issues search transcript set_transcript get play set set_finished set_position set_chapter bookmark update_bookmark remove_bookmark remove";
#[derive(Default)]
pub struct Bookshelf {
    paired: paired::Client,
    #[cfg(not(target_os = "android"))]
    worker: Option<jobs::Worker>,
    chapters: tokio::task::JoinSet<()>,
    db: Option<Connection>,
    scan: Option<tokio::task::JoinHandle<()>>,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn bad() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check the book, chapter and bookmark fields.",
    )
}
fn fail<T: std::any::Any>(error: T) -> ApiError {
    if let Some(rusqlite::Error::SqliteFailure(code, _)) =
        (&error as &dyn std::any::Any).downcast_ref::<rusqlite::Error>()
    {
        // Extended SQLite codes identify the failure without exposing paths or SQL values.
        eprintln!(
            "Bookshelf SQLite error: {:?} ({})",
            code.code, code.extended_code
        );
        if code.code == rusqlite::ErrorCode::DatabaseBusy {
            return ApiError::new(
                ErrorCode::Busy,
                "Bookshelf is busy finishing a scan. Try again in a moment.",
            );
        }
    }
    ApiError::new(ErrorCode::Failed, "Could not read or save Bookshelf data.")
}
fn missing() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "That book or bookmark was not found.")
}
fn dbpath(c: &Ctx) -> PathBuf {
    c.data_dir().join("bookshelf.db")
}
fn open(c: &Ctx) -> Result<Connection, ApiError> {
    let connect = || -> rusqlite::Result<Connection> {
        let db = Connection::open(dbpath(c))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        Ok(db)
    };
    connect().map_err(|error| {
        // The add-on host redacts arbitrary stderr. Keep one path-free diagnostic in
        // the engine profile, even if the database itself is damaged or locked.
        if let rusqlite::Error::SqliteFailure(code, _) = &error
            && let Ok(mut file) = tempfile::NamedTempFile::new_in(c.data_dir())
        {
            use std::io::Write;
            if writeln!(
                file,
                "{} SQLite open {:?} ({})",
                now(),
                code.code,
                code.extended_code
            )
            .is_ok()
            {
                let _ = file.persist(c.data_dir().join("bookshelf.log"));
            }
        }
        fail(error)
    })
}
#[async_trait]
impl Engine for Bookshelf {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "bookshelf".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: METHODS
                .split_whitespace()
                .chain(
                    "transcribe jobs job cancel made_folder add_made"
                        .split_whitespace()
                        .filter(|_| !cfg!(target_os = "android")),
                )
                .chain(
                    "cleanup_preview cleanup_status cleanup_remove"
                        .split_whitespace()
                        .filter(|_| cfg!(any(test, target_os = "android"))),
                )
                .map(|name| {
                    if made_books::method(name) {
                        return made_books::spec(name);
                    }
                    let mut spec = MethodSpec::local(name);
                    if name == "advisory_candidates" {
                        spec.allowed = vec![OriginKind::Engine];
                    }
                    if matches!(name, "list" | "issues" | "share") {
                        spec.timeout_ms = 20_000;
                    }
                    if matches!(name, "organize_transfer" | "repair_copy") {
                        spec.timeout_ms = 540000;
                    }
                    if matches!(name, "server_list" | "download" | "download_series") {
                        spec.timeout_ms = 120000;
                    }
                    if matches!(
                        name,
                        "folders"
                            | "share"
                            | "read_track"
                            | "organize_sources"
                            | "sync_catalog"
                            | "invalidate_catalog"
                    ) {
                        spec.allowed.push(OriginKind::Engine);
                    }
                    spec
                })
                .collect(),
            module: None,
            topics: [
                "bookshelf.folders",
                "bookshelf.scan",
                "bookshelf.changed",
                "bookshelf.progress",
                "bookshelf.download",
                "bookshelf.job",
            ]
            .map(String::from)
            .into(),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, c: Ctx) -> Result<(), ApiError> {
        std::fs::create_dir_all(c.data_dir()).map_err(fail)?;
        let db = open(&c)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS books(id TEXT PRIMARY KEY, data TEXT NOT NULL, tracks TEXT NOT NULL);").map_err(fail)?;
        paired::install(&db)?;
        search::install(&db)?;
        folders::install(&db, &c)?;
        organize::install(&db)?;
        db.execute_batch(include_str!("transcript.sql"))
            .map_err(fail)?;
        #[cfg(not(target_os = "android"))]
        {
            self.worker = Some(jobs::start(&db, c)?);
        }
        self.db = Some(db);
        Ok(())
    }
    async fn stop(&mut self) {
        if let Some(task) = self.scan.take() {
            task.abort();
        }
        #[cfg(not(target_os = "android"))]
        {
            self.worker = None;
        }
        self.paired = Default::default();
        self.chapters.abort_all();
        self.db = None;
    }
    async fn handle(&mut self, r: Request, c: &Ctx) -> Outcome {
        if r.method == "advisory_candidates"
            && !matches!(&r.origin,Origin::Engine {engine} if engine.as_str()=="server")
        {
            return Outcome::error(ErrorCode::Denied, "Only Server can request book ratings.");
        }
        if !r.params["as_profile"].is_null() && r.method != "share" {
            return Outcome::error(
                ErrorCode::Denied,
                "Open a shared book in your own Bookshelf.",
            );
        }
        #[cfg(not(target_os = "android"))]
        if made_books::method(&r.method) {
            if !made_books::sender(&r.origin) {
                return Outcome::error(ErrorCode::Denied, "Only Lab can register an audiobook.");
            }
            let ctx = c.clone();
            return match tokio::task::spawn_blocking(move || made::run(&ctx, &r.method, r.params))
                .await
            {
                Ok(Ok(v)) => Outcome::Ok(v),
                Ok(Err(e)) => Outcome::Error(e),
                Err(_) => Outcome::Error(fail(())),
            };
        }
        #[cfg(any(test, target_os = "android"))]
        if matches!(
            r.method.as_str(),
            "cleanup_preview" | "cleanup_status" | "cleanup_remove"
        ) {
            if !matches!(r.origin, Origin::LocalUi) {
                return Outcome::error(
                    ErrorCode::Denied,
                    "Only this device can remove its own offline copies.",
                );
            }
            return match self.paired.cleanup(c, &r.method, &r.params) {
                Ok(v) => Outcome::Ok(v),
                Err(e) => Outcome::Error(e),
            };
        }
        if matches!(
            r.method.as_str(),
            "server_list" | "sync_catalog" | "invalidate_catalog" | "download" | "download_series"
        ) {
            let Some(db) = self.db.as_ref() else {
                return Outcome::Error(bad());
            };
            let out = match r.method.as_str() {
                "server_list" => self.paired.cached(db, c, &r.params),
                "sync_catalog" => self.paired.sync(db, c, &r.params),
                "invalidate_catalog" => self.paired.invalidate(db),
                _ => {
                    self.paired
                        .enqueue(c, &r.params, r.method == "download_series")
                        .await
                }
            };
            return match out {
                Ok(v) => Outcome::Ok(v),
                Err(e) => Outcome::Error(e),
            };
        }
        if r.method == "play" && r.params["from_server"] == true {
            return match self.paired.play(c, &r.params).await {
                Ok(p) => c.ask("player", "play", p).await,
                Err(e) => Outcome::Error(e),
            };
        }
        if r.method == "play" {
            let params = match self.play_params(r.params, c, now()) {
                Ok(p) => p,
                Err(e) => return Outcome::Error(e),
            };
            #[cfg(target_os = "android")]
            {
                let mut params = params;
                let id = params["book"]["source"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches("book:")
                    .to_owned();
                if let Some(tracks) = params["book"]["tracks"].as_array_mut() {
                    for (i, t) in tracks.iter_mut().enumerate() {
                        t["path"] = json!(format!("bookstream:local:{id}:{i}"));
                    }
                }
                let c = c.clone();
                tokio::spawn(async move {
                    c.ask("player", "play", params).await;
                });
                return Outcome::Ok(V::Null);
            }
            #[cfg(not(target_os = "android"))]
            return c.ask("player", "play", params).await;
        }
        let mut params = r.params;
        if r.method == "set_position" && params.is_object() {
            params["_device_name"] = match r.origin {
                Origin::LocalUi => json!(
                    c.settings().get()["name"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| std::env::var("COMPUTERNAME")
                            .or_else(|_| std::env::var("HOSTNAME"))
                            .ok())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "AMP Verse".into())
                ),
                Origin::PairedDevice { device } => match c
                    .ask(
                        "server",
                        "bookshelf",
                        json!({"op":"device_name","device":device}),
                    )
                    .await
                {
                    Outcome::Ok(v) => v["name"].clone(),
                    _ => V::Null,
                },
                _ => V::Null,
            };
        }
        match self.call(&r.method, params, c) {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
}
impl Bookshelf {
    fn resume_seconds(book: &V, p: &V, clock: u64) -> Result<f64, ApiError> {
        let duration = book["duration"].as_f64().ok_or_else(bad)?;
        let position = book["position"].as_f64().ok_or_else(bad)?;
        let seconds = if let Some(from) = p.get("from") {
            from.as_f64().ok_or_else(bad)?
        } else if position >= duration {
            0.
        } else if book["last_played"]
            .as_u64()
            .is_some_and(|last| clock.saturating_sub(last) > 600)
        {
            (position - 5.).max(0.)
        } else {
            position
        };
        if !(0.0..duration).contains(&seconds) {
            return Err(bad());
        }

        Ok(seconds)
    }
    fn play_params(&mut self, p: V, c: &Ctx, clock: u64) -> Result<V, ApiError> {
        let data = self.call("get", p.clone(), c)?;
        let book = &data["book"];
        if book["locked"] == true {
            return Err(ApiError::new(ErrorCode::Denied, "Locked by Audible."));
        }
        let id = book["id"].as_str().ok_or_else(bad)?;
        let tracks: String = self
            .db
            .as_ref()
            .ok_or_else(bad)?
            .query_row("SELECT tracks FROM books WHERE id=?", [id], |row| {
                row.get(0)
            })
            .map_err(fail)?;
        let tracks: V = serde_json::from_str(&tracks).map_err(fail)?;
        let seconds = Self::resume_seconds(book, &p, clock)?;
        Ok(
            json!({"book":{"source":format!("book:{id}"),"title":book["title"],"speed":book["speed"].as_f64().unwrap_or(1.),"duration":book["duration"],"tracks":tracks,"chapters":data["chapters"],"seconds":seconds}}),
        )
    }
    fn call(&mut self, m: &str, p: V, c: &Ctx) -> Result<V, ApiError> {
        let db = self.db.as_ref().ok_or_else(|| fail(()))?;
        if let Some(id) = p["id"].as_str()
            && paired::mirror::revoked(db, id)
        {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "This book is not available to this profile.",
            ));
        }
        if m == "repair_copy" {
            if cfg!(target_os = "android") || self.scan.as_ref().is_some_and(|t| !t.is_finished()) {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Use Bookshelf on the host after scanning finishes.",
                ));
            }
            let result = organize::repair(db, &p)?;
            if p["action"] != "preview" {
                c.announce("bookshelf.changed", json!({"id":p["id"]}));
            }
            return Ok(result);
        }
        if m == "organize_transfer" {
            if self.scan.as_ref().is_some_and(|t| !t.is_finished()) {
                return Ok(json!({"skipped":true}));
            }
            let result = organize::transfer(db, &p)?;
            c.announce("bookshelf.changed", json!({"id":p["entry"]["id"]}));
            return Ok(result);
        }
        if m == "advisory_candidates" {
            return paired::advisory_candidates(db, &p);
        }
        if m == "organize_sources" {
            return organize::page(db, &p);
        }
        if m == "share" {
            return paired::share(db, &p);
        }
        if m == "read_track" {
            return paired::read_track(db, &p);
        }
        if m == "set_download_on_mobile_data" {
            let mut settings = c.settings().get();
            settings["download_on_mobile_data"] = json!(p["on"].as_bool().ok_or_else(bad)?);
            c.settings().set(settings)?;
            return Ok(V::Null);
        }
        #[cfg(not(target_os = "android"))]
        if matches!(m, "transcribe" | "jobs" | "job" | "cancel") {
            return jobs::call(db, m, &p, c);
        }
        if matches!(m, "settings" | "set_auto_transcribe") {
            let mut settings = c.settings().get();
            if m == "set_auto_transcribe" {
                let on = p["on"].as_bool().ok_or_else(bad)?;
                if on && cfg!(target_os = "android") {
                    return Err(ApiError::new(
                        ErrorCode::NotInstalled,
                        "Transcribe books on a server or desktop.",
                    ));
                }
                settings["auto_transcribe"] = json!(on);
                c.settings().set(settings.clone())?;
            }
            return Ok(
                json!({"auto_transcribe":settings["auto_transcribe"]==true,"download_on_mobile_data":settings["download_on_mobile_data"]==true}),
            );
        }
        if m == "folders" {
            return Ok(json!(folders::list(db)?));
        }
        if matches!(m, "add_folder" | "remove_folder") {
            if self.scan.as_ref().is_some_and(|t| !t.is_finished()) {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "A shelf scan is already running.",
                ));
            }
            let path = PathBuf::from(p["path"].as_str().ok_or_else(bad)?);
            if !path.is_absolute() {
                return Err(bad());
            }
            if m == "remove_folder" {
                return folders::remove(db, c, &path);
            }
            let path = storage::root(&path).map_err(|_| {
                #[cfg(target_os = "android")]
                return ApiError::new(
                    ErrorCode::Denied,
                    "Choose the books folder again with Browse to allow access.",
                );
                #[cfg(not(target_os = "android"))]
                bad()
            })?;
            folders::add(db, c, &path)?;
            let ctx = c.clone();
            let job = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_string();
            let result = json!({"job":job});
            self.scan = Some(tokio::spawn(scan::run(path, ctx, job)));
            return Ok(result);
        }
        if m == "search" {
            let mut result = search::search(db, &p)?;
            if let Some(rows) = result.as_array_mut() {
                rows.retain(|row| {
                    row["book"]
                        .as_str()
                        .is_some_and(|id| !paired::mirror::revoked(db, id))
                });
            }
            return Ok(result);
        }
        if matches!(m, "list" | "issues") {
            return shelf::read(db, c, &p, m == "issues");
        }
        let id = p["id"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(bad)?;
        if matches!(m, "set_position" | "set_finished")
            && paired::mirror::contains(db, id)
            && !db
                .query_row("SELECT EXISTS(SELECT 1 FROM books WHERE id=?)", [id], |r| {
                    r.get::<_, bool>(0)
                })
                .map_err(fail)?
        {
            if m == "set_finished" {
                let finished = p["finished"].as_bool().ok_or_else(bad)?;
                self.paired
                    .progress(db, c, &json!({"id":id,"finished":finished}))?;
                return Ok(V::Null);
            }
            self.paired.progress(db, c, &p)?;
            c.announce(
                "bookshelf.progress",
                json!({"id": id,"position": p["position"]}),
            );
            return Ok(V::Null);
        }
        let raw: String = db
            .query_row("SELECT data FROM books WHERE id=?", [id], |r| r.get(0))
            .optional()
            .map_err(fail)?
            .ok_or_else(missing)?;
        let mut data: V = serde_json::from_str(&raw).map_err(fail)?;
        if m == "find_chapters" {
            return silence::start(&mut self.chapters, db, c, id, &data);
        }
        if m == "export" {
            return export::save(db, id, &data, &p, c);
        }
        let mut result = V::Null;
        let book = &mut data["book"];
        let duration = book["duration"].as_f64().ok_or_else(bad)?;
        let time = |v: &V| {
            v.as_f64()
                .filter(|n| (0.0..=duration).contains(n))
                .ok_or_else(bad)
        };
        match m {
            "get" => {
                let bytes = db
                    .query_row(
                        "SELECT bytes FROM shelf_completed WHERE id=?",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(fail)?;
                paired::local_status(book, bytes);
                cover::ensure(book);
                return Ok(data);
            }
            "transcript" => {
                return transcript::page(
                    db,
                    id,
                    p["from"].as_f64().unwrap_or_default(),
                    p["to"].as_f64().unwrap_or(duration),
                );
            }
            "set_transcript" => {
                transcript::save(db, id, &p, c)?;
                c.announce("bookshelf.changed", json!({"id":id}));
                return Ok(V::Null);
            }
            "remove" => {
                transcript::forget(c, id)?;
                db.execute("DELETE FROM books WHERE id=?", [id])
                    .map_err(fail)?;
            }
            "set" => {
                for k in [
                    "title",
                    "author",
                    "series",
                    "narrator",
                    "kind",
                    "visibility",
                    "series_index",
                    "speed",
                ] {
                    if let Some(v) = p.get(k) {
                        let ok = match k {
                            "title" => v.as_str().is_some_and(|s| !s.trim().is_empty()),
                            "kind" => matches!(
                                v.as_str(),
                                Some("audiobook" | "training" | "speech" | "tts")
                            ),
                            "visibility" => {
                                matches!(v.as_str(), Some("public" | "private" | "unlisted"))
                            }
                            "speed" => v.as_f64().is_some_and(|x| (0.5..=3.).contains(&x)),
                            "series_index" => v.is_null() || v.is_number(),
                            _ => v.is_null() || v.is_string(),
                        };
                        if !ok {
                            return Err(bad());
                        }
                        book[k] = v.clone();
                    }
                }
            }
            "set_finished" => book["finished"] = json!(p["finished"].as_bool().ok_or_else(bad)?),
            "set_position" => {
                let t = time(&p["position"])?;
                book["position"] = json!(t);
                book["last_played"] = json!(now());
                book["last_device"] = p["_device_name"].clone();
                book["finished"] = json!(t >= duration * 0.98 || (t > 0. && duration - t <= 60.));
            }
            "bookmark" => {
                let at = time(p.get("at").unwrap_or(&book["position"]))?;
                let key: i64 = db
                    .query_row("SELECT random()", [], |r| r.get(0))
                    .map_err(fail)?;
                result = json!({"at":at,"id":key.to_string(),"note":p["note"].as_str().unwrap_or(""),"quote":transcript::quote(db,id,at)?,"created":now()});
                let marks = data["bookmarks"].as_array_mut().ok_or_else(bad)?;
                marks.push(result.clone());
                marks.sort_by(|a, b| {
                    a["at"]
                        .as_f64()
                        .partial_cmp(&b["at"].as_f64())
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            "update_bookmark" | "remove_bookmark" => {
                let marks = data["bookmarks"].as_array_mut().ok_or_else(bad)?;
                let i = marks
                    .iter()
                    .position(|b| b["id"] == p["bookmark"])
                    .ok_or_else(missing)?;
                if m == "remove_bookmark" {
                    marks.remove(i);
                } else {
                    marks[i]["note"] = json!(p["note"].as_str().ok_or_else(bad)?);
                }
            }
            "set_chapter" => {
                let chapters = data["chapters"].as_array_mut().ok_or_else(bad)?;
                let i = p["index"]
                    .as_u64()
                    .and_then(|x| usize::try_from(x).ok())
                    .filter(|i| *i < chapters.len())
                    .ok_or_else(bad)?;
                if let Some(v) = p.get("start") {
                    let t = time(v)?;
                    if i == 0
                        || t <= time(&chapters[i - 1]["start"])?
                        || t >= time(&chapters[i]["end"])?
                    {
                        return Err(bad());
                    }
                    chapters[i - 1]["end"] = v.clone();
                    chapters[i]["start"] = v.clone();
                }
                if let Some(v) = p.get("title") {
                    chapters[i]["title"] = json!(v.as_str().ok_or_else(bad)?);
                }
                chapters[i]["source"] = json!("edited");
            }
            _ => {
                return Err(ApiError::new(
                    ErrorCode::NotImplemented,
                    "Unknown Bookshelf method.",
                ));
            }
        }
        if m != "remove" {
            db.execute(
                "UPDATE books SET data=? WHERE id=?",
                rusqlite::params![data.to_string(), id],
            )
            .map_err(fail)?;
        }
        if matches!(
            m,
            "set_position" | "bookmark" | "remove_bookmark" | "update_bookmark" | "set_finished"
        ) {
            self.paired.progress(db, c, &p)?;
        }
        if m == "set_position" {
            let chapter = data["chapters"]
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .rposition(|ch| ch["start"].as_f64() <= p["position"].as_f64())
                })
                .unwrap_or(0);
            c.announce(
                "bookshelf.progress",
                json!({"id":id,"position":p["position"],"chapter":chapter}),
            );
        }
        c.announce("bookshelf.changed", json!({"id":id}));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[tokio::test]
    async fn failed_scan_open_keeps_only_a_path_free_code() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx(
            "bookshelf".parse().unwrap(),
            tmp.path().join("private-shelf-name"),
        );
        std::fs::create_dir_all(dbpath(&ctx)).unwrap();
        scan::run(tmp.path().into(), ctx.clone(), "test".into()).await;
        let log = std::fs::read_to_string(ctx.data_dir().join("bookshelf.log")).unwrap();
        assert!(log.contains("SQLite open"));
        assert!(!log.contains("private-shelf-name"));
        assert_eq!(
            fake.events.lock().unwrap().last().unwrap().data["state"],
            "failed"
        );
    }
    #[tokio::test]
    async fn large_scan_allows_parallel_list_and_search() {
        let tmp = tempfile::tempdir().unwrap();
        let books = tmp.path().join("Books");
        // Empty AAX placeholders take the locked-book path, one record per file.
        for folder in 0..20 {
            let dir = books.join(folder.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            for n in 0..100 {
                std::fs::write(dir.join(format!("Training {n}.aax")), []).unwrap();
            }
        }
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
        let mut shelf = Bookshelf::default();
        shelf.start(ctx.clone()).await.unwrap();
        let db = shelf.db.as_ref().unwrap();
        assert_eq!(
            db.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        for (sql, n) in [("PRAGMA synchronous", 1), ("PRAGMA busy_timeout", 5000)] {
            assert_eq!(
                db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap(),
                n
            );
        }
        shelf
            .call("add_folder", json!({"path":books}), &ctx)
            .unwrap();
        let scan = shelf.scan.take().unwrap();
        let mut partial = false;
        while !scan.is_finished() {
            let rows = shelf.call("list", json!({}), &ctx).unwrap();
            let count = rows.as_array().unwrap().len();
            partial |= count > 0 && count < 2000;
            assert_eq!(count % 100, 0, "folder only partly committed");
            shelf
                .call("search", json!({"query":"training"}), &ctx)
                .unwrap();
            tokio::task::yield_now().await;
        }
        scan.await.unwrap();
        assert!(partial);
        assert_eq!(
            shelf
                .call("list", json!({}), &ctx)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            2000
        );
        shelf.stop().await;
    }
    #[tokio::test]
    async fn busy_is_retryable_and_readers_keep_the_last_committed_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
        let mut shelf = Bookshelf::default();
        shelf.start(ctx.clone()).await.unwrap();
        let writer = open(&ctx).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE; INSERT INTO books VALUES('one','{\"book\":{\"title\":\"One\"}}','[]');").unwrap();
        assert_eq!(shelf.call("list", json!({}), &ctx).unwrap(), json!([]));
        let db = shelf.db.as_ref().unwrap();
        db.busy_timeout(std::time::Duration::ZERO).unwrap();
        let error = db
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(fail)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Busy);
        assert_eq!(
            error.message,
            "Bookshelf is busy finishing a scan. Try again in a moment."
        );
        writer.execute_batch("COMMIT").unwrap();
        assert_eq!(
            shelf
                .call("list", json!({}), &ctx)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        shelf.stop().await;
    }
    #[tokio::test]
    async fn damaged_records_do_not_hide_the_shelf() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Arc::new(FakeCore::default())
            .ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
        let mut shelf = Bookshelf::default();
        shelf.start(ctx.clone()).await.unwrap();
        shelf
            .db
            .as_ref()
            .unwrap()
            .execute_batch(
                r#"
            DROP TRIGGER shelf_add;
            DROP TRIGGER shelf_edit;
            INSERT INTO books VALUES ('a','{}','[{"path":"/private/first.mp3"}]'),
                ('b','{','[]'), ('c','{"book":{"title":"Third","id":33}}','[]'),
                ('d','{"book":{"title":"Fourth","added":20}}','[]'),
                ('e','{"book":{"title":"Fifth","position":1}}','[]');
        "#,
            )
            .unwrap();
        let list = shelf.call("list", json!({}), &ctx).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 2);
        assert_eq!(list[0]["title"], "Fifth");
        let issues = shelf
            .call("issues", json!({"offset":1,"limit":1}), &ctx)
            .unwrap();
        assert_eq!(issues["total"], 3);
        assert_eq!(issues["items"][0]["id"], "b");
        let report = ctx.data_dir().join("Bookshelf-skipped.txt");
        let text = std::fs::read_to_string(&report).unwrap();
        assert!(text.contains("first.mp3") && text.contains("Third") && !text.contains("/private"));
        assert_eq!(shelf.db.as_ref().unwrap().execute("UPDATE books SET data='{\"book\":{\"title\":\"Restored\"}}' WHERE id IN ('a','b','c')",[]).unwrap(),3);
        assert_eq!(
            shelf
                .call("list", json!({"query":"restored"}), &ctx)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(!report.exists());
        shelf.stop().await;
    }
    #[tokio::test]
    async fn shelf_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Training");
        std::fs::create_dir(&dir).unwrap();
        let mut wav=b"RIFF\xa4\x3e\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x80\x3e\0\0".to_vec();
        wav.resize(16044, 0);
        for i in 1..=12 {
            let suffix = if i == 2 { ".DOWNLOAD" } else { "" };
            std::fs::write(dir.join(format!("Part {i}.wav{suffix}")), &wav).unwrap();
        }
        std::fs::write(dir.join("Bad.mp3.download"), b"partial").unwrap();
        std::fs::write(dir.join("Part 1.wav.download"), &wav).unwrap();
        std::fs::write(dir.join("Locked.aax"), []).unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
        let mut shelf = Bookshelf::default();
        shelf.start(ctx.clone()).await.unwrap();
        shelf.call("add_folder", json!({"path":dir}), &ctx).unwrap();
        shelf.scan.take().unwrap().await.unwrap();
        let books = shelf.call("list", json!({}), &ctx).unwrap();
        let rows = books.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r["locked"] == true));
        let b = rows.iter().find(|r| r["locked"] == false).unwrap();
        assert_eq!(b["visibility"], "private");
        assert_eq!(b["files"], 12);
        assert!(
            fake.events
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.data["skipped"] == "Bad.mp3.download")
        );
        let wrapped = dir.join("Part 2.wav.DOWNLOAD");
        assert!(amp_pcm::decode(&wrapped).is_ok());
        assert_eq!(std::fs::read(wrapped).unwrap(), wav);
        let id = &b["id"];
        shelf
            .call("set_position", json!({"id":id,"position":4}), &ctx)
            .unwrap();
        let mark = shelf
            .call("bookmark", json!({"id":id,"note":"first"}), &ctx)
            .unwrap();
        let db = shelf.db.as_ref().unwrap();
        let page = paired::share(db, &json!({"op":"list","device":"one"})).unwrap();
        assert_eq!(page["books"].as_array().unwrap().len(), 1);
        assert_eq!(page["books"][0]["size"], 12 * 16044);
        let mut child = json!({"op":"rated_list","device":"two","profile":"kid","view_profile":"parent","id":id,"track":0,"offset":0,"_limits":{"max_rating":"all","allow_unrated":false,"unrated_as":"teen","admin":false}});
        assert_eq!(paired::share(db, &child).unwrap()["books"], json!([]));
        for rating in ["explicit", "adult", "unlisted"] {
            child["_ratings"][format!("book:{}", id.as_str().unwrap())] = json!(rating);
            child["op"] = json!("rated_list");
            assert_eq!(paired::share(db, &child).unwrap()["books"], json!([]));
            for op in ["rated_read", "rated_detail"] {
                child["op"] = json!(op);
                assert_eq!(
                    paired::share(db, &child).unwrap_err().code,
                    ErrorCode::Denied
                );
            }
        }
        child["_ratings"][format!("book:{}", id.as_str().unwrap())] = json!("all");
        let approved = paired::share(db, &child).unwrap();
        assert_eq!(approved["book"]["rating_source"], "admin");
        child["op"] = json!("rated_read");
        child["offset"] = json!(16040);
        assert_eq!(paired::share(db, &child).unwrap()["data"], "AAAAAA==");
        let detail = paired::share(db, &json!({"op":"detail","id":id,"device":"one"})).unwrap();
        assert!(detail["tracks"][0].get("path").is_none());
        assert_eq!(detail["bookmarks"], json!([]));
        let read = paired::share(
            db,
            &json!({"op":"read","id":id,"device":"one","track":0,"offset":16040}),
        )
        .unwrap();
        assert_eq!(read["data"], "AAAAAA==");
        assert!(
            paired::share(
                db,
                &json!({"op":"read","id":id,"device":"one","track":12,"offset":0})
            )
            .is_err()
        );
        let change = json!({"op":"progress","id":id,"device":"one","position":3.0,"updated":5,"marks":[{"id":"a","at":1.0,"note":"private"}]});
        let state = paired::share(db, &change).unwrap();
        assert!(state["marks"][0].get("note").is_none());
        let mut owned = change.clone();
        owned["profile"] = json!("kenny");
        let state = paired::share(db, &owned).unwrap();
        assert_eq!(state["marks"][0]["note"], "private");
        let mut reassigned = owned.clone();
        reassigned["expected_owner"] = json!("previous");
        assert_eq!(
            paired::share(db, &reassigned).unwrap_err().code,
            ErrorCode::Denied
        );
        let second = json!({"op":"detail","device":"two","profile":"kenny","id":id});
        assert_eq!(paired::share(db, &second).unwrap()["book"]["position"], 3.0);
        let mut viewer = owned.clone();
        viewer["profile"] = json!("parent");
        viewer["view_profile"] = json!("kenny");
        viewer["position"] = json!(4.0);
        assert_eq!(
            paired::share(db, &viewer).unwrap_err().code,
            ErrorCode::Denied
        );
        viewer["op"] = json!("list");
        let listing = paired::share(db, &viewer).unwrap();
        assert_eq!(listing["books"][0]["position"], 3.0);
        assert!(listing["books"][0].get("marks").is_none());
        viewer["op"] = json!("progress");
        viewer["view_profile"] = json!("parent");
        assert_eq!(paired::share(db, &viewer).unwrap()["position"], 4.0);
        assert_eq!(paired::share(db, &second).unwrap()["book"]["position"], 3.0);
        let mut old = change;
        old["updated"] = json!(4);
        old["position"] = json!(1);
        assert_eq!(paired::share(db, &old).unwrap()["position"], 3.0);
        assert_eq!(
            paired::share(db, &json!({"op":"detail","id":id,"device":"two"})).unwrap()["book"]["position"],
            0.0
        );
        shelf.stop().await;
        shelf.start(ctx.clone()).await.unwrap();
        let data = shelf.call("get", json!({"id":id}), &ctx).unwrap();
        assert_eq!(data["chapters"][1]["title"], "Part 2");
        assert_eq!(data["bookmarks"][0], mark);
        assert_eq!(data["book"]["position"], 4.0);
        let last = data["book"]["last_played"].as_u64().unwrap();
        let resume = |t| json!({"id":id,"from":t});
        assert_eq!(
            shelf
                .play_params(json!({"id":id}), &ctx, last + 600)
                .unwrap()["book"]["seconds"],
            4.
        );
        assert_eq!(
            shelf
                .play_params(json!({"id":id}), &ctx, last + 601)
                .unwrap()["book"]["seconds"],
            0.
        );
        assert_eq!(
            shelf.play_params(resume(7.), &ctx, last + 601).unwrap()["book"]["seconds"],
            7.
        );
        let locked = rows.iter().find(|r| r["locked"] == true).unwrap();
        assert_eq!(
            shelf
                .play_params(json!({"id":locked["id"]}), &ctx, last)
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        assert!(
            shelf
                .call("set_chapter", json!({"id":id,"index":2,"start":10}), &ctx)
                .is_err()
        );
        let segments = json!([{"start":0.,"end":3.,"text":"First"},{"start":3.,"end":6.,"text":"Hello there","words":[{"w":"Hello","t":3.2},{"w":"there","t":5.}]},{"start":6.,"end":10.,"text":"Last"}]);
        shelf
            .call("set_transcript", json!({"id":id,"segments":segments}), &ctx)
            .unwrap();
        let book = shelf.call("get", json!({"id":id}), &ctx).unwrap();
        assert_eq!(book["bookmarks"][0]["quote"], "First Hello");
        assert_eq!(
            shelf
                .call("search", json!({"query":"hello"}), &ctx)
                .unwrap()[0]["text"],
            "First Hello there Last"
        );
        assert!(
            shelf
                .call(
                    "set_transcript",
                    json!({"id":id,"segments":[{"start":2,"end":19,"text":"invalid"}]}),
                    &ctx
                )
                .is_err()
        );
        assert_eq!(
            shelf
                .call("transcript", json!({"id":id,"from":3,"to":5}), &ctx)
                .unwrap()["segments"],
            json!([segments[1]])
        );
        let path = ctx
            .data_dir()
            .join("transcripts")
            .join(format!("{}.txt", id.as_str().unwrap()));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("[00:00:03] Hello there")
        );
        shelf.call("remove", json!({"id":id}), &ctx).unwrap();
        assert!(!path.exists());
        assert!(dir.join("Part 1.wav").exists());
    }
}

#[cfg(test)]
mod mirror_tests {
    use super::*;
    #[tokio::test]
    async fn device_names_locality_and_safe_generated_cover() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("test"));
        let mut shelf = Bookshelf::default();
        shelf.start(ctx.clone()).await.unwrap();
        let id = "c".repeat(64);
        let data = json!({"book":{"id":id,"title":"Focus Hours","duration":500,"position":0,"rating":"all","locked":false,"author":"A & B <bad>"},"chapters":[]});
        shelf
            .db
            .as_ref()
            .unwrap()
            .execute(
                "INSERT INTO books VALUES(?,?,'[]')",
                (&id, data.to_string()),
            )
            .unwrap();
        fake.replies.lock().unwrap().insert(
            "server.bookshelf".into(),
            Outcome::Ok(json!({"name":"Pixel"})),
        );
        let result = shelf
            .handle(
                Request {
                    id: 1,
                    engine: "bookshelf".parse().unwrap(),
                    method: "set_position".into(),
                    params: json!({"id":id,"position":30}),
                    origin: Origin::PairedDevice {
                        device: "phone".into(),
                    },
                },
                &ctx,
            )
            .await;
        assert!(matches!(result, Outcome::Ok(_)));
        let books = shelf.call("list", json!({}), &ctx).unwrap();
        assert_eq!(books[0]["here"], !cfg!(target_os = "android"));
        assert_eq!(books[0]["last_device"], "Pixel");
        let cover = books[0]["cover"].as_str().unwrap();
        assert!(
            cover.starts_with("data:image/")
                && cover.contains("Focus Hours")
                && !cover.contains("<BAD>")
        );
        let get = shelf.call("get", json!({"id":id}), &ctx).unwrap();
        assert_eq!(get["book"]["cover"], cover);
        assert_eq!(get["book"]["last_device"], "Pixel");
        shelf.call("share",json!({"op":"progress","id":id,"device":"tester","_device_name":"Laptop","position":55,"updated":now()}),&ctx).unwrap();
        let res = shelf
            .call("share", json!({"op":"list","device":"tester"}), &ctx)
            .unwrap();
        assert_eq!(res["books"][0]["last_device"], "Laptop");
        shelf.stop().await;
    }
}
