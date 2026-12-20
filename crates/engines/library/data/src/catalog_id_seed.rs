//! Insert-only canonical preparation seeding. One catalog/index replacement per
//! batch; legacy rows and all existing shard snapshots remain untouched.
use crate::song_registry::PreparationRecord;
use crate::{catalog_shards, coordination};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
struct Chunk {
    id: i64,
    name: String,
    file: PathBuf,
    db: Connection,
    count: usize,
}
struct Batch {
    work: tempfile::TempDir,
    index_file: PathBuf,
    index: Connection,
    sharded: bool,
    existing: BTreeMap<i64, PathBuf>,
    chunk: Option<Chunk>,
    snapshots: Vec<(PathBuf, PathBuf)>,
    next_id: i64,
    inserted: usize,
}
impl Batch {
    // Caller holds publication while copying index and existing ID shards.
    fn copy(root: &Path) -> Result<Self, String> {
        let work = tempfile::tempdir().map_err(error)?;
        let index_file = work.path().join("index.ampdb");
        drop(super::open_read(root)?);
        fs::copy(super::path(root), &index_file).map_err(error)?;
        let index = Connection::open(&index_file).map_err(error)?;
        let version: i64 = index
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(error)?;
        let sharded = match version {
            1 => false,
            2 => true,
            _ => return Err("Unsupported catalog version".into()),
        };
        let mut existing = BTreeMap::new();
        let mut next_id = 0;
        if sharded {
            let mut query=index.prepare("SELECT DISTINCT s.id,s.file FROM shards s JOIN locations l ON s.id=l.shard WHERE l.key LIKE 'tracks/song-id/%'").map_err(error)?;
            for row in query
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(error)?
            {
                let (id, name) = row.map_err(error)?;
                let source = catalog_shards::snapshot(root, &name)?;
                drop(catalog_shards::read_db(&source)?);
                let local = work.path().join(format!("existing-{id}.ampdb"));
                fs::copy(source, &local).map_err(error)?;
                existing.insert(id, local);
            }
            next_id = index
                .query_row("SELECT COALESCE(MAX(id),0) FROM shards", [], |r| r.get(0))
                .map_err(error)?;
        }
        index
            .execute_batch("PRAGMA synchronous=FULL; BEGIN;")
            .map_err(error)?;
        Ok(Self {
            work,
            index_file,
            index,
            sharded,
            existing,
            chunk: None,
            snapshots: Vec::new(),
            next_id,
            inserted: 0,
        })
    }
    fn existing_value(&self, key: &str) -> Result<Option<String>, String> {
        if !self.sharded {
            return self
                .index
                .query_row("SELECT document FROM records WHERE key=?1", [key], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(error);
        }
        let id: Option<i64> = self
            .index
            .query_row("SELECT shard FROM locations WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(error)?;
        let Some(id) = id else { return Ok(None) };
        let file = self
            .existing
            .get(&id)
            .ok_or("Registered catalog location has no copied shard")?;
        let db = catalog_shards::read_db(file)?;
        // An indexed but absent record is damaged data, not an insertion slot.
        db.query_row("SELECT document FROM records WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .map(Some)
        .map_err(error)
    }
    fn flush(&mut self, root: &Path) -> Result<(), String> {
        if let Some(chunk) = self.chunk.take() {
            chunk.db.execute_batch("COMMIT;").map_err(error)?;
            chunk.db.close().map_err(|(_, e)| error(e))?;
            self.index
                .execute(
                    "INSERT INTO shards(id,file,count) VALUES(?1,?2,?3)",
                    params![chunk.id, chunk.name, chunk.count as i64],
                )
                .map_err(error)?;
            self.snapshots
                .push((chunk.file, catalog_shards::snapshot(root, &chunk.name)?));
        }
        Ok(())
    }
    fn insert(&mut self, root: &Path, record: PreparationRecord) -> Result<(), String> {
        let key = format!("tracks/song-id/{}.json", record.song_id());
        if let Some(existing) = self.existing_value(&key)? {
            let existing: serde_json::Value = serde_json::from_str(&existing).map_err(error)?;
            if existing != *record.value() {
                return Err(format!(
                    "Existing ID preparation differs; review before initializing {}",
                    record.song_id()
                ));
            }
            return Ok(());
        }
        let value = serde_json::to_string(record.value()).map_err(error)?;
        if !self.sharded {
            self.index
                .execute(
                    "INSERT INTO records(key,document) VALUES(?1,?2)",
                    params![key, value],
                )
                .map_err(error)?;
        } else {
            if self
                .chunk
                .as_ref()
                .is_some_and(|chunk| chunk.count as i64 == catalog_shards::LIMIT)
            {
                self.flush(root)?;
            }
            if self.chunk.is_none() {
                self.next_id = self
                    .next_id
                    .checked_add(1)
                    .ok_or("Catalog shard ID overflow")?;
                let name = format!("songs-{:06}-{}.ampdb", self.next_id, coordination::token());
                let file = self.work.path().join(&name);
                let db = catalog_shards::records(&file)?;
                db.execute_batch("BEGIN;").map_err(error)?;
                self.chunk = Some(Chunk {
                    id: self.next_id,
                    name,
                    file,
                    db,
                    count: 0,
                });
            }
            let chunk = self
                .chunk
                .as_mut()
                .ok_or("Missing prepared catalog shard")?;
            chunk
                .db
                .execute(
                    "INSERT INTO records(key,document) VALUES(?1,?2)",
                    params![key, value],
                )
                .map_err(error)?;
            self.index
                .execute(
                    "INSERT INTO locations(key,shard) VALUES(?1,?2)",
                    params![key, chunk.id],
                )
                .map_err(error)?;
            chunk.count += 1;
        }
        self.inserted += 1;
        Ok(())
    }
}
/// Records are sealed outputs of a verified migration plan, in canonical-ID
/// order. Verification callbacks run outside publication locks so they may read
/// current preparation. They must not try to acquire the migration lock again.
pub(crate) fn initialize(
    root: &Path,
    records: impl IntoIterator<Item = Result<PreparationRecord, String>>,
    verify: impl FnMut() -> Result<(), String>,
    progress: impl FnMut(usize) -> Result<(), String>,
) -> Result<usize, String> {
    let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    initialize_locked(root, records, verify, progress)
}
/// Caller holds the root metadata migration lock across backup and activation.
pub(crate) fn initialize_locked(
    root: &Path,
    records: impl IntoIterator<Item = Result<PreparationRecord, String>>,
    mut verify: impl FnMut() -> Result<(), String>,
    mut progress: impl FnMut(usize) -> Result<(), String>,
) -> Result<usize, String> {
    verify()?;
    let publication = coordination::Lock::acquire(&root.join("ampdj/catalog-publication"))?;
    let mut batch = Batch::copy(root)?;
    let original = crate::preparation::fingerprint(&super::path(root))?;
    drop(publication);
    progress(0)?;
    let mut previous = String::new();
    for (i, record) in records.into_iter().enumerate() {
        let record = record?;
        if record.song_id() <= previous.as_str() {
            return Err("Initialization records must have unique sorted IDs".into());
        }
        previous = record.song_id().into();
        batch.insert(root, record)?;
        progress(i + 1)?;
    }
    batch.flush(root)?;
    batch.index.execute_batch("COMMIT;").map_err(error)?;
    batch.index.close().map_err(|(_, e)| error(e))?;
    // Unique, unreferenced snapshots are harmless if verification or publication
    // fails. Only the final index replacement makes the batch visible.
    if !batch.snapshots.is_empty() {
        coordination::directory(&root.join("ampdj/catalogs"))?;
    }
    for (local, target) in &batch.snapshots {
        catalog_shards::publish(local, target)?;
    }
    verify()?;
    let _publication = coordination::Lock::acquire(&root.join("ampdj/catalog-publication"))?;
    if crate::preparation::fingerprint(&super::path(root))? != original {
        return Err("Catalog changed during initialization; existing data retained".into());
    }
    if batch.inserted > 0 {
        catalog_shards::publish(&batch.index_file, &super::path(root))?;
        crate::library_commits::committed(&super::path(root));
    }
    Ok(batch.inserted)
}
#[cfg(test)]
#[path = "catalog_id_seed_tests.rs"]
mod tests;
