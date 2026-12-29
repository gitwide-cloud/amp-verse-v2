//! Desktop and server only. The worker runs one book at a time and checkpoints decoded chunks.
use super::*;
use rusqlite::params;
use std::{
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const WINDOW: f64 = 240.;
const CLI: &str = if cfg!(windows) {
    "whisper-cli.exe"
} else {
    "whisper-cli"
};
const SCHEMA:&str="CREATE TABLE IF NOT EXISTS jobs(job TEXT PRIMARY KEY,id TEXT NOT NULL,state TEXT NOT NULL,done REAL NOT NULL,total REAL NOT NULL,model TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS chunks(job TEXT NOT NULL,at REAL NOT NULL,segments TEXT NOT NULL,PRIMARY KEY(job,at));
CREATE TRIGGER IF NOT EXISTS purge_jobs AFTER DELETE ON books BEGIN
 DELETE FROM chunks WHERE job IN (SELECT job FROM jobs WHERE id=OLD.id);
 DELETE FROM jobs WHERE id=OLD.id;
END;
UPDATE jobs SET state='queued' WHERE state='running';";

pub struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}
fn paths(c: &Ctx, model: &str) -> Result<(PathBuf, PathBuf), ApiError> {
    if !matches!(model, "base.en" | "small.en" | "medium" | "large-v3-turbo") {
        return Err(bad());
    }
    let mut program = std::env::current_dir()
        .map_err(fail)?
        .join("assets")
        .join(CLI);
    let mut weights = c
        .data_dir()
        .join("models")
        .join(format!("ggml-{model}.bin"));
    if let Some(dir) = std::env::var_os("AMP_LAB_SPEECH_ASSETS")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        if !program.is_file() {
            program = dir.join(CLI);
        }
        if model == "base.en" && !weights.is_file() {
            weights = dir.join("models/ggml-base.en.bin");
        }
    }
    if !program.is_file() {
        return Err(ApiError::new(
            ErrorCode::NotInstalled,
            "Enable Lab and restart Bookshelf to load local speech recognition.",
        ));
    }
    if !weights.is_file() {
        return Err(ApiError::new(
            ErrorCode::NotInstalled,
            "The selected speech model is not installed.",
        ));
    }
    Ok((program, weights))
}
fn job(db: &Connection, key: &str) -> Result<V, ApiError> {
    db.query_row(
        "SELECT job,id,state,done,total,model FROM jobs WHERE job=?",
        [key],
        |r| {
            let job: String = r.get(0)?;
            let id: String = r.get(1)?;
            let state: String = r.get(2)?;
            let done: f64 = r.get(3)?;
            let total: f64 = r.get(4)?;
            let model: String = r.get(5)?;
            Ok(json!({"job":job,"id":id,"state":state,"done":done,"total":total,"model":model}))
        },
    )
    .optional()
    .map_err(fail)?
    .ok_or_else(missing)
}
pub fn call(db: &Connection, m: &str, p: &V, c: &Ctx) -> Result<V, ApiError> {
    if m == "jobs" {
        let mut s = db
            .prepare("SELECT job FROM jobs ORDER BY rowid DESC LIMIT 500")
            .map_err(fail)?;
        let ids = s.query_map([], |r| r.get::<_, String>(0)).map_err(fail)?;
        return ids
            .map(|id| job(db, &id.map_err(fail)?))
            .collect::<Result<Vec<_>, _>>()
            .map(V::Array);
    }
    if m == "transcribe" {
        let id = p["id"].as_str().ok_or_else(bad)?;
        let settings = c.settings().get();
        let model = settings["model"].as_str().unwrap_or("base.en");
        let total:f64=db.query_row("SELECT json_extract(data,'$.book.duration') FROM books WHERE id=? AND NOT json_extract(data,'$.book.locked')",[id],|r|r.get(0)).optional().map_err(fail)?.ok_or_else(missing)?;
        if let Some(key) = db
            .query_row(
                "SELECT job FROM jobs WHERE id=? AND state IN ('running','queued')",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(fail)?
        {
            return Ok(json!({"job":key}));
        }
        paths(c, model)?;
        let key: String = db
            .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
            .map_err(fail)?;
        let tx = db.unchecked_transaction().map_err(fail)?;
        db.execute(
            "INSERT INTO jobs VALUES(?,?,'queued',0,?,?)",
            params![key, id, total, model],
        )
        .map_err(fail)?;
        db.execute("UPDATE books SET data=json_set(data,'$.book.transcript','queued') WHERE id=? AND (data ->> '$.book.transcript') IN ('none','failed')",[id]).map_err(fail)?;
        tx.commit().map_err(fail)?;
        c.announce("bookshelf.job", job(db, &key)?);
        return Ok(json!({"job":key}));
    }
    let key = p["job"].as_str().ok_or_else(bad)?;
    if m == "cancel" {
        finish(db, c, key, "cancelled").map_err(fail)?;
    }
    job(db, key)
}
fn finish(db: &Connection, c: &Ctx, key: &str, state: &str) -> Result<(), ApiError> {
    let tx = db.unchecked_transaction().map_err(fail)?;
    if db
        .execute(
            "UPDATE jobs SET state=? WHERE job=? AND state IN ('queued','running')",
            params![state, key],
        )
        .map_err(fail)?
        == 0
    {
        return Ok(());
    }
    let j = job(db, key)?;
    let status = match state {
        "cancelled" => "none",
        "running" => "running",
        "done" => "done",
        _ => "failed",
    };
    db.execute("UPDATE books SET data=json_set(data,'$.book.transcript',?) WHERE id=? AND (data ->> '$.book.transcript') IN ('queued','running')",params![status,j["id"].as_str()]).map_err(fail)?;
    if state != "running" {
        db.execute("DELETE FROM chunks WHERE job=?", [key])
            .map_err(fail)?;
    }
    tx.commit().map_err(fail)?;
    c.announce("bookshelf.job", &j);
    c.announce("bookshelf.changed", json!({"id":j["id"]}));
    Ok(())
}
pub fn start(db: &Connection, c: Ctx) -> Result<Worker, ApiError> {
    db.execute_batch(SCHEMA).map_err(fail)?;
    let db = open(&c)?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let runtime = tokio::runtime::Handle::try_current().ok();
    let thread = std::thread::Builder::new()
        .name("bookshelf-speech".into())
        .spawn(move || {
            while !flag.load(Ordering::Acquire) {
                let Ok(key) = db.query_row(
                    "SELECT job FROM jobs WHERE state='queued' ORDER BY rowid LIMIT 1",
                    [],
                    |r| r.get::<_, String>(0),
                ) else {
                    std::thread::park_timeout(Duration::from_secs(1));
                    continue;
                };
                let result = run(&db, &c, &key, &flag, runtime.as_ref());
                if !flag.load(Ordering::Acquire) {
                    let _ = finish(
                        &db,
                        &c,
                        &key,
                        if result.is_ok() { "done" } else { "failed" },
                    );
                }
            }
        })
        .map_err(fail)?;
    Ok(Worker {
        stop,
        thread: Some(thread),
    })
}

fn run(
    db: &Connection,
    c: &Ctx,
    key: &str,
    stop: &AtomicBool,
    runtime: Option<&tokio::runtime::Handle>,
) -> Result<(), ApiError> {
    finish(db, c, key, "running")?;
    let j = job(db, key)?;
    let id = j["id"].as_str().ok_or_else(bad)?;
    let (program, weights) = paths(c, j["model"].as_str().ok_or_else(bad)?)?;
    let raw: String = db
        .query_row("SELECT tracks FROM books WHERE id=?", [id], |r| r.get(0))
        .map_err(fail)?;
    let tracks: Vec<V> = serde_json::from_str(&raw).map_err(fail)?;
    let mut done = j["done"].as_f64().ok_or_else(bad)?;
    let total = j["total"].as_f64().ok_or_else(bad)?;
    let cancelled =
        || stop.load(Ordering::Acquire) || !job(db, key).is_ok_and(|s| s["state"] == "running");
    while done < total {
        if cancelled() {
            return Err(bad());
        }
        let index = tracks
            .partition_point(|t| t["start"].as_f64().unwrap_or_default() <= done)
            .checked_sub(1)
            .ok_or_else(bad)?;
        let track = &tracks[index];
        let end = tracks
            .get(index + 1)
            .and_then(|v| v["start"].as_f64())
            .unwrap_or(total)
            .min(done + WINDOW);
        if end <= done {
            return Err(bad());
        }
        let path = Path::new(track["path"].as_str().ok_or_else(bad)?);
        let dir = tempfile::tempdir_in(c.data_dir()).map_err(fail)?;
        let wav = dir.path().join("audio.wav");
        let target = dir.path().join("output");
        let mut mono = vec![];
        let limit = ((end - done) * 16000.).round() as usize;
        let mut sum = 0f32;
        let mut n = 0;
        let decoded = amp_pcm::blocks(
            path,
            done - track["start"].as_f64().ok_or_else(bad)?,
            |block, _| {
                if stop.load(Ordering::Acquire) {
                    return Err(String::new());
                }
                for sample in block {
                    sum += sample;
                    n += 1;
                    if n == 6 {
                        mono.push(((sum / 6.).clamp(-1., 1.) * 32767.) as i16);
                        sum = 0.;
                        n = 0;
                        if mono.len() >= limit {
                            return Err(String::new());
                        }
                    }
                }
                Ok(())
            },
        );
        if cancelled() || mono.is_empty() || (decoded.is_err() && mono.len() < limit) {
            return Err(bad());
        }
        std::fs::write(&wav, wave(&mono)).map_err(fail)?;
        let mut child = amp_process::command(&program)
            .arg("-m")
            .arg(&weights)
            .arg("-f")
            .arg(&wav)
            .arg("-ojf")
            .arg("-of")
            .arg(&target)
            .arg("-ml")
            .arg("80")
            .arg("-sow")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(fail)?;
        let timer = Instant::now();
        loop {
            if cancelled() || timer.elapsed() > Duration::from_secs(3600) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(bad());
            }
            if let Some(status) = child.try_wait().map_err(fail)? {
                if !status.success() {
                    return Err(bad());
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let output = target.with_extension("json");
        if output.metadata().map_err(fail)?.len() > 16 * 1024 * 1024 {
            return Err(bad());
        }
        let parsed: V =
            serde_json::from_slice(&std::fs::read(output).map_err(fail)?).map_err(fail)?;
        let rows = segments(&parsed, done, end)?;
        let tx = db.unchecked_transaction().map_err(fail)?;
        if db
            .execute(
                "UPDATE jobs SET done=? WHERE job=? AND state='running'",
                params![end, key],
            )
            .map_err(fail)?
            == 0
        {
            return Err(bad());
        }
        db.execute(
            "INSERT INTO chunks VALUES(?,?,?)",
            params![key, done, rows.to_string()],
        )
        .map_err(fail)?;
        tx.commit().map_err(fail)?;
        c.announce("bookshelf.job", job(db, key)?);
        done = end;
    }
    if cancelled() {
        return Err(bad());
    }
    let mut all = vec![];
    let mut s = db
        .prepare("SELECT segments FROM chunks WHERE job=? ORDER BY at")
        .map_err(fail)?;
    for row in s
        .query_map([key], |r| r.get::<_, String>(0))
        .map_err(fail)?
    {
        all.extend(serde_json::from_str::<Vec<V>>(&row.map_err(fail)?).map_err(fail)?);
    }
    if cancelled() {
        return Err(bad());
    }
    let saved = json!({"segments":all});
    transcript::save(db, id, &saved, c)?;
    if let Some(handle) = runtime
        && !cancelled()
        && let Some(segments) = saved["segments"].as_array()
    {
        episode::publish(handle, c, &tracks, total, segments);
    }
    Ok(())
}
fn wave(mono: &[i16]) -> Vec<u8> {
    let len = mono.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + len).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data");
    out.extend(len.to_le_bytes());
    for s in mono {
        out.extend(s.to_le_bytes())
    }
    out
}
fn push_group(out: &mut Vec<V>, words: &[V], start: f64, end: f64) {
    if words.is_empty() || end <= start {
        return;
    }
    let text = words
        .iter()
        .filter_map(|w| w["w"].as_str())
        .collect::<Vec<_>>()
        .join(" ");
    out.push(json!({"start":start,"end":end,"text":text,"words":words}));
}
fn segments(raw: &V, offset: f64, limit: f64) -> Result<V, ApiError> {
    let mut result = vec![];
    let mut previous = offset;
    for segment in raw["transcription"].as_array().ok_or_else(bad)? {
        let timing = |v: &V| v.as_f64().map(|ms| offset + ms / 1000.).ok_or_else(bad);
        let start = timing(&segment["offsets"]["from"])?.max(previous);
        let end = timing(&segment["offsets"]["to"])?.min(limit);
        let text = segment["text"].as_str().ok_or_else(bad)?.trim();
        if text.is_empty() || end <= start {
            continue;
        }
        let mut words: Vec<V> = vec![];
        if let Some(tokens) = segment["tokens"].as_array() {
            for token in tokens {
                let Some(part) = token["text"].as_str() else {
                    continue;
                };
                if part.starts_with("[_") || part.trim().is_empty() {
                    continue;
                }
                let t = timing(&token["offsets"]["from"])
                    .unwrap_or(start)
                    .clamp(start, end);
                if !part.starts_with(char::is_whitespace)
                    && let Some(w) = words.last_mut()
                {
                    w["w"] = json!(format!("{}{}", w["w"].as_str().unwrap_or_default(), part));
                } else {
                    words.push(json!({"t":t,"w":part.trim()}));
                }
            }
        }
        if end - start > 20.0 {
            if words.is_empty() {
                return Err(bad());
            }
            let mut group = vec![];
            let mut begin = start;
            for word in words {
                let at = word["t"].as_f64().ok_or_else(bad)?;
                if at - begin >= 20.0 {
                    push_group(&mut result, &group, begin, (begin + 20.).min(at));
                    group.clear();
                    begin = at;
                }
                group.push(word);
            }
            push_group(&mut result, &group, begin, (begin + 20.).min(end));
            previous = end;
            continue;
        }
        let mut row = json!({"start":start,"end":end,"text":text});
        if !words.is_empty() {
            row["words"] = V::Array(words);
        }
        result.push(row);
        previous = end;
    }
    Ok(V::Array(result))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversion_and_timing() {
        let data = wave(&[0, -1, 100]);
        assert_eq!(data.len(), 50);
        assert_eq!(&data[36..40], b"data");
        let raw = json!({"transcription":[{"offsets":{"from":500,"to":1800},"text":" Hello world","tokens":[{"offsets":{"from":500},"text":" Hel"},{"offsets":{"from":800},"text":"lo"},{"offsets":{"from":1000},"text":" world"}]}]});
        let r = segments(&raw, 240., 241.7).unwrap();
        assert_eq!(r[0]["start"], 240.5);
        assert_eq!(r[0]["end"], 241.7);
        assert_eq!(r[0]["words"][0]["w"], "Hello");
        assert_eq!(r[0]["words"][1]["t"], 241.);
    }
    #[test]
    fn restart_preserves_offset_and_cancel_drops_only_partial_rows() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT); INSERT INTO books VALUES ('a','{\"book\":{\"transcript\":\"running\"}}');").unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch("INSERT INTO jobs VALUES('j','a','running',240,500,'base.en'); INSERT INTO chunks VALUES('j',0,'[]');").unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let j = job(&db, "j").unwrap();
        assert_eq!(j["done"], 240.);
        assert_eq!(j["state"], "queued");
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            Arc::new(FakeCore::default()).ctx("bookshelf".parse().unwrap(), dir.path().into());
        assert_eq!(
            call(&db, "cancel", &json!({"job":"j"}), &ctx).unwrap()["state"],
            "cancelled"
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}
