use super::{ApiError, ErrorCode, Value};
use rusqlite::{Connection, params};
const MEMORY_TRACKS: usize = super::intro::LOOKAHEAD + 1;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};

fn storage(_: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Could not save offline DJ analysis on this device.",
    )
}

fn database(dir: &Path) -> Result<Connection, ApiError> {
    std::fs::create_dir_all(dir).map_err(storage)?;
    let db = Connection::open(dir.join("dj-offline.sqlite3")).map_err(storage)?;
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS pins(scope TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS tracks(
          scope TEXT REFERENCES pins(scope) ON DELETE CASCADE,
          song TEXT, revision TEXT, fields TEXT, PRIMARY KEY(scope,song));",
    )
    .map_err(storage)?;
    Ok(db)
}

pub(super) struct SourceCache {
    dir: PathBuf,
    pub(super) scope: String,
    pinned: bool,
    active: VecDeque<(String, String, Value)>,
}

impl SourceCache {
    pub(super) fn open(dir: &Path, scope: &str, offline: bool) -> Result<Self, ApiError> {
        let mut cache = Self {
            dir: dir.to_owned(),
            scope: scope.to_owned(),
            pinned: false,
            active: VecDeque::new(),
        };
        if offline {
            cache.set_offline(true)?;
        }
        Ok(cache)
    }
    pub(super) fn offline(&self) -> bool {
        self.pinned
    }
    pub(super) fn is_offline(dir: &Path, scope: &str) -> bool {
        dir.join("dj-offline.sqlite3").is_file()
            && database(dir).is_ok_and(|db| {
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pins WHERE scope=?1)",
                    [scope],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false)
            })
    }
    pub(super) fn get(&self, song: &str, revision: &str) -> Option<Value> {
        if let Some((_, _, data)) = self
            .active
            .iter()
            .find(|(id, rev, _)| id == song && rev == revision)
        {
            return Some(data.clone());
        }
        if !self.offline() {
            return None;
        }
        let raw: String = database(&self.dir)
            .ok()?
            .query_row(
                "SELECT fields FROM tracks WHERE scope=?1 AND song=?2 AND revision=?3",
                params![self.scope, song, revision],
                |r| r.get(0),
            )
            .ok()?;
        serde_json::from_str(&raw).ok()
    }
    fn save(
        &self,
        db: &Connection,
        song: &str,
        revision: &str,
        data: &Value,
    ) -> Result<(), ApiError> {
        db.execute(
            "INSERT OR REPLACE INTO tracks(scope,song,revision,fields) VALUES(?1,?2,?3,?4)",
            params![self.scope, song, revision, data.to_string()],
        )
        .map_err(storage)?;
        Ok(())
    }
    pub(super) fn put(&mut self, song: &str, revision: &str, data: &Value) -> Result<(), ApiError> {
        if self.offline() {
            self.save(&database(&self.dir)?, song, revision, data)?;
        }
        // Deck snapshots are independent of this short lookahead window.
        self.active.retain(|(id, _, _)| id != song);
        if self.active.len() >= MEMORY_TRACKS {
            self.active.pop_front();
        }
        self.active
            .push_back((song.into(), revision.into(), data.clone()));
        Ok(())
    }
    pub(super) fn unpin(dir: &Path, scope: &str) -> Result<(), ApiError> {
        if dir
            .join("dj-offline.sqlite3")
            .try_exists()
            .map_err(storage)?
        {
            database(dir)?
                .execute("DELETE FROM pins WHERE scope=?1", [scope])
                .map_err(storage)?;
        }
        Ok(())
    }
    pub(super) fn set_offline(&mut self, offline: bool) -> Result<(), ApiError> {
        if offline {
            if self.scope.is_empty() {
                return Err(super::bad());
            }
            let mut db = database(&self.dir)?;
            let tx = db.transaction().map_err(storage)?;
            tx.execute("INSERT OR IGNORE INTO pins VALUES(?1)", [&self.scope])
                .map_err(storage)?;
            for (song, rev, data) in &self.active {
                self.save(&tx, song, rev, data)?;
            }
            tx.commit().map_err(storage)?;
        } else {
            Self::unpin(&self.dir, &self.scope)?;
        }
        self.pinned = offline;
        Ok(())
    }
}

#[test]
fn pinning_large_sources_bounds_live_memory_but_preserves_disk_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = SourceCache::open(dir.path(), "scope", true).unwrap();
    let fields = serde_json::json!({"bars":[{"vocal_likely":true}]});
    for n in 0..MEMORY_TRACKS + 2 {
        cache.put(&n.to_string(), "revision", &fields).unwrap();
    }
    assert_eq!(cache.active.len(), MEMORY_TRACKS);
    assert_eq!(cache.get("0", "revision"), Some(fields));
    cache.set_offline(false).unwrap();
    assert!(cache.get("0", "revision").is_none());
}

#[test]
fn pins_keep_revisions_private_to_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let a = "dad:crate:1";
    let b = "dad:smart:1";
    let fields = serde_json::json!({"bpm":120});
    let mut live = SourceCache::open(root, a, false).unwrap();
    live.put("song", "one", &fields).unwrap();
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    assert!(
        SourceCache::open(root, a, false)
            .unwrap()
            .get("song", "one")
            .is_none()
    );
    live.set_offline(true).unwrap();
    assert!(SourceCache::is_offline(root, a));
    assert_eq!(
        SourceCache::open(root, a, true).unwrap().get("song", "one"),
        Some(fields.clone())
    );
    assert!(live.get("song", "two").is_none());
    let mut other = SourceCache::open(root, b, true).unwrap();
    assert!(other.get("song", "one").is_none());
    other.put("song", "one", &fields).unwrap();
    live.set_offline(false).unwrap();
    assert_eq!(live.get("song", "one"), Some(fields.clone()));
    assert!(!SourceCache::is_offline(root, a));
    assert!(
        SourceCache::open(root, a, true)
            .unwrap()
            .get("song", "one")
            .is_none()
    );
    assert_eq!(
        SourceCache::open(root, b, true).unwrap().get("song", "one"),
        Some(fields)
    );
}

pub(super) fn intro_order(
    dir: &Path,
    scope: &str,
    ids: &[String],
    style: usize,
) -> Option<Vec<usize>> {
    // Never delay song one behind a concurrent offline pin.
    let db = Connection::open_with_flags(
        dir.join("dj-offline.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.busy_timeout(std::time::Duration::ZERO).ok()?;
    let raw: String = db
        .query_row(
            "SELECT plans FROM intros WHERE scope=?1 AND songs=?2",
            params![scope, serde_json::to_string(ids).ok()?],
            |r| r.get(0),
        )
        .ok()?;
    let plans: [Vec<usize>; 3] = serde_json::from_str(&raw).ok()?;
    let order = plans.into_iter().nth(style)?;
    let mut indices = order.clone();
    indices.sort_unstable();
    indices.into_iter().eq(0..ids.len()).then_some(order)
}

pub(super) fn save_intros(
    dir: &Path,
    scope: &str,
    ids: &[String],
    plans: &[Vec<usize>],
) -> Result<(), ApiError> {
    let db = database(dir)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS intros(scope TEXT PRIMARY KEY, songs TEXT, plans TEXT)",
    )
    .map_err(storage)?;
    db.execute(
        "INSERT OR REPLACE INTO intros VALUES(?1,?2,?3)",
        params![
            scope,
            serde_json::to_string(ids).map_err(storage)?,
            serde_json::to_string(plans).map_err(storage)?
        ],
    )
    .map_err(storage)?;
    Ok(())
}
