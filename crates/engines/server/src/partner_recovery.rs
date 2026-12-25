//! One profile-local journal. No URLs, credentials, paths or raw request envelopes.
//! A journal entry is only a selection hint. The normal planner, current partner
//! grants and a fresh whole-file identity must succeed before reading a prefix.
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

const BLOCK: usize = 262144;
const MAX: u64 = 256 * 1024 * 1024;
fn db(ctx: &Ctx) -> Result<Connection> {
    let conn =
        Connection::open(ctx.data_dir().join("partner-recovery.sqlite3")).map_err(|_| failed())?;
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA auto_vacuum=FULL;
        CREATE TABLE IF NOT EXISTS tasks(
        id INTEGER PRIMARY KEY AUTOINCREMENT,peer TEXT UNIQUE NOT NULL,binding TEXT NOT NULL,
        selection TEXT NOT NULL,mirror INTEGER NOT NULL,paused INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS pieces(
        job INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,track TEXT NOT NULL,
        pos INTEGER NOT NULL,hash BLOB NOT NULL,data BLOB NOT NULL,PRIMARY KEY(job,pos));",
    )
    .map_err(|_| failed())?;
    Ok(conn)
}

fn binding(row: &Value, mirror: bool) -> String {
    let data = json!([
        row["local_id"],
        row["certificate"],
        if mirror {
            row["sync"].clone()
        } else {
            Value::Null
        }
    ]);
    format!("{:x}", Sha256::digest(data.to_string().as_bytes()))
}
pub(super) fn create(
    ctx: &Ctx,
    id: &str,
    scope: &Value,
    window: bool,
    mirror: bool,
    row: &Value,
) -> Result<u32> {
    let request = json!({"partner":id,"scope":scope,"schedule":if window {"window"}else{"now"}});
    let conn = db(ctx)?;
    conn.execute(
        "INSERT INTO tasks(peer,binding,selection,mirror) VALUES(?,?,?,?)",
        params![id, binding(row, mirror), request.to_string(), mirror],
    )
    .map_err(|_| failed())?;
    conn.last_insert_rowid().try_into().map_err(|_| failed())
}
pub(super) fn discard(ctx: &Ctx, job: u32) -> Result<()> {
    db(ctx)?
        .execute("DELETE FROM tasks WHERE id=?", [job])
        .map_err(|_| failed())?;
    Ok(())
}
pub(super) fn pause(ctx: &Ctx, job: u32, paused: bool) -> Result<()> {
    db(ctx)?
        .execute("UPDATE tasks SET paused=? WHERE id=?", params![paused, job])
        .map_err(|_| failed())?;
    Ok(())
}

pub(super) struct Saved {
    pub job: u32,
    pub request: Value,
    pub mirror: bool,
    pub paused: bool,
}

pub(super) fn recover(ctx: &Ctx) -> Result<Vec<Saved>> {
    if !ctx.data_dir().join("partner-recovery.sqlite3").exists() {
        return Ok(vec![]);
    }
    let conn = db(ctx)?;
    let mut stmt = conn
        .prepare("SELECT id,peer,binding,selection,mirror,paused FROM tasks ORDER BY id")
        .map_err(|_| failed())?;
    let records = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, u32>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })
        .map_err(|_| failed())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| failed())?;
    let cfg = ctx.settings().get();
    let mut jobs = vec![];
    for (job, peer, expected, text, mirror, paused) in records {
        let row = &cfg["partners"][&peer];
        let request: Value = serde_json::from_str(&text).unwrap_or_default();
        if row["sharing"] != "on"
            || row["local_id"].as_str().is_none_or(str::is_empty)
            || row["certificate"].as_str().is_none_or(str::is_empty)
            || expected != binding(row, mirror)
            || request.get("scope").is_none()
            || !matches!(partner_plan::selection(&request),Ok((id,_)) if id==peer)
        {
            discard(ctx, job)?;
            continue;
        }
        jobs.push(Saved {
            job,
            request,
            mirror,
            paused,
        });
    }
    Ok(jobs)
}

fn track_id(track: &partner_send::Track) -> String {
    format!(
        "{:x}",
        Sha256::digest(
            json!([track.song, track.hash, track.size])
                .to_string()
                .as_bytes()
        )
    )
}
pub(super) fn clear(ctx: &Ctx, job: u32) -> Result<()> {
    db(ctx)?
        .execute("DELETE FROM pieces WHERE job=?", [job])
        .map_err(|_| failed())?;
    Ok(())
}

/// The worker holds only one active song. Each piece is committed atomically.
/// Only complete, nonfinal blocks can be reused.
pub(super) struct Prefix {
    db: Connection,
    job: u32,
    track: String,
    size: u64,
}
impl Prefix {
    pub fn open(ctx: &Ctx, job: u32, t: &partner_send::Track) -> Result<Self> {
        if !(1..=MAX).contains(&t.size) {
            return Err(bad());
        }
        let conn = db(ctx)?;
        let track = track_id(t);
        conn.execute(
            "DELETE FROM pieces WHERE job=? AND track<>?",
            params![job, track],
        )
        .map_err(|_| failed())?;
        Ok(Self {
            db: conn,
            job,
            track,
            size: t.size,
        })
    }
    pub fn save(&self, pos: u64, bytes: &[u8]) -> Result<()> {
        if !pos.is_multiple_of(BLOCK as u64)
            || bytes.len() != BLOCK
            || pos >= self.size.saturating_sub(BLOCK as u64)
        {
            return Err(bad());
        }
        let hash = Sha256::digest(bytes);
        self.db
            .execute(
                "INSERT INTO pieces(job,track,pos,hash,data) VALUES(?,?,?,?,?)",
                params![self.job, self.track, pos, &hash[..], bytes],
            )
            .map_err(|_| failed())?;
        Ok(())
    }
    pub fn read(&self, pos: u64) -> Result<Option<Vec<u8>>> {
        let data = self
            .db
            .query_row(
                "SELECT hash,data FROM pieces WHERE job=? AND track=? AND pos=?",
                params![self.job, self.track, pos],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )
            .optional()
            .map_err(|_| failed())?;
        if let Some((hash, bytes)) = data
            && bytes.len() == BLOCK
            && pos < self.size.saturating_sub(BLOCK as u64)
            && hash == Sha256::digest(&bytes)[..]
        {
            return Ok(Some(bytes));
        }
        self.db
            .execute(
                "DELETE FROM pieces WHERE job=? AND pos>=?",
                params![self.job, pos],
            )
            .map_err(|_| failed())?;
        Ok(None)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn fixture() -> (tempfile::TempDir, Ctx, Value) {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), tmp.path().into());
        let row = json!({"local_id":"local","certificate":"fixture","sharing":"on","name":"Test","sync":{"mode":"all"}});
        ctx.settings()
            .set(json!({"partners":{"peer":row}}))
            .unwrap();
        (tmp, ctx, row)
    }
    fn track() -> partner_send::Track {
        partner_send::Track {
            song: "track".into(),
            title: "Tone".into(),
            size: BLOCK as u64 + 1,
            ext: "wav".into(),
            hash: "a".repeat(64),
        }
    }

    #[tokio::test]
    async fn restart_keeps_job_scope_pause_and_cancel() {
        let (_tmp, ctx, _) = fixture();
        let mut jobs = partner_jobs::Jobs::default();
        let job=jobs.start(&ctx,json!({"from":"peer","songs":["track"],"schedule":"window","unknown":"must not persist"}),false).unwrap();
        jobs.call(&ctx, "copy_pause", job.clone()).unwrap();
        drop(jobs);
        let records = recover(&ctx).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].request,
            json!({"partner":"peer","scope":{"songs":["track"]},"schedule":"window"})
        );
        assert!(records[0].paused);
        let mut restored = partner_jobs::Jobs::default();
        restored.recover(&ctx).unwrap();
        let list = restored.call(&ctx, "jobs", json!({})).unwrap();
        assert_eq!(list[0]["state"], "paused");
        assert_eq!(list[0]["job"], job["job"]);
        restored.call(&ctx, "copy_cancel", job).unwrap();
        assert!(recover(&ctx).unwrap().is_empty());
    }

    #[test]
    fn restart_rejects_changed_grants_and_purges_staged_bytes() {
        for key in ["sharing", "local_id", "certificate", "sync"] {
            let (_tmp, ctx, mut row) = fixture();
            let id = create(&ctx, "peer", &json!({"all":true}), true, true, &row).unwrap();
            let prefix = Prefix::open(&ctx, id, &track()).unwrap();
            prefix.save(0, &vec![4; BLOCK]).unwrap();
            drop(prefix);
            row[key] = json!("changed");
            ctx.settings()
                .set(json!({"partners":{"peer":row}}))
                .unwrap();
            assert!(recover(&ctx).unwrap().is_empty());
            let count: i64 = db(&ctx)
                .unwrap()
                .query_row("SELECT COUNT(*) FROM pieces", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    #[test]
    fn restart_rechecks_piece_integrity_and_whole_identity() {
        let (_tmp, ctx, row) = fixture();
        let id = create(&ctx, "peer", &json!({"all":true}), false, false, &row).unwrap();
        let mut t = track();
        let block = vec![7; BLOCK];
        let old = Prefix::open(&ctx, id, &t).unwrap();
        old.save(0, &block).unwrap();
        drop(old);
        let replay = Prefix::open(&ctx, id, &t).unwrap();
        assert_eq!(replay.read(0).unwrap().unwrap(), block);
        replay
            .db
            .execute("UPDATE pieces SET data=zeroblob(?)", [BLOCK])
            .unwrap();
        assert!(replay.read(0).unwrap().is_none());
        replay.save(0, &block).unwrap();
        t.hash = "b".repeat(64);
        assert!(
            Prefix::open(&ctx, id, &t)
                .unwrap()
                .read(0)
                .unwrap()
                .is_none()
        );
    }
}
