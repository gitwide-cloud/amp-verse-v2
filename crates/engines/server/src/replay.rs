//! Only completed playback copies are eligible for disconnected replay.
//! Deliberate downloads live in Library, outside this eviction pool.
use super::*;
use rusqlite::{Connection, OptionalExtension, params};

fn open(dir: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(dir.join("replay.sqlite3"))?;
    db.busy_timeout(std::time::Duration::from_millis(50))?;
    db.execute_batch("PRAGMA foreign_keys=ON;
    CREATE TABLE IF NOT EXISTS tracks(id INTEGER PRIMARY KEY,scope TEXT NOT NULL,song TEXT NOT NULL,variant TEXT NOT NULL,size INTEGER NOT NULL,got INTEGER NOT NULL,seen INTEGER NOT NULL,UNIQUE(scope,song));
    CREATE TABLE IF NOT EXISTS labels(track INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,title TEXT NOT NULL,artist TEXT);
    CREATE TABLE IF NOT EXISTS parts(track INTEGER REFERENCES tracks(id) ON DELETE CASCADE,pos INTEGER,data BLOB NOT NULL,PRIMARY KEY(track,pos));")?;
    Ok(db)
}

pub(super) fn clear(dir: &Path) -> rusqlite::Result<()> {
    if dir.join("replay.sqlite3").exists() {
        open(dir)?.execute("DELETE FROM tracks", [])?;
    }
    Ok(())
}

fn store(
    db: &mut Connection,
    scope: &str,
    song: &str,
    reply: &Value,
    limit: u64,
) -> rusqlite::Result<()> {
    let (Some(pos), Some(size), Some(variant), Some(encoded)) = (
        reply["offset"].as_u64(),
        reply["length"].as_u64(),
        reply["variant"].as_str(),
        reply["data"].as_str(),
    ) else {
        return Ok(());
    };
    if size > limit || size == 0 || pos >= size || variant.len() > 128 || encoded.len() > 350_000 {
        return Ok(());
    }
    let Ok(bytes) = STANDARD.decode(encoded) else {
        return Ok(());
    };
    let n = bytes.len() as u64;
    if n == 0 || n > 262144 || n > size - pos {
        return Ok(());
    }
    let tx = db.transaction()?;
    if pos == 0 {
        tx.execute("INSERT INTO tracks(scope,song,variant,size,got,seen) VALUES(?1,?2,?3,?4,0,0)
        ON CONFLICT(scope,song) DO UPDATE SET variant=excluded.variant,size=excluded.size,got=0 WHERE tracks.size<>excluded.size OR tracks.variant<>excluded.variant OR tracks.got<tracks.size",params![scope,song,variant,size])?;
        tx.execute("DELETE FROM parts WHERE track IN (SELECT id FROM tracks WHERE scope=?1 AND song=?2 AND got=0)",params![scope,song])?;
    }
    if pos == 0 {
        tx.execute(
            "DELETE FROM labels WHERE track IN (SELECT id FROM tracks WHERE scope=?1 AND song=?2)",
            params![scope, song],
        )?;
        if let Some(title) = reply["track"]["title"].as_str().filter(|s| s.len() <= 4096) {
            let artist = reply["track"]["artist"]
                .as_str()
                .filter(|s| s.len() <= 4096);
            tx.execute(
                "INSERT INTO labels SELECT id,?3,?4 FROM tracks WHERE scope=?1 AND song=?2",
                params![scope, song, title, artist],
            )?;
        }
    }
    let id:Option<i64>=tx.query_row("UPDATE tracks SET got=got+?1,seen=(SELECT max(seen)+1 FROM tracks) WHERE scope=?2 AND song=?3 AND variant=?4 AND size=?5 AND got=?6 RETURNING id",params![n,scope,song,variant,size,pos],|r|r.get(0)).optional()?;
    if let Some(id) = id {
        tx.execute(
            "INSERT INTO parts VALUES(?1,?2,?3)",
            params![id, pos, bytes],
        )?;
        let mut total: u64 = tx.query_row("SELECT sum(got) FROM tracks", [], |r| r.get(0))?;
        while total > limit {
            let removed:u64=tx.query_row("DELETE FROM tracks WHERE id=(SELECT id FROM tracks ORDER BY seen,id LIMIT 1) RETURNING got",[],|r|r.get(0))?;
            total -= removed;
        }
    } else if pos == 0 {
        tx.execute(
            "UPDATE tracks SET seen=(SELECT max(seen)+1 FROM tracks) WHERE scope=?1 AND song=?2",
            params![scope, song],
        )?;
    }
    tx.commit()
}

fn read(db: &Connection, scope: &str, song: &str, p: &Value) -> Option<Value> {
    let pos = p["offset"].as_u64()?;
    let (id, variant, size): (i64, String, u64) = db
        .query_row(
            "SELECT id,variant,size FROM tracks WHERE scope=?1 AND song=?2 AND size=got",
            params![scope, song],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok()?;
    if pos >= size
        || (!p["variant"].is_null() && p["variant"] != variant)
        || (p["require_opus"] == true && !variant.starts_with("opus-"))
        || (p["low_bandwidth"] == false && variant != "original")
    {
        return None;
    }
    let end = pos + (size - pos).min(p["bytes"].as_u64().unwrap_or(262144).clamp(16384, 262144));
    let mut data = Vec::with_capacity((end - pos) as usize);
    let mut q = db
        .prepare("SELECT pos,data FROM parts WHERE track=?1 AND pos BETWEEN ?2 AND ?3 ORDER BY pos")
        .ok()?;
    let mut rows = q.query(params![id, pos.saturating_sub(262144), end]).ok()?;
    while pos + (data.len() as u64) < end {
        let row = rows.next().ok()??;
        let at: u64 = row.get(0).ok()?;
        let part: Vec<u8> = row.get(1).ok()?;
        let start = (pos + data.len() as u64).checked_sub(at)?;
        if start < part.len() as u64 {
            data.extend_from_slice(&part[start as usize..part.len().min((end - at) as usize)]);
        }
    }
    db.execute(
        "UPDATE tracks SET seen=(SELECT max(seen)+1 FROM tracks) WHERE id=?1",
        [id],
    )
    .ok()?;
    let mut reply =
        json!({"length":size,"offset":pos,"variant":variant,"data":STANDARD.encode(data)});
    if pos == 0
        && let Ok(label) = db.query_row(
            "SELECT title,artist FROM labels WHERE track=?1",
            [id],
            |r| Ok(json!({"title":r.get::<_,String>(0)?,"artist":r.get::<_,Option<String>>(1)?})),
        )
    {
        reply["track"] = label;
    }
    Some(reply)
}

pub(super) fn finish(ctx: &Ctx, scope: &str, p: &Value, result: Result<Value>) -> Result<Value> {
    let Some(song) = p["id"].as_str() else {
        return result;
    };
    if p["playback"] != true {
        return result;
    }
    let Ok(mut db) = open(&ctx.data_dir()) else {
        return result;
    };
    match &result {
        Ok(reply) => {
            let default = if cfg!(target_os = "android") {
                1_u64 << 30
            } else {
                2_u64 << 30
            };
            let limit = ctx.settings().get()["cache_limit"]
                .as_u64()
                .unwrap_or(default)
                .min(64_u64 << 30);
            let _ = store(&mut db, scope, song, reply, limit);
        }
        Err(e) if transport::disconnected(e) => {
            if let Some(reply) = read(&db, scope, song, p) {
                return Ok(reply);
            }
        }
        Err(e) if matches!(e.code, ErrorCode::Denied | ErrorCode::NotFound) => {
            let _ = db.execute(
                "DELETE FROM tracks WHERE scope=?1 AND song=?2",
                params![scope, song],
            );
        }
        _ => {}
    }
    result
}

#[test]
fn denial_prevents_disconnected_replay() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(amp_engine_sdk::FakeCore::default());
    let ctx = core.ctx("server".parse().unwrap(), dir.path().to_owned());
    let p = json!({"id":"x","offset":0,"playback":true});
    let reply = json!({"length":3,"variant":"original","offset":0,"track":{"title":"First","artist":"Artist"},"data":STANDARD.encode(b"abc")});
    let offline = || {
        Err(ApiError::new(
            ErrorCode::Failed,
            "The secure server connection failed.",
        ))
    };
    finish(&ctx, "dad", &p, Ok(reply.clone())).unwrap();
    assert_eq!(finish(&ctx, "dad", &p, offline()).unwrap(), reply);
    assert!(finish(&ctx, "dad", &p, Err(denied())).is_err());
    assert!(finish(&ctx, "dad", &p, offline()).is_err());
}

#[test]
fn replay_is_complete_scoped_seekable_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(dir.path()).unwrap();
    let chunk = |offset, bytes: &str| json!({"variant":"original","offset":offset,"length":6,"data":STANDARD.encode(bytes)});
    let req = json!({"offset":1});
    store(&mut db, "dad", "a", &chunk(0, "abc"), 12).unwrap();
    assert!(read(&db, "dad", "a", &req).is_none());
    store(&mut db, "dad", "a", &chunk(3, "def"), 12).unwrap();
    drop(db);
    let mut db = open(dir.path()).unwrap();
    store(&mut db, "dad", "b", &chunk(0, "abcdef"), 12).unwrap();
    assert!(read(&db, "dad", "a", &json!({"offset":0,"require_opus":true})).is_none());
    assert!(read(&db, "child", "a", &req).is_none());
    assert_eq!(
        read(&db, "dad", "a", &req).unwrap()["data"],
        STANDARD.encode("bcdef")
    );
    store(&mut db, "dad", "c", &chunk(0, "abcdef"), 12).unwrap();
    assert!(read(&db, "dad", "b", &req).is_none());
    assert!(read(&db, "dad", "a", &req).is_some());
    clear(dir.path()).unwrap();
    assert!(read(&db, "dad", "a", &req).is_none());
}
