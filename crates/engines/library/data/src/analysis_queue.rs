//! Durable shared FIFO in the small catalog index. Shared analysis leases still fence publication.
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
#[derive(Clone)]
pub struct Queue {
    file: PathBuf,
    root: PathBuf,
    shared: bool,
    _owner: Arc<crate::coordination::Lock>,
}
pub struct Job {
    pub path: PathBuf,
    pub force: bool,
    token: String,
}
#[derive(Default, Debug, Clone, Copy)]
pub struct Stats {
    pub total: usize,
    pub pending: usize,
    pub done: usize,
    pub failed: usize,
}
const RECOVERED_STATE: &str = "CASE WHEN EXISTS(SELECT 1 FROM analysis_refresh_scope) AND NOT EXISTS(SELECT 1 FROM analysis_refresh_selection WHERE analysis_refresh_selection.path=analysis_jobs.path) THEN 'held' ELSE 'pending' END";
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS analysis_jobs(seq INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT NOT NULL UNIQUE,stamp TEXT NOT NULL,state TEXT NOT NULL,token TEXT,error TEXT,attempts INTEGER NOT NULL DEFAULT 0,expires INTEGER NOT NULL DEFAULT 0,device TEXT NOT NULL DEFAULT ''); CREATE INDEX IF NOT EXISTS analysis_fifo ON analysis_jobs(state,seq); CREATE TABLE IF NOT EXISTS analysis_refresh_requests(path TEXT PRIMARY KEY NOT NULL); CREATE TABLE IF NOT EXISTS analysis_refresh_scope(id INTEGER PRIMARY KEY CHECK(id=1)); CREATE TABLE IF NOT EXISTS analysis_refresh_selection(path TEXT PRIMARY KEY NOT NULL);";
impl Queue {
    /// Remove only queue entries classified as spoken audio. Audio and preparation are untouched.
    /// Saved explicit Music overrides win over folder hints; unavailable metadata is retained.
    pub fn reconcile_non_music(&self, tracks: &[crate::Track]) -> Result<usize, String> {
        let known: std::collections::HashMap<_, _> = tracks
            .iter()
            .map(|t| {
                (
                    t.path.to_string_lossy().replace('\\', "/"),
                    crate::media_kind::is_music(&t.path, &t.preparation),
                )
            })
            .collect();
        let paths = self.access(false, |db| {
            let mut query = db.prepare("SELECT path FROM analysis_jobs").map_err(err)?;
            query
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)
        })?;
        let mut excluded = Vec::new();
        for key in paths {
            let path = Path::new(&key);
            if path.is_absolute()
                || key.contains(':')
                || path
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            let hinted = !crate::media_kind::is_music(path, &crate::Preparation::default());
            if known.get(&key) == Some(&true) || (!hinted && known.get(&key) != Some(&false)) {
                continue;
            }
            let Ok((owner, relative)) = crate::music_sources::owner(&self.root, path) else {
                continue;
            };
            let Ok(preparation) = crate::preparation::load(&owner.join(&relative)) else {
                continue;
            };
            if preparation
                .extensions
                .get("media_kind")
                .and_then(|v| v.as_str())
                .is_some_and(|v| v.eq_ignore_ascii_case("music"))
            {
                continue;
            }
            if known.get(&key) == Some(&false)
                || !crate::media_kind::is_music(&relative, &preparation)
            {
                excluded.push(key);
            }
        }
        if excluded.is_empty() {
            return Ok(0);
        }
        self.access(true, |db| {
            let tx = db.transaction().map_err(err)?;
            let mut count = 0;
            for key in &excluded {
                count += tx
                    .execute("DELETE FROM analysis_jobs WHERE path=?1", [key])
                    .map_err(err)?;
            }
            tx.commit().map_err(err)?;
            Ok(count)
        })
    }
    /// Seed trusted catalog/cache entries without stat-ing every file first.
    /// Discovery verifies changes independently; existing shared work is authoritative.
    pub fn seed_known(&self, tracks: &[crate::Track]) -> Result<usize, String> {
        self.reconcile_non_music(tracks)?;
        let mut rows = Vec::new();
        for track in tracks {
            if !crate::media_kind::is_music(&track.path, &track.preparation) {
                continue;
            }
            let path = track
                .path
                .to_str()
                .ok_or("Song path is not UTF-8")?
                .replace('\\', "/");
            if Path::new(&path).is_absolute()
                || path.contains(':')
                || Path::new(&path)
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Queue song references must be relative".into());
            }
            let stamp = track
                .preparation
                .extensions
                .get("analysis_source_stat")
                .and_then(|s| {
                    Some(format!(
                        "{}:{}",
                        s["size"].as_u64()?,
                        s["modified_ns"].as_str()?
                    ))
                })
                .unwrap_or_default();
            let complete = track.preparation.analysis.is_some()
                && track.preparation.source_sha256.is_some()
                && !stamp.is_empty();
            rows.push((path, stamp, complete));
        }
        let mut added = 0;
        for chunk in rows.chunks(500) {
            let missing = self.access(false, |db| {
                for (path, _, _) in chunk {
                    let found: bool = db
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM analysis_jobs WHERE path=?1)",
                            [path],
                            |r| r.get(0),
                        )
                        .map_err(err)?;
                    if !found {
                        return Ok(true);
                    }
                }
                Ok(false)
            })?;
            if !missing {
                continue;
            }
            let committed=self.access(true,|db|{let tx=db.transaction().map_err(err)?;let mut n=0;for(path,stamp,complete)in chunk{n+=tx.execute("INSERT OR IGNORE INTO analysis_jobs(path,stamp,state) VALUES(?1,?2,?3)",params![path,stamp,if *complete{"done"}else{"pending"}]).map_err(err)?;}tx.commit().map_err(err)?;Ok(n)})?;
            added += committed;
            if committed > 0 && self.shared {
                crate::library_commits::tasks_committed(&self.root);
            }
        }
        Ok(added)
    }
    /// A persistent local queue that never upgrades into the global shared scanner.
    /// The namespace and canonical library identity fence independent server roots.
    pub fn isolated_for_library(
        root: &Path,
        namespace: &str,
        library_id: &str,
    ) -> Result<Self, String> {
        use sha2::Digest;
        if library_id.is_empty() || namespace.is_empty() {
            return Err("Scoped queue identity missing".into());
        }
        let base = crate::coordination::device_config_dir()?;
        let id =
            sha2::Sha256::digest(format!("{namespace}:{library_id}:{}", root.display()).as_bytes());
        Self::open(
            &base
                .join("AMPVerse/work")
                .join(format!("scoped-analysis-{id:x}.ampdb")),
            root,
        )
    }
    /// Yield a scoped job until a real dependency/peer/unpause event wakes its owner.
    /// Unlike a timed lease defer this requires no periodic queue probing.
    pub fn release_pending(&self, job: &Job) -> Result<(), String> {
        self.access(true, |db| {
            let n = db.execute(&format!("UPDATE analysis_jobs SET state={RECOVERED_STATE},token=NULL,expires=0 WHERE path=?1 AND token=?2 AND state='running'"),
                params![job.path.to_str(), job.token]).map_err(err)?;
            if n != 1 { return Err("Queue claim no longer owned".into()); }
            Ok(())
        })
    }
    pub fn for_library(root: &Path, role: &str) -> Result<Self, String> {
        use sha2::Digest;
        let base = crate::coordination::device_config_dir()?;
        let id = sha2::Sha256::digest(format!("{role}:{}", root.display()).as_bytes());
        let mut q = Self::open(
            &base
                .join("AMPVerse/work")
                .join(format!("analysis-{id:x}.ampdb")),
            root,
        )?;
        // Another computer may be creating the same library's catalog right now.
        crate::catalog_db::ensure(root)?;
        if crate::catalog_db::path(root).is_file() {
            q.shared = true;
            let initialized = q.access(false, |db| {
                db.query_row(
                    "SELECT COUNT(*)=4 FROM sqlite_master WHERE type='table' AND name IN ('analysis_jobs','analysis_refresh_requests','analysis_refresh_scope','analysis_refresh_selection')",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(err)
            })?;
            if !initialized {
                q.access(true, |db| {
                    db.execute_batch(SCHEMA).map_err(err)?;
                    Ok(())
                })?;
            }
        }
        q.recover_contention()?;
        q.reconcile_non_music(&[])?;
        Ok(q)
    }
    pub fn open(file: &Path, root: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(file.parent().ok_or("Queue folder missing")?).map_err(err)?;
        let owner = Arc::new(crate::coordination::Lock::acquire(
            &file.with_extension("owner"),
        )?);
        let q = Self {
            file: file.into(),
            root: root.into(),
            shared: false,
            _owner: owner,
        };
        q.access(true,|db|{db.execute_batch(SCHEMA).map_err(err)?;db.execute(&format!("UPDATE analysis_jobs SET state={RECOVERED_STATE},token=NULL,expires=0 WHERE state='running'"),[]).map_err(err)?;Ok(())})?;
        Ok(q)
    }
    fn access<T>(
        &self,
        write: bool,
        work: impl FnOnce(&mut Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.shared {
            return crate::catalog_db::queue_access(&self.root, write, work);
        }
        let mut db = Connection::open(&self.file).map_err(err)?;
        db.busy_timeout(std::time::Duration::from_secs(10))
            .map_err(err)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")
            .map_err(err)?;
        work(&mut db)
    }
    /// Filesystem discovery happens outside the index lock. Only changed/new songs append.
    pub fn enqueue(
        &self,
        paths: impl IntoIterator<Item = (PathBuf, bool)>,
    ) -> Result<usize, String> {
        let mut prepared = Vec::new();
        for (path, complete) in paths {
            let path = PathBuf::from(
                path.to_str()
                    .ok_or("Song path is not UTF-8")?
                    .replace('\\', "/"),
            );
            if path.as_os_str().is_empty()
                || path
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
                || path.to_string_lossy().contains(':')
            {
                return Err("Queue song references must be relative to the library root".into());
            }
            let Ok(meta) = std::fs::metadata(crate::music_sources::audio_path(&self.root, &path))
            else {
                continue;
            };
            let stamp = format!(
                "{}:{}",
                meta.len(),
                meta.modified()
                    .map_err(err)?
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(err)?
                    .as_nanos()
            );
            prepared.push((
                path.to_str().ok_or("Song path is not UTF-8")?.to_owned(),
                stamp,
                complete,
            ));
        }
        self.enqueue_rows(prepared)
    }
    /// Explicit owner action only. Requeue completed analysis without deleting any
    /// preparation or changing a live claim. Refresh intent survives restarts.
    pub fn request_refresh(&self, paths: &[PathBuf]) -> Result<usize, String> {
        self.refresh_request(paths, false)
    }
    /// A newly confirmed scope holds unfinished older requests without deleting them.
    /// Only explicitly isolated queues may replace their pending selection.
    pub fn replace_refresh_scope(&self, paths: &[PathBuf]) -> Result<usize, String> {
        if self.shared {
            return Err("Choose an isolated queue for scoped re-analysis".into());
        }
        self.refresh_request(paths, true)
    }
    fn refresh_request(&self, paths: &[PathBuf], replace: bool) -> Result<usize, String> {
        if paths.is_empty() {
            return Err("Choose at least one song for re-analysis".into());
        }
        let mut rows = std::collections::BTreeMap::new();
        for path in paths {
            let key = path
                .to_str()
                .ok_or("Song path is not UTF-8")?
                .replace('\\', "/");
            if key.is_empty()
                || key.contains(':')
                || Path::new(&key)
                    .components()
                    .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                return Err("Queue references must be relative to the library".into());
            }
            let metadata = std::fs::metadata(crate::music_sources::audio_path(
                &self.root,
                Path::new(&key),
            ))
            .map_err(err)?;
            if !metadata.is_file() {
                return Err("Selected song is not a file".into());
            }
            let stamp = format!(
                "{}:{}",
                metadata.len(),
                metadata
                    .modified()
                    .map_err(err)?
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(err)?
                    .as_nanos()
            );
            rows.insert(key, stamp);
        }
        let count=self.access(true,|db|{
            let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
            if replace{
                tx.execute("INSERT OR IGNORE INTO analysis_refresh_scope(id) VALUES(1)",[]).map_err(err)?;
                tx.execute("DELETE FROM analysis_refresh_selection",[]).map_err(err)?;
                for path in rows.keys(){tx.execute("INSERT INTO analysis_refresh_selection(path) VALUES(?1)",[path]).map_err(err)?;}
                tx.execute("UPDATE analysis_jobs SET state='held',error=NULL,token=NULL,expires=0 WHERE state IN ('pending','failed')",[]).map_err(err)?;}
            let mut count=0;
            for (path,stamp) in &rows{
                let state:Option<String>=tx.query_row("SELECT state FROM analysis_jobs WHERE path=?1",[path],|row|row.get(0)).optional().map_err(err)?;
                if state.as_deref()==Some("running"){continue;}
                tx.execute("INSERT OR IGNORE INTO analysis_jobs(path,stamp,state) VALUES(?1,?2,'pending')",params![path,stamp]).map_err(err)?;
                tx.execute("INSERT OR IGNORE INTO analysis_refresh_requests(path) VALUES(?1)",[path]).map_err(err)?;
                tx.execute("UPDATE analysis_jobs SET state='pending',error=NULL,token=NULL,expires=0,attempts=0,stamp=?2 WHERE path=?1",params![path,stamp]).map_err(err)?;count+=1;
            }
            tx.commit().map_err(err)?;Ok(count)
        })?;
        if count > 0 && self.shared {
            crate::library_commits::tasks_committed(&self.root);
        }
        Ok(count)
    }
    /// Call only after a successful, complete scan of every configured source.
    /// A cached/partial library or an offline source is not an authoritative snapshot.
    /// Retire terminal history for vanished paths, retaining all live claims and audio.
    pub fn reconcile_discovered_paths(&self, paths: &[PathBuf]) -> Result<usize, String> {
        let present: std::collections::HashSet<_> = paths
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        let obsolete = self.access(false, |db| {
            let mut stmt = db
                .prepare("SELECT seq,path FROM analysis_jobs WHERE state IN ('done','failed')")
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(err)?;
            let mut obsolete = Vec::new();
            for row in rows {
                let (seq, path) = row.map_err(err)?;
                if !present.contains(&path) {
                    obsolete.push((seq, path));
                }
            }
            Ok(obsolete)
        })?;
        if obsolete.is_empty() {
            return Ok(0);
        }
        self.access(true, |db| {
            let tx=db.transaction().map_err(err)?;
            let mut removed=0;
            for (seq,path) in &obsolete {
                removed += tx.execute("DELETE FROM analysis_jobs WHERE seq=?1 AND path=?2 AND state IN ('done','failed')",params![seq,path]).map_err(err)?;
            }
            tx.commit().map_err(err)?;
            Ok(removed)
        })
    }
    /// The caller must have successfully scanned all configured sources.
    pub fn enqueue_discovered_tracks(&self, tracks: &[crate::Track]) -> Result<usize, String> {
        self.reconcile_discovered_paths(
            &tracks.iter().map(|t| t.path.clone()).collect::<Vec<_>>(),
        )?;
        self.enqueue_tracks(tracks)
    }
    /// Use directory metadata instead of a second per-file NAS stat pass.
    pub fn enqueue_tracks(&self, tracks: &[crate::Track]) -> Result<usize, String> {
        self.reconcile_non_music(tracks)?;
        let mut rows = Vec::new();
        let mut fallback = Vec::new();
        for track in tracks {
            if !crate::media_kind::is_music(&track.path, &track.preparation) {
                continue;
            }
            let key = track
                .path
                .to_str()
                .ok_or("Song path is not UTF-8")?
                .replace('\\', "/");
            if Path::new(&key).is_absolute()
                || key.contains(':')
                || Path::new(&key)
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Queue references must be relative".into());
            }
            let stamp = track
                .preparation
                .extensions
                .get("scan_source_stat")
                .and_then(|s| {
                    Some(format!(
                        "{}:{}",
                        s["size"].as_u64()?,
                        s["modified_ns"].as_str()?
                    ))
                });
            if let Some(stamp) = stamp {
                rows.push((key, stamp, false));
            } else {
                fallback.push((track.path.clone(), false));
            }
        }
        Ok(self.enqueue_rows(rows)? + self.enqueue(fallback)?)
    }
    fn enqueue_rows(&self, prepared: Vec<(String, String, bool)>) -> Result<usize, String> {
        let mut added = 0;
        for chunk in prepared.chunks(500) {
            let changed = self.access(false, |db| {
                for (key, stamp, _) in chunk {
                    let old: Option<(String, String)> = db
                        .query_row(
                            "SELECT stamp,state FROM analysis_jobs WHERE path=?1",
                            [key],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()
                        .map_err(err)?;
                    if old.is_none_or(|(old, state)| old != *stamp && state != "running") {
                        return Ok(true);
                    }
                }
                Ok(false)
            })?;
            if !changed {
                continue;
            }
            let committed = self.access(true, |db| {
                let tx = db.transaction().map_err(err)?;
                let mut added = 0;
                for (key, stamp, complete) in chunk {
                    let old: Option<(String, String)> = tx
                        .query_row(
                            "SELECT stamp,state FROM analysis_jobs WHERE path=?1",
                            [key],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()
                        .map_err(err)?;
                    let mut complete = *complete;
                    if let Some((old, state)) = old {
                        if old == *stamp || state == "running" {
                            continue;
                        }
                        if old.is_empty() && state == "pending" {
                            tx.execute(
                                "UPDATE analysis_jobs SET stamp=?2 WHERE path=?1",
                                params![key, stamp],
                            )
                            .map_err(err)?;
                            continue;
                        }
                        complete = false;
                        tx.execute("DELETE FROM analysis_jobs WHERE path=?1", [key])
                            .map_err(err)?;
                    }
                    tx.execute(
                        "INSERT INTO analysis_jobs(path,stamp,state) VALUES(?1,?2,?3)",
                        params![key, stamp, if complete { "done" } else { "pending" }],
                    )
                    .map_err(err)?;
                    added += 1;
                }
                tx.commit().map_err(err)?;
                Ok(added)
            })?;
            added += committed;
            if committed > 0 && self.shared {
                crate::library_commits::tasks_committed(&self.root);
            }
        }
        if added > 0 && self.shared {
            let metadata = self.root.join("ampdj");
            let mut marker = tempfile::NamedTempFile::new_in(&metadata).map_err(err)?;
            std::io::Write::write_all(&mut marker, crate::coordination::token().as_bytes())
                .map_err(err)?;
            marker.as_file().sync_all().map_err(err)?;
            marker
                .persist(metadata.join("analysis-tasks.changed"))
                .map_err(err)?;
        }
        Ok(added)
    }
    pub fn cached_complete(root: &Path, track: &crate::Track) -> bool {
        Self::cached_preparation_complete(root, &track.path, &track.preparation)
    }
    pub fn cached_preparation_complete(root: &Path, path: &Path, p: &crate::Preparation) -> bool {
        if !crate::media_kind::is_music(path, p) {
            return true;
        }
        if p.analysis.is_none() || p.source_sha256.is_none() {
            return false;
        }
        let Ok(meta) = std::fs::metadata(crate::music_sources::audio_path(root, path)) else {
            return false;
        };
        let ns = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos().to_string());
        p.extensions.get("analysis_source_stat").is_some_and(|s| {
            s["size"].as_u64() == Some(meta.len()) && s["modified_ns"].as_str() == ns.as_deref()
        })
    }

    /// Read-only scoped/publication status; never claims a job or exposes its path/error.
    pub fn job_state(&self, path: &Path) -> Result<Option<String>, String> {
        let key = path
            .to_str()
            .ok_or("Invalid queue path")?
            .replace('\\', "/");
        self.access(false, |db| {
            db.query_row(
                "SELECT state FROM analysis_jobs WHERE path=?1",
                [key],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)
        })
    }
    pub fn next(&self) -> Result<Option<Job>, String> {
        let waiting=self.access(false,|db|db.query_row("SELECT EXISTS(SELECT 1 FROM analysis_jobs WHERE state='pending' OR (state='running' AND expires<?1))",[crate::coordination::now()? as i64],|r|r.get::<_,bool>(0)).map_err(err))?;
        if !waiting {
            return Ok(None);
        }
        self.access(true,|db|{
        let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;let now=crate::coordination::now()? as i64;
        tx.execute(&format!("UPDATE analysis_jobs SET state={RECOVERED_STATE},token=NULL WHERE state='running' AND expires<?1"),[now]).map_err(err)?;
        let scoped:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM analysis_refresh_scope)",[],|row|row.get(0)).map_err(err)?;
        if scoped{tx.execute("UPDATE analysis_jobs SET state='held' WHERE state='pending' AND NOT EXISTS(SELECT 1 FROM analysis_refresh_selection WHERE analysis_refresh_selection.path=analysis_jobs.path)",[]).map_err(err)?;}
        let path:Option<String>=tx.query_row("SELECT path FROM analysis_jobs WHERE state='pending' ORDER BY seq LIMIT 1",[],|r|r.get(0)).optional().map_err(err)?;
        let job=if let Some(path)=path{let token=crate::coordination::token();tx.execute("UPDATE analysis_jobs SET state='running',token=?2,expires=?3,device=?4,attempts=attempts+1 WHERE path=?1",params![path,token,now+90000,crate::coordination::device_id()?]).map_err(err)?;let force=tx.query_row("SELECT EXISTS(SELECT 1 FROM analysis_refresh_requests WHERE path=?1)",[&path],|r|r.get(0)).map_err(err)?;Some(Job{path:path.into(),token,force})}else{None};tx.commit().map_err(err)?;Ok(job)
    })
    }
    pub fn heartbeat(&self, job: &Job) -> Result<(), String> {
        self.access(true,|db|{let now=crate::coordination::now()? as i64;let n=db.execute("UPDATE analysis_jobs SET expires=?3 WHERE path=?1 AND token=?2 AND state='running' AND expires>=?4",params![job.path.to_str(),job.token,now+90000,now]).map_err(err)?;if n!=1{return Err("Queue claim expired".into());}Ok(())})
    }
    pub fn defer(&self, job: &Job) -> Result<(), String> {
        self.access(true,|db|{let now=crate::coordination::now()? as i64;let count=db.execute("UPDATE analysis_jobs SET expires=?3 WHERE path=?1 AND token=?2 AND state='running' AND expires>=?4",params![job.path.to_str(),job.token,now+60000,now]).map_err(err)?;if count!=1{return Err("Queue claim expired".into());}Ok(())})
    }
    pub fn keep_alive(&self, job: &Job) -> KeepAlive {
        let (tx, rx) = std::sync::mpsc::channel();
        let q = self.clone();
        let job = Job {
            path: job.path.clone(),
            token: job.token.clone(),
            force: job.force,
        };
        let worker = std::thread::spawn(move || {
            renew_until_stopped(
                |delay| {
                    matches!(
                        rx.recv_timeout(delay),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    )
                },
                || q.heartbeat(&job),
            );
        });
        KeepAlive {
            stop: Some(tx),
            worker: Some(worker),
        }
    }
    pub fn temporary_failure(message: &str) -> bool {
        message.contains("Shared record busy; retry after reloading")
    }
    pub fn recover_contention(&self) -> Result<usize, String> {
        let n:usize=self.access(false,|db|db.query_row("SELECT COUNT(*) FROM analysis_jobs WHERE state='failed' AND error LIKE '%Shared record busy; retry after reloading%'",[],|r|r.get(0)).map_err(err))?;
        if n == 0 {
            return Ok(0);
        }
        self.access(true,|db|{let tx=db.transaction().map_err(err)?;let count=tx.execute("UPDATE analysis_jobs SET state='pending',token=NULL,expires=0,error=NULL WHERE state='failed' AND error LIKE '%Shared record busy; retry after reloading%'",[]).map_err(err)?;tx.commit().map_err(err)?;Ok(count)})
    }
    pub fn finish(&self, job: &Job, result: Result<(), &str>) -> Result<(), String> {
        if result.is_err_and(Self::temporary_failure) {
            return self.defer(job);
        }
        let stamp = std::fs::metadata(crate::music_sources::audio_path(&self.root, &job.path))
            .ok()
            .and_then(|m| {
                Some(format!(
                    "{}:{}",
                    m.len(),
                    m.modified()
                        .ok()?
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()?
                        .as_nanos()
                ))
            })
            .unwrap_or_default();
        let completed=self.access(true,|db|{
        let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
        let(state,error)=match result{Ok(())=>("done",String::new()),Err(e)=>("failed",e.chars().take(2048).collect())};
        let outside:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM analysis_refresh_scope) AND NOT EXISTS(SELECT 1 FROM analysis_refresh_selection WHERE path=?1)",[job.path.to_str()],|row|row.get(0)).map_err(err)?;
        let state=if result.is_err()&&outside{"held"}else{state};
        let n=tx.execute("UPDATE analysis_jobs SET state=?3,error=?4,token=NULL,expires=0,stamp=?6 WHERE path=?1 AND token=?2 AND state='running' AND expires>=?5",params![job.path.to_str(),job.token,state,error,crate::coordination::now()? as i64,stamp]).map_err(err)?;
        if n!=1{return Err("Queue ownership changed; completion rejected".into());}
        if result.is_ok(){tx.execute("DELETE FROM analysis_refresh_requests WHERE path=?1",[job.path.to_str()]).map_err(err)?;}
        tx.commit().map_err(err)?;Ok(())
    });
        if completed.is_ok() && self.shared {
            crate::library_commits::tasks_committed(&self.root);
        }
        completed
    }
    pub fn retry_failed(&self) -> Result<usize, String> {
        self.access(true,|db|{
        let tx=db.transaction().map_err(err)?;
        let count:usize=tx.query_row("SELECT COUNT(*) FROM analysis_jobs WHERE state='failed'",[],|r|r.get(0)).map_err(err)?;
        tx.execute_batch("CREATE TEMP TABLE retry_jobs AS SELECT path,stamp,attempts FROM analysis_jobs WHERE state='failed' ORDER BY seq; DELETE FROM analysis_jobs WHERE state='failed'; INSERT INTO analysis_jobs(path,stamp,state,attempts) SELECT path,stamp,'pending',attempts FROM retry_jobs ORDER BY rowid; DROP TABLE retry_jobs;").map_err(err)?;tx.commit().map_err(err)?;Ok(count)
    })
    }
    /// Read status without opening/resetting a queue or starting preparation.
    pub fn saved_stats(root: &Path) -> Result<Option<Stats>, String> {
        if !crate::catalog_db::path(root).is_file() {
            return Ok(None);
        }
        crate::catalog_db::queue_access(root, false, |db| {
            let exists = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='analysis_jobs')",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(err)?;
            if exists {
                Self::read_stats(db).map(Some)
            } else {
                Ok(None)
            }
        })
    }
    pub fn stats(&self) -> Result<Stats, String> {
        self.access(false, Self::read_stats)
    }
    fn read_stats(db: &mut Connection) -> Result<Stats, String> {
        let mut stats = Stats::default();
        let mut q = db
            .prepare(
                "SELECT state,COUNT(*) FROM analysis_jobs WHERE state != 'held' GROUP BY state",
            )
            .map_err(err)?;
        for row in q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?)))
            .map_err(err)?
        {
            let (s, n) = row.map_err(err)?;
            stats.total += n;
            match s.as_str() {
                "done" => stats.done += n,
                "failed" => stats.failed += n,
                _ => stats.pending += n,
            }
        }
        Ok(stats)
    }
}
/// Retry only known publication-lock contention. Each attempt still checks the
/// persisted token and expiry inside heartbeat; retries never extend an expired
/// claim. Three short retries bound lock pressure and shutdown remains interruptible.
fn renew_until_stopped(
    mut wait: impl FnMut(std::time::Duration) -> bool,
    mut heartbeat: impl FnMut() -> Result<(), String>,
) {
    use std::time::Duration;
    const NORMAL: Duration = Duration::from_secs(20);
    const RETRIES: [Duration; 3] = [
        Duration::from_secs(2),
        Duration::from_secs(5),
        Duration::from_secs(10),
    ];
    let mut delay = NORMAL;
    let mut failures = 0;
    while wait(delay) {
        match heartbeat() {
            Ok(()) => {
                failures = 0;
                delay = NORMAL;
            }
            Err(error) if Queue::temporary_failure(&error) && failures < RETRIES.len() => {
                delay = RETRIES[failures];
                failures += 1;
            }
            // Ownership loss, corrupt data and unknown I/O errors fail closed.
            Err(_) => break,
        }
    }
}

pub struct KeepAlive {
    stop: Option<std::sync::mpsc::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Drop for KeepAlive {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_observations_are_not_confirmed_with_a_second_stat() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("music");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("song.wav"), b"audio").unwrap();
        let library = crate::scan_job_inputs(&root).unwrap();
        std::fs::remove_file(root.join("song.wav")).unwrap();
        let q = Queue::open(&dir.path().join("queue.ampdb"), &root).unwrap();
        assert_eq!(q.enqueue_tracks(&library.tracks).unwrap(), 1);
        assert_eq!(q.next().unwrap().unwrap().path, Path::new("song.wav"));
    }
    #[test]
    fn cached_waiting_songs_start_without_a_filesystem_rescan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("offline-root");
        let q = Queue::open(&dir.path().join("queue.ampdb"), &root).unwrap();
        let tracks = vec![crate::Track {
            path: "new.wav".into(),
            title: "New".into(),
            preparation: Default::default(),
        }];
        assert_eq!(q.seed_known(&tracks).unwrap(), 1);
        let job = q.next().unwrap().unwrap();
        assert_eq!(job.path, Path::new("new.wav"));
        q.finish(&job, Err("source offline")).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("new.wav"), b"returned").unwrap();
        q.enqueue([("new.wav".into(), false)]).unwrap();
        assert!(q.next().unwrap().is_some());
    }
    #[test]
    fn queue_paths_use_portable_relative_separators() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("music");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/song.wav"), b"audio").unwrap();
        let q = Queue::open(&dir.path().join("queue.ampdb"), &root).unwrap();
        q.enqueue([(PathBuf::from(r"sub\song.wav"), false)])
            .unwrap();
        let job = q.next().unwrap().unwrap();
        assert_eq!(job.path.to_str().unwrap(), "sub/song.wav");
        assert!(
            q.enqueue([(PathBuf::from(r"C:\Music\song.wav"), false)])
                .is_err()
        );
    }
    #[test]
    fn shared_index_claims_are_exclusive_expire_and_do_not_rewrite_unchanged_work() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("music");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("song.wav"), b"audio").unwrap();
        crate::catalog_db::compact(&root).unwrap();
        let mut a = Queue::open(&dir.path().join("a.ampdb"), &root).unwrap();
        a.shared = true;
        a.access(true, |db| db.execute_batch(SCHEMA).map_err(err))
            .unwrap();
        let mut b = Queue::open(&dir.path().join("b.ampdb"), &root).unwrap();
        b.shared = true;
        a.enqueue([("song.wav".into(), false)]).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let (old, other) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                barrier.wait();
                a.next().unwrap()
            });
            let second = scope.spawn(|| {
                barrier.wait();
                b.next().unwrap()
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(old.is_some(), other.is_some());
        let old = old.or(other).unwrap();
        crate::catalog_db::write(
            &root.join("ampdj/tracks/song.wav.json"),
            &serde_json::to_vec(&crate::Preparation::default()).unwrap(),
        )
        .unwrap();
        assert_eq!(a.stats().unwrap().total, 1);
        assert!(b.next().unwrap().is_none());
        a.access(true, |db| {
            db.execute("UPDATE analysis_jobs SET expires=0", [])
                .map(|_| ())
                .map_err(err)
        })
        .unwrap();
        let next = b.next().unwrap().unwrap();
        assert_eq!(next.path, old.path);
        assert!(a.finish(&old, Ok(())).is_err());
        assert!(a.heartbeat(&old).is_err());
        assert!(a.defer(&old).is_err());
        b.finish(&next, Ok(())).unwrap();
        let before = std::fs::read(crate::catalog_db::path(&root)).unwrap();
        assert_eq!(a.enqueue([("song.wav".into(), false)]).unwrap(), 0);
        assert!(a.next().unwrap().is_none());
        assert_eq!(
            before,
            std::fs::read(crate::catalog_db::path(&root)).unwrap()
        );
        assert_eq!(a.stats().unwrap().done, 1);
    }
    #[test]
    fn fifo_changes_resume_and_failure_do_not_restart_completed_work() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("music");
        std::fs::create_dir(&root).unwrap();
        for name in ["a.wav", "b.wav", "c.wav"] {
            std::fs::write(root.join(name), b"audio").unwrap();
            // Pin the fixture timestamp so delayed SMB write times cannot simulate an edit.
            std::fs::File::options()
                .write(true)
                .open(root.join(name))
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
                .unwrap();
        }
        let file = dir.path().join("queue.ampdb");
        let q = Queue::open(&file, &root).unwrap();
        assert!(q.enqueue([(root.join("a.wav"), false)]).is_err());
        assert!(q.enqueue([("../escape.wav".into(), false)]).is_err());
        q.enqueue([("a.wav".into(), false), ("b.wav".into(), false)])
            .unwrap();
        let a = q.next().unwrap().unwrap();
        assert_eq!(a.path, Path::new("a.wav"));
        q.finish(&a, Ok(())).unwrap();
        let b = q.next().unwrap().unwrap();
        q.enqueue([("c.wav".into(), false)]).unwrap();
        drop(q);
        let q = Queue::open(&file, &root).unwrap();
        assert!(q.finish(&b, Ok(())).is_err());
        let b = q.next().unwrap().unwrap();
        assert_eq!(b.path, Path::new("b.wav"));
        q.finish(&b, Err("bad audio")).unwrap();
        let c = q.next().unwrap().unwrap();
        assert_eq!(c.path, Path::new("c.wav"));
        q.finish(&c, Ok(())).unwrap();
        assert_eq!(
            q.enqueue([
                ("a.wav".into(), false),
                ("b.wav".into(), false),
                ("c.wav".into(), false)
            ])
            .unwrap(),
            0
        );
        assert!(q.next().unwrap().is_none());
        std::fs::write(root.join("a.wav"), b"changed audio").unwrap();
        q.enqueue([("a.wav".into(), false)]).unwrap();
        assert_eq!(q.next().unwrap().unwrap().path, Path::new("a.wav"));
        assert_eq!(q.stats().unwrap().failed, 1);
    }
    #[test]
    fn six_thousand_jobs_are_persistent_without_retaining_preparation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("music");
        std::fs::create_dir(&root).unwrap();
        for i in 0..6001 {
            std::fs::write(root.join(format!("{i}.wav")), b"audio").unwrap();
        }
        let file = dir.path().join("queue.ampdb");
        let q = Queue::open(&file, &root).unwrap();
        q.enqueue((0..6001).map(|i| (PathBuf::from(format!("{i}.wav")), false)))
            .unwrap();
        // Simulate persisted completions at scale; actual claim/finish fencing is tested above.
        q.access(true, |db| {
            db.execute("UPDATE analysis_jobs SET state='done' WHERE seq<=5001", [])
                .map(|_| ())
                .map_err(err)
        })
        .unwrap();
        drop(q);
        let q = Queue::open(&file, &root).unwrap();
        assert_eq!(q.stats().unwrap().done, 5001);
        assert_eq!(q.stats().unwrap().pending, 1000);
        assert_eq!(q.next().unwrap().unwrap().path, Path::new("5001.wav"));
    }
}

#[cfg(test)]
mod transient_failure_tests {
    use super::*;
    #[test]
    fn lock_contention_stays_pending_and_legacy_contention_is_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let q = Queue::open(&dir.path().join("queue.db"), dir.path()).unwrap();
        q.enqueue_rows(vec![("song.mp3".into(), "stamp".into(), false)])
            .unwrap();
        let job = q.next().unwrap().unwrap();
        q.finish(&job, Err("Shared record busy; retry after reloading"))
            .unwrap();
        assert_eq!(q.stats().unwrap().failed, 0);
        assert_eq!(q.stats().unwrap().pending, 1);
        q.access(true,|db|{db.execute("UPDATE analysis_jobs SET state='failed',error='Shared record busy; retry after reloading'",[]).map_err(err)?;Ok(())}).unwrap();
        assert_eq!(q.recover_contention().unwrap(), 1);
        assert_eq!(q.stats().unwrap().failed, 0);
        let job = q.next().unwrap().unwrap();
        q.finish(&job, Err("Audio decoding failed")).unwrap();
        assert_eq!(q.recover_contention().unwrap(), 0);
        assert_eq!(q.stats().unwrap().failed, 1);
    }
}

#[cfg(test)]
mod heartbeat_retry_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn transient_failure_recovers_and_resets_retry_budget() {
        let mut outcomes = [
            Err("Shared record busy; retry after reloading".into()),
            Ok(()),
            Err("Shared analysis queue: Shared record busy; retry after reloading".into()),
            Ok(()),
            Err("Queue claim expired".into()),
        ]
        .into_iter();
        let mut delays = Vec::new();
        renew_until_stopped(
            |d| {
                delays.push(d.as_secs());
                true
            },
            || outcomes.next().unwrap(),
        );
        assert_eq!(delays, [20, 2, 20, 2, 20]);
        assert!(outcomes.next().is_none());
    }

    #[test]
    fn persistent_contention_is_bounded() {
        let mut delays = Vec::new();
        let mut attempts = 0;
        renew_until_stopped(
            |d| {
                delays.push(d.as_secs());
                true
            },
            || {
                attempts += 1;
                Err("Shared record busy; retry after reloading".into())
            },
        );
        assert_eq!(attempts, 4);
        assert_eq!(delays, [20, 2, 5, 10]);
    }

    #[test]
    fn cancellation_during_backoff_prevents_another_write() {
        let mut attempts = 0;
        renew_until_stopped(
            |d| d == Duration::from_secs(20),
            || {
                attempts += 1;
                Err("Shared record busy; retry after reloading".into())
            },
        );
        assert_eq!(attempts, 1);
    }

    #[test]
    fn ownership_loss_and_unknown_errors_are_terminal() {
        for error in [
            "Queue claim expired",
            "database disk image is malformed",
            "Permission denied",
        ] {
            let mut attempts = 0;
            renew_until_stopped(
                |_| true,
                || {
                    attempts += 1;
                    Err(error.into())
                },
            );
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn disconnected_stop_channel_does_not_renew() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        drop(tx);
        renew_until_stopped(
            |d| {
                matches!(
                    rx.recv_timeout(d),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                )
            },
            || panic!("renewal after worker owner disconnected"),
        );
    }
}

#[cfg(test)]
mod spoken_backlog_regressions {
    use super::*;
    #[test]
    fn legacy_audiobook_backlog_is_removed_before_dispatch_without_touching_audio() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("music");
        let book = root.join("audios/Light Novels Audiobooks/Chapter.mp3");
        std::fs::create_dir_all(book.parent().unwrap()).unwrap();
        std::fs::write(&book, b"protected book audio").unwrap();
        std::fs::write(root.join("song.mp3"), b"music").unwrap();
        let q = Queue::open(&temp.path().join("queue.ampdb"), &root).unwrap();
        q.access(true,|db|{db.execute("INSERT INTO analysis_jobs(path,stamp,state) VALUES('audios/Light Novels Audiobooks/Chapter.mp3','','pending')",[]).map_err(err)?;Ok(())}).unwrap();
        q.seed_known(&[crate::Track {
            path: "song.mp3".into(),
            title: "song".into(),
            preparation: Default::default(),
        }])
        .unwrap();
        assert_eq!(q.next().unwrap().unwrap().path, Path::new("song.mp3"));
        assert_eq!(q.stats().unwrap().total, 1);
        assert_eq!(std::fs::read(&book).unwrap(), b"protected book audio");
    }
}

#[cfg(test)]
mod discovery_reconciliation_regressions {
    use super::*;
    #[test]
    fn complete_discovery_retires_only_missing_terminal_jobs() {
        let temp = tempfile::tempdir().unwrap();
        let q = Queue::open(&temp.path().join("queue.ampdb"), temp.path()).unwrap();
        q.access(true, |db| {
            for (path, state) in [
                ("removed.mp3", "done"),
                ("missing.mp3", "failed"),
                ("present.mp3", "failed"),
                ("waiting.mp3", "pending"),
                ("claimed.mp3", "running"),
            ] {
                db.execute(
                    "INSERT INTO analysis_jobs(path,stamp,state) VALUES(?1,'',?2)",
                    params![path, state],
                )
                .map_err(err)?;
            }
            Ok(())
        })
        .unwrap();
        q.seed_known(&[]).unwrap();
        assert_eq!(
            q.stats().unwrap().total,
            5,
            "cached resume must not prune history"
        );
        assert_eq!(
            q.reconcile_discovered_paths(&["present.mp3".into()])
                .unwrap(),
            2
        );
        let stats = q.stats().unwrap();
        assert_eq!(stats.total, 3);
        assert_eq!(stats.failed, 1);
        assert_eq!(stats.pending, 2);
    }
    #[test]
    fn explicit_music_override_and_preparation_survive_spoken_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let path = Path::new("audios/song.mp3");
        std::fs::create_dir_all(temp.path().join("audios")).unwrap();
        std::fs::write(temp.path().join(path), b"keep audio").unwrap();
        let mut preparation = crate::Preparation::default();
        preparation
            .extensions
            .insert("media_kind".into(), serde_json::json!("music"));
        crate::preparation::save(temp.path(), path, &preparation).unwrap();
        let q = Queue::open(&temp.path().join("queue.ampdb"), temp.path()).unwrap();
        q.enqueue([(path.into(), false)]).unwrap();
        assert_eq!(q.reconcile_non_music(&[]).unwrap(), 0);
        assert_eq!(q.stats().unwrap().total, 1);
        assert_eq!(
            crate::preparation::load(&temp.path().join(path))
                .unwrap()
                .extensions
                .get("media_kind"),
            Some(&serde_json::json!("music"))
        );
        assert_eq!(
            std::fs::read(temp.path().join(path)).unwrap(),
            b"keep audio"
        );
    }
}

#[cfg(test)]
mod saved_status_tests {
    use super::*;
    #[test]
    fn saved_status_is_read_only_and_keeps_running_claims_untouched() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Queue::saved_stats(dir.path()).unwrap().is_none());
        assert!(!dir.path().join("ampdj").exists());
        std::fs::create_dir(dir.path().join("ampdj")).unwrap();
        let file = crate::catalog_db::path(dir.path());
        let db = Connection::open(&file).unwrap();
        db.execute_batch("PRAGMA user_version=1; CREATE TABLE records(key TEXT PRIMARY KEY,document TEXT NOT NULL);").unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch("INSERT INTO analysis_jobs(path,stamp,state,token,expires) VALUES('a.mp3','1','failed',NULL,0),('b.mp3','1','running','owned',9999999999999);").unwrap();
        drop(db);
        let before = std::fs::read(&file).unwrap();
        let stats = Queue::saved_stats(dir.path()).unwrap().unwrap();
        assert_eq!((stats.total, stats.failed, stats.pending), (2, 1, 1));
        assert_eq!(std::fs::read(&file).unwrap(), before);
        let db = Connection::open(&file).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT token FROM analysis_jobs WHERE path='b.mp3'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "owned"
        );
    }
}

#[cfg(test)]
mod isolated_tests {
    use super::*;
    #[test]
    fn isolated_queue_stays_local_even_when_shared_catalog_exists() {
        let root = tempfile::tempdir().unwrap();
        crate::coordination::library_id(root.path()).unwrap();
        crate::catalog_db::compact(root.path()).unwrap();
        let identity = crate::coordination::token();
        let queue =
            Queue::isolated_for_library(root.path(), "cast-ingest:test", &identity).unwrap();
        assert!(!queue.shared);
        assert_ne!(queue.file, crate::catalog_db::path(root.path()));
        let file = queue.file.clone();
        drop(queue);
        let other =
            Queue::isolated_for_library(root.path(), "cast-ingest:test", "replacement").unwrap();
        assert_ne!(file, other.file);
        let other_file = other.file.clone();
        drop(other);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_file(other_file).unwrap();
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::*;
    #[test]
    fn refresh_is_durable_deduplicated_and_does_not_steal_claims() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(root.join("song.wav"), b"source stays unchanged").unwrap();
        let file = root.join("queue.db");
        let queue = Queue::open(&file, root).unwrap();
        queue.enqueue([("song.wav".into(), true)]).unwrap();
        assert_eq!(queue.stats().unwrap().done, 1);
        assert_eq!(
            queue
                .request_refresh(&["song.wav".into(), "song.wav".into()])
                .unwrap(),
            1
        );
        drop(queue);
        let queue = Queue::open(&file, root).unwrap();
        let job = queue.next().unwrap().unwrap();
        assert!(job.force);
        assert_eq!(queue.request_refresh(&["song.wav".into()]).unwrap(), 0);
        queue.finish(&job, Err("fixture failure")).unwrap();
        queue.retry_failed().unwrap();
        let job = queue.next().unwrap().unwrap();
        assert!(job.force);
        queue.finish(&job, Ok(())).unwrap();
        assert!(queue.next().unwrap().is_none());
        assert_eq!(
            std::fs::read(root.join("song.wav")).unwrap(),
            b"source stays unchanged"
        );
        assert!(!root.join("ampdj").exists());
    }
    #[test]
    fn confirming_b_never_drains_unfinished_a_outside_the_new_scope() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for name in ["a.wav", "b.wav"] {
            std::fs::write(root.join(name), b"fixture audio").unwrap();
        }
        let queue = Queue::open(&root.join("queue.db"), root).unwrap();
        queue.replace_refresh_scope(&["a.wav".into()]).unwrap();
        queue.replace_refresh_scope(&["b.wav".into()]).unwrap();
        let job = queue.next().unwrap().unwrap();
        assert_eq!(job.path, Path::new("b.wav"));
        assert!(job.force);
        queue.finish(&job, Ok(())).unwrap();
        assert!(queue.next().unwrap().is_none());
        assert_eq!(queue.stats().unwrap().pending, 0);
        assert_eq!(
            queue.job_state(Path::new("a.wav")).unwrap().as_deref(),
            Some("held")
        );
        queue.replace_refresh_scope(&["a.wav".into()]).unwrap();
        assert_eq!(queue.next().unwrap().unwrap().path, Path::new("a.wav"));
    }
    #[test]
    fn old_running_jobs_remain_outside_new_scope_on_expiry_and_restart() {
        for restart in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path();
            for name in ["a.wav", "b.wav"] {
                std::fs::write(root.join(name), b"audio").unwrap();
            }
            let file = root.join("queue.db");
            let mut queue = Queue::open(&file, root).unwrap();
            queue.replace_refresh_scope(&["a.wav".into()]).unwrap();
            let old = queue.next().unwrap().unwrap();
            queue.replace_refresh_scope(&["b.wav".into()]).unwrap();
            if restart {
                drop(queue);
                queue = Queue::open(&file, root).unwrap();
            } else {
                queue
                    .access(true, |db| {
                        db.execute("UPDATE analysis_jobs SET expires=0 WHERE path='a.wav'", [])
                            .map(|_| ())
                            .map_err(err)
                    })
                    .unwrap();
            }
            let job = queue.next().unwrap().unwrap();
            assert_eq!(job.path, Path::new("b.wav"));
            queue.finish(&job, Ok(())).unwrap();
            assert!(queue.next().unwrap().is_none());
            assert_eq!(queue.job_state(&old.path).unwrap().as_deref(), Some("held"));
        }
    }
    #[test]
    fn stale_completion_cannot_clear_explicit_refresh() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(root.join("song.wav"), b"audio").unwrap();
        let queue = Queue::open(&root.join("queue.db"), root).unwrap();
        queue.request_refresh(&["song.wav".into()]).unwrap();
        let job = queue.next().unwrap().unwrap();
        let stale = Job {
            path: job.path.clone(),
            token: "stale".into(),
            force: true,
        };
        assert!(queue.finish(&stale, Ok(())).is_err());
        queue.finish(&job, Err("retry")).unwrap();
        queue.retry_failed().unwrap();
        assert!(queue.next().unwrap().unwrap().force);
        assert!(queue.request_refresh(&["../outside.wav".into()]).is_err());
    }
}
