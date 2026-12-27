//! Local metadata snapshot. A folder becomes reusable only after a complete scan.
use super::*;
use rusqlite::{Connection, params};
use std::sync::Mutex;

#[derive(Default)]
pub(super) struct Cache(Option<Mutex<Connection>>);
type Row = (data::Track, Location);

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
                    for (mut track, loc) in rows {
                        analysis::reconcile_loaded(&mut track.preparation);
                        self.overrides.overlay(&loc.id, &mut track);
                        if self.book_roots.covers(&loc) {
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
