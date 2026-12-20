//! Immutable 500-song snapshots, selected by one atomically published index.
//! Single-record callers hold catalog-publication; full scans copy each shard under it.
//! A crash before index publication leaves only
//! an unreferenced snapshot; readers continue seeing the previous complete revision.
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    fs,
    path::{Path, PathBuf},
};
pub(super) const LIMIT: i64 = 500;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub(super) fn read_db(file: &Path) -> Result<Connection, String> {
    if fs::symlink_metadata(file)
        .map_err(err)?
        .file_type()
        .is_symlink()
    {
        return Err("Catalog snapshot cannot be a symbolic link".into());
    }
    Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)
}
pub fn active(root: &Path) -> Result<bool, String> {
    let db = read_db(&super::catalog_db::path(root))?;
    let v: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(err)?;
    match v {
        1 => Ok(false),
        2 => Ok(true),
        _ => Err("Unsupported catalog version".into()),
    }
}
pub(super) fn snapshot(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !name.starts_with("songs-")
        || !name.ends_with(".ampdb")
        || Path::new(name).components().count() != 1
    {
        return Err("Invalid song snapshot location".into());
    }
    Ok(root.join("ampdj/catalogs").join(name))
}
pub(super) fn publish(local: &Path, target: &Path) -> Result<(), String> {
    let db = read_db(local)?;
    let check: String = db
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(err)?;
    if check != "ok" {
        return Err("Catalog snapshot integrity failure".into());
    }
    drop(db);
    fs::create_dir_all(target.parent().ok_or("Catalog folder missing")?).map_err(err)?;
    let pending = target.with_extension(format!("{}.pending", crate::coordination::token()));
    let result = (|| {
        fs::copy(local, &pending).map_err(err)?;
        fs::OpenOptions::new()
            .write(true)
            .open(&pending)
            .and_then(|f| f.sync_all())
            .map_err(err)?;
        super::catalog_db::replace_snapshot(&pending, target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}
pub(super) fn records(file: &Path) -> Result<Connection, String> {
    let db = Connection::open(file).map_err(err)?;
    db.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS records(key TEXT PRIMARY KEY,document TEXT NOT NULL); PRAGMA user_version=1;").map_err(err)?;
    Ok(db)
}
/// A one-time bounded streaming conversion. The full original is retained for recovery.
pub fn migrate(root: &Path, force: bool) -> Result<(), String> {
    if active(root)? {
        return Ok(());
    }
    let source = read_db(&super::catalog_db::path(root))?;
    let n: i64 = source
        .query_row(
            "SELECT COUNT(*) FROM records WHERE key LIKE 'tracks/%'",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    if !force && n < LIMIT {
        return Ok(());
    }
    let work = tempfile::tempdir().map_err(err)?;
    let index_file = work.path().join("index.ampdb");
    let index = records(&index_file)?;
    index.execute_batch("CREATE TABLE locations(key TEXT PRIMARY KEY,shard INTEGER NOT NULL); CREATE TABLE shards(id INTEGER PRIMARY KEY,file TEXT NOT NULL,count INTEGER NOT NULL); PRAGMA user_version=2; BEGIN;").map_err(err)?;
    index
        .execute_batch(crate::analysis_queue::SCHEMA)
        .map_err(err)?;
    let has_queue: bool = source
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='analysis_jobs')",
            [],
            |row| row.get(0),
        )
        .map_err(err)?;
    if has_queue {
        let mut jobs = source
            .prepare("SELECT seq,path,stamp,state,token,error,attempts,expires,device FROM analysis_jobs ORDER BY seq")
            .map_err(err)?;
        let mut rows = jobs.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            // Preserve the live queue exactly, including claim ownership and FIFO
            // sequence. Inferred completed records only fill absent entries below.
            index.execute(
                "INSERT INTO analysis_jobs(seq,path,stamp,state,token,error,attempts,expires,device) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![row.get::<_, i64>(0).map_err(err)?, row.get::<_, String>(1).map_err(err)?,
                    row.get::<_, String>(2).map_err(err)?, row.get::<_, String>(3).map_err(err)?,
                    row.get::<_, Option<String>>(4).map_err(err)?, row.get::<_, Option<String>>(5).map_err(err)?,
                    row.get::<_, i64>(6).map_err(err)?, row.get::<_, i64>(7).map_err(err)?,
                    row.get::<_, String>(8).map_err(err)?],
            ).map_err(err)?;
        }
    }
    let mut q = source
        .prepare("SELECT key,document FROM records ORDER BY key")
        .map_err(err)?;
    let mut shard: Option<Connection> = None;
    let mut id = 0;
    let mut count = 0;
    let mut shard_file = PathBuf::new();
    let mut shard_name = String::new();
    let flush = |db: Option<Connection>,
                 id: i64,
                 count: i64,
                 file: &Path,
                 name: &str|
     -> Result<(), String> {
        if let Some(db) = db {
            db.execute_batch("COMMIT").map_err(err)?;
            db.close().map_err(|(_, e)| err(e))?;
            publish(file, &snapshot(root, name)?)?;
            index
                .execute(
                    "INSERT INTO shards VALUES(?1,?2,?3)",
                    params![id, name, count],
                )
                .map_err(err)?;
        }
        Ok(())
    };
    for row in q
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(err)?
    {
        let (key, document) = row.map_err(err)?;
        if key.starts_with("tracks/") {
            let cached: serde_json::Value = serde_json::from_str(&document).map_err(err)?;
            let prepared: crate::Preparation =
                serde_json::from_value(cached.clone()).map_err(err)?;
            if crate::media_kind::is_music(
                Path::new(key.strip_prefix("tracks/").unwrap_or(&key)),
                &prepared,
            ) && cached["analysis"].is_object()
                && cached["source_sha256"].is_string()
                && let Some(size) = cached["analysis_source_stat"]["size"].as_u64()
                && let Some(modified) = cached["analysis_source_stat"]["modified_ns"].as_str()
                && let Some(path) = key
                    .strip_prefix("tracks/")
                    .and_then(|p| p.strip_suffix(".json"))
            {
                index
                    .execute(
                        "INSERT OR IGNORE INTO analysis_jobs(path,stamp,state) VALUES(?1,?2,'done')",
                        params![path, format!("{size}:{modified}")],
                    )
                    .map_err(err)?;
            }
            if shard.is_none() || count == LIMIT {
                flush(shard.take(), id, count, &shard_file, &shard_name)?;
                id += 1;
                count = 0;
                shard_name = format!("songs-{id:06}-{}.ampdb", crate::coordination::token());
                shard_file = work.path().join(&shard_name);
                let db = records(&shard_file)?;
                db.execute_batch("BEGIN").map_err(err)?;
                shard = Some(db);
            }
            shard
                .as_ref()
                .unwrap()
                .execute("INSERT INTO records VALUES(?1,?2)", params![key, document])
                .map_err(err)?;
            index
                .execute("INSERT INTO locations VALUES(?1,?2)", params![key, id])
                .map_err(err)?;
            count += 1;
        } else {
            index
                .execute("INSERT INTO records VALUES(?1,?2)", params![key, document])
                .map_err(err)?;
        }
    }
    drop(q);
    drop(source);
    flush(shard.take(), id, count, &shard_file, &shard_name)?;
    index.execute_batch("COMMIT").map_err(err)?;
    index.close().map_err(|(_, e)| err(e))?;
    let backup = root.join(format!(
        "ampdj/catalog-before-shards-{}.ampdb",
        crate::coordination::token()
    ));
    fs::copy(super::catalog_db::path(root), &backup).map_err(err)?;
    fs::OpenOptions::new()
        .write(true)
        .open(&backup)
        .and_then(|f| f.sync_all())
        .map_err(err)?;
    publish(&index_file, &super::catalog_db::path(root))
}
pub fn read(root: &Path, key: &str) -> Result<Option<Vec<u8>>, String> {
    let index = read_db(&super::catalog_db::path(root))?;
    let db = if key.starts_with("tracks/") {
        let file:Option<String>=index.query_row("SELECT shards.file FROM locations JOIN shards ON locations.shard=shards.id WHERE locations.key=?1",[key],|r|r.get(0)).optional().map_err(err)?;
        let Some(file) = file else { return Ok(None) };
        read_db(&snapshot(root, &file)?)?
    } else {
        index
    };
    db.query_row("SELECT document FROM records WHERE key=?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .map(|v| v.map(String::into_bytes))
    .map_err(err)
}
pub fn write(
    root: &Path,
    key: &str,
    value: &str,
    verify: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let work = tempfile::tempdir().map_err(err)?;
    let local = work.path().join("index.ampdb");
    fs::copy(super::catalog_db::path(root), &local).map_err(err)?;
    let index = Connection::open(&local).map_err(err)?;
    let mut retired = None;
    if key.starts_with("tracks/") {
        let known: Option<i64> = index
            .query_row("SELECT shard FROM locations WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)?;
        let id = if let Some(id) = known {
            id
        } else {
            index
                .query_row(
                    "SELECT id FROM shards WHERE count<500 ORDER BY id DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?
                .unwrap_or(
                    index
                        .query_row("SELECT COALESCE(MAX(id),0)+1 FROM shards", [], |r| r.get(0))
                        .map_err(err)?,
                )
        };
        let old: Option<String> = index
            .query_row("SELECT file FROM shards WHERE id=?1", [id], |r| r.get(0))
            .optional()
            .map_err(err)?;
        let name = format!("songs-{id:06}-{}.ampdb", crate::coordination::token());
        let song_file = work.path().join(&name);
        if let Some(old) = old {
            let path = snapshot(root, &old)?;
            fs::copy(&path, &song_file).map_err(err)?;
            retired = Some(path);
        }
        let songs = records(&song_file)?;
        songs.execute("INSERT INTO records VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET document=excluded.document",params![key,value]).map_err(err)?;
        let count: i64 = songs
            .query_row("SELECT COUNT(*) FROM records", [], |r| r.get(0))
            .map_err(err)?;
        if count > LIMIT {
            return Err("Song catalog capacity exceeded".into());
        }
        songs.close().map_err(|(_, e)| err(e))?;
        index.execute("INSERT INTO locations VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET shard=excluded.shard",params![key,id]).map_err(err)?;
        index.execute("INSERT INTO shards VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET file=excluded.file,count=excluded.count",params![id,name,count]).map_err(err)?;
        verify()?;
        publish(&song_file, &snapshot(root, &name)?)?;
    } else {
        index.execute("INSERT INTO records VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET document=excluded.document",params![key,value]).map_err(err)?;
        verify()?;
    }
    index.close().map_err(|(_, e)| err(e))?;
    publish(&local, &super::catalog_db::path(root))?;
    if let Some(path) = retired {
        let _ = fs::remove_file(path);
    }
    Ok(())
}
/// Copy only the current shard while holding publication. Decoding the local
/// snapshot never keeps a NAS connection or publication lock alive.
fn copy_current_shard(root: &Path, id: i64, target: &Path) -> Result<bool, String> {
    let _guard = crate::coordination::Lock::acquire(&root.join("ampdj/catalog-publication"))?;
    let index = read_db(&super::catalog_db::path(root))?;
    let name: Option<String> = index
        .query_row("SELECT file FROM shards WHERE id=?1", [id], |r| r.get(0))
        .optional()
        .map_err(err)?;
    let Some(name) = name else { return Ok(false) };
    let source = snapshot(root, &name)?;
    // Apply the same symlink rejection as every other catalog reader.
    drop(read_db(&source)?);
    fs::copy(source, target).map_err(err)?;
    Ok(true)
}
pub fn preparations(
    root: &Path,
) -> Result<std::collections::BTreeMap<String, crate::Preparation>, String> {
    preparations_with_snapshot(root, |_| {})
}
fn preparations_with_snapshot(
    root: &Path,
    mut copied: impl FnMut(i64),
) -> Result<std::collections::BTreeMap<String, crate::Preparation>, String> {
    let ids = {
        let _guard = crate::coordination::Lock::acquire(&root.join("ampdj/catalog-publication"))?;
        let index = read_db(&super::catalog_db::path(root))?;
        let mut query = index
            .prepare("SELECT id FROM shards ORDER BY id")
            .map_err(err)?;
        query
            .query_map([], |r| r.get::<_, i64>(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?
    };
    let mut result = std::collections::BTreeMap::new();
    let work = tempfile::tempdir().map_err(err)?;
    let local = work.path().join("songs.ampdb");
    for id in ids {
        if !copy_current_shard(root, id, &local)? {
            continue;
        }
        copied(id);
        let db = read_db(&local)?;
        let mut q = db
            .prepare("SELECT key,document FROM records")
            .map_err(err)?;
        for row in q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(err)?
        {
            let (key, text) = row.map_err(err)?;
            let p: crate::Preparation = serde_json::from_str(&text).map_err(err)?;
            p.validate()?;
            result.insert(key, p);
        }
        // Connections close here before overwriting the one bounded local copy.
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversion_preserves_queue_history_order_and_running_claim() {
        let root = tempfile::tempdir().unwrap();
        crate::storage::register(root.path());
        fs::create_dir(root.path().join("ampdj")).unwrap();
        let db = records(&crate::catalog_db::path(root.path())).unwrap();
        db.execute_batch(crate::analysis_queue::SCHEMA).unwrap();
        for (seq, path, state, token, error, attempts, expires, device) in [
            (3, "pending.mp3", "pending", None, None, 0, 0, ""),
            (
                8,
                "running.mp3",
                "running",
                Some("claim"),
                None,
                2,
                90000,
                "peer",
            ),
            (
                13,
                "failed.mp3",
                "failed",
                None,
                Some("decode failed"),
                4,
                0,
                "peer",
            ),
            (21, "done.mp3", "done", None, None, 1, 0, "peer"),
        ] {
            db.execute("INSERT INTO analysis_jobs(seq,path,stamp,state,token,error,attempts,expires,device) VALUES(?1,?2,'5:1234',?3,?4,?5,?6,?7,?8)",
                params![seq,path,state,token,error,attempts,expires,device]).unwrap();
        }
        let prepared = serde_json::json!({"cue_in":0.,
            "analysis":{"engine":crate::engine_api::ENGINE_ID,"duration":10.,"tempo_confidence":0.8,"key_confidence":0.8,"reviewed":false},
            "source_sha256":"a".repeat(64),"analysis_source_stat":{"size":5,"modified_ns":"1234"}}).to_string();
        // Completed metadata must not replace an existing running claim.
        for path in ["running.mp3", "completed.mp3"] {
            db.execute(
                "INSERT INTO records VALUES(?1,?2)",
                params![format!("tracks/{path}.json"), prepared],
            )
            .unwrap();
        }
        let queue = |db: &Connection| {
            db.prepare("SELECT seq,path,stamp,state,token,error,attempts,expires,device FROM analysis_jobs ORDER BY seq").unwrap()
                .query_map([], |row| Ok((row.get::<_, i64>(0)?,row.get::<_, String>(1)?,row.get::<_, String>(2)?,row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,row.get::<_, Option<String>>(5)?,row.get::<_, i64>(6)?,row.get::<_, i64>(7)?,row.get::<_, String>(8)?)))
                .unwrap().collect::<Result<Vec<_>,_>>().unwrap()
        };
        let before = queue(&db);
        drop(db);
        let _guard =
            crate::coordination::Lock::acquire(&root.path().join("ampdj/catalog-publication"))
                .unwrap();
        migrate(root.path(), true).unwrap();
        let index = read_db(&crate::catalog_db::path(root.path())).unwrap();
        let after = queue(&index);
        assert_eq!(&after[..before.len()], before.as_slice());
        assert_eq!(after.len(), 5);
        assert_eq!(after[4].1, "completed.mp3");
        assert_eq!(after[4].3, "done");
        assert!(after[4].0 > 21);
    }

    #[test]
    fn failed_conversion_keeps_the_original_queue_and_catalog() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("ampdj")).unwrap();
        let file = crate::catalog_db::path(root.path());
        let db = records(&file).unwrap();
        db.execute_batch(crate::analysis_queue::SCHEMA).unwrap();
        db.execute(
            "INSERT INTO analysis_jobs(path,stamp,state) VALUES('pending.mp3','1:2','pending')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO records VALUES('tracks/incomplete.mp3.json','null')",
            [],
        )
        .unwrap();
        drop(db);
        let before = fs::read(&file).unwrap();
        let _guard =
            crate::coordination::Lock::acquire(&root.path().join("ampdj/catalog-publication"))
                .unwrap();
        assert!(migrate(root.path(), true).is_err());
        assert_eq!(fs::read(&file).unwrap(), before);
        assert!(!active(root.path()).unwrap());
        let original = read_db(&file).unwrap();
        assert_eq!(
            original
                .query_row(
                    "SELECT state FROM analysis_jobs WHERE path='pending.mp3'",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "pending"
        );
    }
    #[test]
    fn full_scan_releases_publication_and_reads_current_future_shards() {
        let root = tempfile::tempdir().unwrap();
        crate::storage::register(root.path());
        fs::create_dir(root.path().join("ampdj")).unwrap();
        let db = records(&crate::catalog_db::path(root.path())).unwrap();
        let original = serde_json::to_string(&crate::Preparation::default()).unwrap();
        db.execute_batch("BEGIN").unwrap();
        for i in 0..501 {
            db.execute(
                "INSERT INTO records VALUES(?1,?2)",
                params![format!("tracks/{i:04}.mp3.json"), original],
            )
            .unwrap();
        }
        db.execute_batch("COMMIT").unwrap();
        drop(db);
        {
            let _lock =
                crate::coordination::Lock::acquire(&root.path().join("ampdj/catalog-publication"))
                    .unwrap();
            migrate(root.path(), true).unwrap();
        }
        let updated = crate::Preparation {
            bpm: Some(131.),
            ..Default::default()
        };
        let updated_json = serde_json::to_string(&updated).unwrap();
        let scanned = preparations_with_snapshot(root.path(), |id| {
            if id != 1 {
                return;
            }
            // This would fail with a nested publication lock in the old full scan.
            let _lock =
                crate::coordination::Lock::acquire(&root.path().join("ampdj/catalog-publication"))
                    .unwrap();
            assert!(read(root.path(), "tracks/0000.mp3.json").unwrap().is_some());
            // Retire both the copied shard and a shard the scanner has not reached.
            write(
                root.path(),
                "tracks/0000.mp3.json",
                &updated_json,
                || Ok(()),
            )
            .unwrap();
            write(
                root.path(),
                "tracks/0500.mp3.json",
                &updated_json,
                || Ok(()),
            )
            .unwrap();
        })
        .unwrap();
        assert_eq!(scanned.len(), 501);
        assert_eq!(
            scanned["tracks/0000.mp3.json"].bpm, None,
            "copied snapshot is stable after retirement"
        );
        assert_eq!(
            scanned["tracks/0500.mp3.json"].bpm,
            Some(131.),
            "future shard uses the current index location"
        );
        assert_eq!(
            fs::read_dir(root.path().join("ampdj/catalogs"))
                .unwrap()
                .count(),
            2,
            "no NAS handles prevent retired snapshot cleanup"
        );
    }
    #[test]
    fn five_thousand_songs_roll_over_without_a_catalog_count_limit() {
        let root = tempfile::tempdir().unwrap();
        crate::storage::register(root.path());
        fs::create_dir(root.path().join("ampdj")).unwrap();
        let db = records(&crate::catalog_db::path(root.path())).unwrap();
        let prep = serde_json::to_string(&crate::Preparation::default()).unwrap();
        db.execute_batch("BEGIN").unwrap();
        for i in 0..5001 {
            db.execute(
                "INSERT INTO records VALUES(?1,?2)",
                params![format!("tracks/{i}.mp3.json"), prep],
            )
            .unwrap();
        }
        let mut seeded: serde_json::Value = serde_json::from_str(&prep).unwrap();
        seeded["analysis"] = serde_json::json!({"engine":crate::engine_api::ENGINE_ID,"duration":10.,"tempo_confidence":0.8,"key_confidence":0.8,"reviewed":false});
        seeded["source_sha256"] = serde_json::json!("a".repeat(64));
        seeded["analysis_source_stat"] = serde_json::json!({"size":5,"modified_ns":"1234"});
        db.execute(
            "UPDATE records SET document=?1 WHERE key='tracks/5000.mp3.json'",
            [seeded.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO records VALUES('smart-playlists.json','{}')",
            [],
        )
        .unwrap();
        db.execute_batch("COMMIT").unwrap();
        drop(db);
        let before = fs::read(crate::catalog_db::path(root.path())).unwrap();
        let _guard =
            crate::coordination::Lock::acquire(&root.path().join("ampdj/catalog-publication"))
                .unwrap();
        migrate(root.path(), true).unwrap();
        assert!(active(root.path()).unwrap());
        let index = read_db(&crate::catalog_db::path(root.path())).unwrap();
        let n: i64 = index
            .query_row("SELECT COUNT(*) FROM shards", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 11);
        assert_eq!(
            index
                .query_row(
                    "SELECT state FROM analysis_jobs WHERE path='5000.mp3'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "done"
        );
        let mut query = index.prepare("SELECT file,count FROM shards").unwrap();
        let shards: Vec<(String, i64)> = query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        drop(query);
        drop(index);
        for (name, count) in &shards {
            assert!(*count <= 500);
            let db = read_db(&snapshot(root.path(), name).unwrap()).unwrap();
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM records", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                *count
            );
        }
        drop(_guard);
        assert_eq!(preparations(root.path()).unwrap().len(), 5001);
        let backups: Vec<_> = fs::read_dir(root.path().join("ampdj"))
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("catalog-before-shards-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(backups[0].path()).unwrap(), before);
        assert_eq!(
            String::from_utf8(read(root.path(), "smart-playlists.json").unwrap().unwrap()).unwrap(),
            "{}"
        );
        let mut p = crate::Preparation {
            bpm: Some(123.),
            manual_override: true,
            ..Default::default()
        };
        p.manual_cues.push(crate::preparation::Cue {
            id: "manual-drop".into(),
            seconds: 3.,
            label: "Keep cue".into(),
            ..Default::default()
        });
        let _guard =
            crate::coordination::Lock::acquire(&root.path().join("ampdj/catalog-publication"))
                .unwrap();
        write(
            root.path(),
            "tracks/0.mp3.json",
            &serde_json::to_string(&p).unwrap(),
            || Ok(()),
        )
        .unwrap();
        let current = fs::read(crate::catalog_db::path(root.path())).unwrap();
        assert!(
            write(root.path(), "tracks/0.mp3.json", "{}", || Err(
                "lease expired".into()
            ))
            .is_err()
        );
        assert_eq!(
            fs::read(crate::catalog_db::path(root.path())).unwrap(),
            current
        );
        assert_eq!(
            serde_json::from_slice::<crate::Preparation>(
                &read(root.path(), "tracks/0.mp3.json").unwrap().unwrap()
            )
            .unwrap(),
            p
        );
        for (name, _) in shards.iter().skip(1) {
            assert!(
                snapshot(root.path(), name).unwrap().is_file(),
                "Unrelated snapshot replaced"
            );
        }
        write(root.path(), "tracks/new.mp3.json", &prep, || Ok(())).unwrap();
        drop(_guard);
        assert_eq!(preparations(root.path()).unwrap().len(), 5002);
    }
}
