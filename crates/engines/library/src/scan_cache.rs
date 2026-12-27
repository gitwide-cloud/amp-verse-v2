//! Local metadata snapshot. A folder becomes reusable only after a complete scan.
use super::*;
use rusqlite::{Connection, params};
use std::sync::Mutex;

#[derive(Default)]
pub(super) struct Cache(Option<Mutex<Connection>>);
type Row = (data::Track, Location);

// Sidecar edits do not change the audio timestamp. Inspect directory entries once
// per changed metadata directory, never open the whole collection of audio files.
fn refresh_edits(folder: &Path, stamp: u64, rows: &mut [Row]) {
    use std::collections::HashMap;
    use std::time::UNIX_EPOCH;
    let tracks = folder.join("ampdj/tracks");
    let mut by_path = HashMap::new();
    let mut dirs = std::collections::HashSet::new();
    for (i, (_, loc)) in rows.iter().enumerate() {
        if loc.root != folder {
            continue;
        }
        let mut name = loc.relative.as_os_str().to_owned();
        name.push(".json");
        let path = tracks.join(name);
        if let Some(dir) = path.parent() {
            dirs.insert(dir.to_owned());
        }
        by_path.insert(path, i);
        if !loc.id.contains(['/', '\\']) {
            by_path.insert(tracks.join("song-id").join(format!("{}.json", loc.id)), i);
        }
    }
    dirs.insert(tracks.join("song-id"));
    let recent = |metadata: &std::fs::Metadata| {
        metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|t| t.as_millis() >= u128::from(stamp))
    };
    for dir in dirs {
        if !dir
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && recent(&m))
        {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(&idx) = by_path.get(&entry.path()) else {
                continue;
            };
            if !entry.metadata().is_ok_and(|m| m.is_file() && recent(&m)) {
                continue;
            }
            let (track, loc) = &mut rows[idx];
            let Ok(audio) = data::resolve(folder, &loc.relative) else {
                continue;
            };
            let Ok(p) = data::preparation::load(&audio) else {
                continue;
            };
            if data::song_registry::registered_id(&p).is_some_and(|id| id != loc.id) {
                continue;
            }
            if let Some(title) = p
                .extensions
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                track.title = title.to_owned();
            }
            loc.art = p
                .extensions
                .get("artwork_id")
                .and_then(Value::as_str)
                .and_then(|key| {
                    let bytes = data::artwork::read(folder, key).ok()??;
                    let url = thumbnail(bytes, 48).ok()?;
                    Some(std::sync::Arc::from(url.as_str()?))
                });
            track.preparation = p;
        }
    }
}

impl Cache {
    fn open(dir: PathBuf) -> rusqlite::Result<Self> {
        let db = Connection::open(dir.join("music-index.sqlite"))?;
        db.execute_batch("PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS folders (folder TEXT PRIMARY KEY, stamp INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS songs (id TEXT PRIMARY KEY, folder TEXT NOT NULL, row BLOB NOT NULL);
            CREATE INDEX IF NOT EXISTS songs_folder ON songs(folder);")?;
        Ok(Self(Some(Mutex::new(db))))
    }

    fn read(&self, folder: &Path) -> Option<(u64, Vec<Row>)> {
        let db = self.0.as_ref()?.lock().ok()?;
        let key = folder.to_str()?;
        let stamp = db
            .query_row("SELECT stamp FROM folders WHERE folder=?1", [key], |r| {
                r.get(0)
            })
            .ok()?;
        let mut query = db
            .prepare("SELECT row FROM songs WHERE folder=?1 ORDER BY rowid")
            .ok()?;
        let mut rows = query.query([key]).ok()?;
        let mut songs = Vec::new();
        while let Some(row) = rows.next().ok()? {
            let (track, loc): Row =
                serde_json::from_slice(row.get_ref(0).ok()?.as_blob().ok()?).ok()?;
            if loc.folder != folder
                || browse::display(&loc.root) != browse::display(folder)
                || loc.relative != track.path
                || !loc
                    .relative
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                || !data::supported(&loc.relative)
            {
                return None;
            }
            songs.push((track, loc));
        }
        Some((stamp, songs))
    }

    pub(super) fn forget(&self, folder: &Path) {
        let Some(mut db) = self.0.as_ref().and_then(|db| db.lock().ok()) else {
            return;
        };
        let Ok(tx) = db.transaction() else { return };
        if tx
            .execute("DELETE FROM folders WHERE folder=?1", [folder.to_str()])
            .is_ok()
            && tx
                .execute("DELETE FROM songs WHERE folder=?1", [folder.to_str()])
                .is_ok()
        {
            let _ = tx.commit();
        }
    }

    pub(super) fn update<'a>(
        &self,
        rows: impl Iterator<Item = (&'a data::Track, &'a Location)>,
        removed: &[String],
        done: Option<(&Path, u64)>,
    ) {
        let Some(mut db) = self.0.as_ref().and_then(|db| db.lock().ok()) else {
            return;
        };
        let Ok(tx) = db.transaction() else { return };
        for (track, loc) in rows {
            let Ok(bytes) = serde_json::to_vec(&(track, loc)) else {
                return;
            };
            if tx
                .execute(
                    "INSERT OR REPLACE INTO songs(id,folder,row) VALUES(?,?,?)",
                    params![loc.id, loc.folder.to_str(), bytes],
                )
                .is_err()
            {
                return;
            }
        }
        for id in removed {
            if tx.execute("DELETE FROM songs WHERE id=?1", [id]).is_err() {
                return;
            }
        }
        if let Some((folder, stamp)) = done
            && tx
                .execute(
                    "INSERT OR REPLACE INTO folders(folder,stamp) VALUES(?,?)",
                    params![folder.to_str(), stamp],
                )
                .is_err()
        {
            return;
        }
        let _ = tx.commit();
    }
}

impl LibraryEngine {
    pub(super) async fn restore_scan(&mut self, ctx: &Ctx) {
        let mut missing = self.folders.keys().cloned().collect::<Vec<_>>();
        if !cfg!(target_os = "android") {
            let dir = ctx.data_dir().to_owned();
            let folders = missing.clone();
            if let Ok(Some((cache, loaded))) = tokio::task::spawn_blocking(move || {
                let cache = Cache::open(dir).ok()?;
                let mut loaded = Vec::new();
                for folder in folders {
                    if let Some((stamp, rows)) = cache.read(&folder) {
                        loaded.push((folder, stamp, rows));
                    } else {
                        cache.forget(&folder);
                    }
                }
                Some((cache, loaded))
            })
            .await
            {
                self.scan_cache = cache;
                for (folder, stamp, rows) in loaded {
                    missing.retain(|f| f != &folder);
                    self.last_scan = Some(self.last_scan.unwrap_or_default().max(stamp));
                    data::storage::register(&folder);
                    let root = folder.clone();
                    let refresh = tokio::task::spawn_blocking(move || {
                        let mut rows = rows;
                        refresh_edits(&root, stamp, &mut rows);
                        rows
                    });
                    // A sleeping share must not hold up offline startup.
                    let rows =
                        match tokio::time::timeout(std::time::Duration::from_millis(200), refresh)
                            .await
                        {
                            Ok(Ok(rows)) => rows,
                            _ => match self.scan_cache.read(&folder) {
                                Some((_, rows)) => rows,
                                None => {
                                    missing.push(folder);
                                    continue;
                                }
                            },
                        };
                    for (mut track, loc) in rows {
                        analysis::reconcile_loaded(&mut track.preparation);
                        self.overrides.overlay(&loc.id, &mut track);
                        if self.book_roots.excludes(&loc, &track) {
                            self.books.insert(loc.id.clone(), (track, loc));
                        } else {
                            self.index.insert(track, loc);
                        }
                    }
                }
            }
        }
        if !missing.is_empty() {
            self.enqueue(missing, ctx);
        }
    }

    pub(super) fn cache_track(&self, i: usize) {
        self.scan_cache.update(
            std::iter::once((&self.index.library.tracks[i], &self.index.locations[i])),
            &[],
            None,
        );
    }
}
