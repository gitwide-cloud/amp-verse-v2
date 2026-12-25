use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub struct Db {
    pub conn: Connection,
    dir: PathBuf,
}
fn sql(_: rusqlite::Error) -> ApiError {
    failed()
}
impl Db {
    pub fn open(dir: &Path) -> Result<Self> {
        let conn = Connection::open(dir.join("genius.sqlite")).map_err(sql)?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS results(song_id TEXT PRIMARY KEY, hash TEXT, fields TEXT NOT NULL, features TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS genius_feedback(kind TEXT,song_id TEXT,before TEXT,after TEXT,features TEXT,at INTEGER);
 CREATE TABLE IF NOT EXISTS genius_outbox(seq INTEGER PRIMARY KEY,method TEXT,data TEXT);
 CREATE TABLE IF NOT EXISTS snapshots(song_id TEXT,hash TEXT,fields TEXT,PRIMARY KEY(song_id,hash));").map_err(sql)?;
        Ok(Self {
            conn,
            dir: dir.into(),
        })
    }
    pub fn read(&self, id: &str) -> Result<Value> {
        let row: Option<String> = self
            .conn
            .query_row("SELECT fields FROM results WHERE song_id=?", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(sql)?;
        serde_json::from_str(row.as_deref().unwrap_or("{}")).map_err(|_| failed())
    }
    pub fn features(&self, id: &str) -> Result<Value> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT features FROM results WHERE song_id=?", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(sql)?;
        serde_json::from_str(raw.as_deref().unwrap_or("{}")).map_err(|_| failed())
    }
    pub fn save(&mut self, id: &str, fields: &Value, features: &Value) -> Result<()> {
        let hash = fields["content_hash"]["value"].as_str().unwrap_or_default();
        let tx = self.conn.transaction().map_err(sql)?;
        tx.execute(
            "INSERT OR REPLACE INTO results VALUES(?,?,?,?)",
            params![id, hash, fields.to_string(), features.to_string()],
        )
        .map_err(sql)?;
        if !hash.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO snapshots VALUES(?,?,?)",
                params![id, hash, fields.to_string()],
            )
            .map_err(sql)?;
        }
        tx.commit().map_err(sql)
    }
    pub fn cached(&self, id: &str, hash: &str) -> Result<Value> {
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT fields FROM snapshots WHERE song_id=? AND hash=?",
                params![id, hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        serde_json::from_str(row.as_deref().unwrap_or("{}")).map_err(|_| failed())
    }
    pub fn enqueue(&self, method: &str, p: &Value) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO genius_outbox(method,data) VALUES(?,?)",
                params![method, p.to_string()],
            )
            .map_err(sql)?;
        Ok(())
    }
    pub fn oldest(&self) -> Result<Option<(i64, String, Value)>> {
        let row: Option<(i64, String, String)> = self
            .conn
            .query_row(
                "SELECT seq,method,data FROM genius_outbox ORDER BY seq LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(sql)?;
        row.map(|(seq, m, s)| Ok((seq, m, serde_json::from_str(&s).map_err(|_| failed())?)))
            .transpose()
    }
    pub fn ack(&self, seq: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM genius_outbox WHERE seq=?", [seq])
            .map_err(sql)?;
        Ok(())
    }
    pub fn weights(&self) -> Result<[f64; 4]> {
        match fs::read(self.dir.join("genius_weights.json")) {
            Ok(b) => serde_json::from_slice(&b).map_err(|_| failed()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok([1.; 4]),
            _ => Err(failed()),
        }
    }
    pub fn status(&self) -> Result<Value> {
        let (corrections,outbox):(i64,i64)=self.conn.query_row("SELECT (SELECT count(*) FROM genius_feedback),(SELECT count(*) FROM genius_outbox)",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql)?;
        Ok(json!(wire::Learning {
            corrections: corrections as u64,
            weights: self.weights()?,
            outbox: outbox as u64,
            cues: None
        }))
    }
    pub fn matching(&self, filter: &Value) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT song_id,features,fields FROM results ORDER BY rowid")
            .map_err(sql)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(sql)?;
        let mut ids = vec![];
        for row in rows {
            let (id, features, fields) = row.map_err(sql)?;
            let f: Value = serde_json::from_str(&features).map_err(|_| failed())?;
            let r: Value = serde_json::from_str(&fields).map_err(|_| failed())?;
            if ["genre", "artist", "folder"]
                .iter()
                .any(|k| !filter[k].is_null() && filter[k] != f[k])
            {
                continue;
            }
            if let Some(key) = filter["field"].as_str()
                && (r[key]["source"] == "manual"
                    || r[key]["confidence"].as_f64().unwrap_or_default() >= 0.8)
            {
                continue;
            }
            ids.push(id)
        }
        Ok(ids)
    }
    pub fn validate_feedback(f: &wire::Feedback) -> Result<(&'static str, Option<[f64; 4]>)> {
        if f.id.trim().is_empty() {
            return Err(bad());
        }
        let kind = f.kind.as_str();
        let field = match kind {
            "tempo_double" | "tempo_half" => "bpm",
            "grid_shift" => "grid",
            "key_fix" => "key",
            "section_move" | "section_rename" => "sections",
            "cue_move" => "cues",
            "id_accept" | "id_reject" => "identity",
            "tag_edit" => "tags",
            "mix_kept" | "mix_skipped" | "mix_redone" | "mix_manual_override" => "mix_out",
            _ => return Err(bad()),
        };
        if kind.starts_with("mix_") {
            let features: [f64; 4] = parse(f.features.get("mix").unwrap_or(&f.features).clone())?;
            if features.iter().any(|x| !(-1.0..=1.0).contains(x)) {
                return Err(bad());
            }
            return Ok((field, Some(features)));
        }
        Ok((field, None))
    }
    pub fn record(&self, f: &wire::Feedback) -> Result<Vec<String>> {
        let kind = f.kind.as_str();
        let (field, mix) = Self::validate_feedback(f)?;
        if let Some(features) = mix {
            let mut weights = self.weights()?;
            let z: f64 = weights.iter().zip(features).map(|(w, x)| w * x).sum();
            let error = if kind == "mix_kept" { 1. } else { 0. } - 1. / (1. + (-z).exp());
            for (w, x) in weights.iter_mut().zip(features) {
                *w = (*w + 0.25 * error * x).clamp(-4., 4.)
            }
            let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(|_| failed())?;
            serde_json::to_writer(&mut tmp, &weights).map_err(|_| failed())?;
            tmp.persist(self.dir.join("genius_weights.json"))
                .map_err(|_| failed())?;
        }
        self.conn
            .execute(
                "INSERT INTO genius_feedback VALUES (?,?,?,?,?,unixepoch())",
                params![
                    kind,
                    f.id,
                    f.before.to_string(),
                    f.after.to_string(),
                    f.features.to_string()
                ],
            )
            .map_err(sql)?;
        if let Some(genre) = f.features["genre"].as_str().filter(|s| !s.is_empty()) {
            let count:i64=self.conn.query_row("SELECT count(*) FROM genius_feedback WHERE kind=? AND json_extract(features,'$.genre')=? AND (? IN ('tempo_double','tempo_half') OR after=?)",params![kind,genre,kind,f.after.to_string()],|r|r.get(0)).map_err(sql)?;
            if count >= 3 {
                return self.matching(&json!({"genre":genre,"field":field}));
            }
        }
        Ok(vec![])
    }
    pub fn priors(&self, context: &Value) -> Result<Value> {
        let mut priors = json!({});
        for scope in ["genre", "artist", "folder"] {
            let Some(value) = context[scope].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let mut stmt=self.conn.prepare("SELECT kind,before,after,features FROM genius_feedback WHERE json_extract(features,?)=?").map_err(sql)?;
            let events = stmt
                .query_map(params![format!("$.{scope}"), value], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(sql)?;
            let mut tempo: BTreeMap<i64, u64> = BTreeMap::new();
            let mut lengths: BTreeMap<String, Vec<u64>> = BTreeMap::new();
            let mut keys: BTreeMap<String, u64> = BTreeMap::new();
            for event in events {
                let (kind, before, after, features) = event.map_err(sql)?;
                let v: Value = serde_json::from_str(&after).map_err(|_| failed())?;
                let x: Value = serde_json::from_str(&features).map_err(|_| failed())?;
                if kind.starts_with("tempo_")
                    && let Some(bpm) = v
                        .as_f64()
                        .or_else(|| v["bpm"].as_f64())
                        .filter(|b| (40.0..=250.).contains(b))
                {
                    *tempo.entry(bpm.round() as i64).or_default() += 1;
                }
                if kind == "key_fix" {
                    *keys.entry(format!("{before}->{after}")).or_default() += 1
                }
                if let (Some(label), Some(bars)) = (x["section"].as_str(), x["bars"].as_u64()) {
                    lengths.entry(label.into()).or_default().push(bars)
                }
            }
            if priors["bpm"].is_null()
                && let Some((&bpm, _)) = tempo
                    .iter()
                    .filter(|(_, n)| **n >= 3)
                    .max_by_key(|(_, n)| **n)
            {
                priors["bpm"] = json!(bpm);
                priors["histogram"] = json!(tempo)
            }
            if priors["key_confusion"].is_null() && !keys.is_empty() {
                priors["key_confusion"] = json!(keys)
            }
            for (label, mut v) in lengths {
                v.sort_unstable();
                if priors["sections"][&label].is_null() {
                    priors["sections"][&label] = json!(v[v.len() / 2])
                }
            }
        }
        Ok(priors)
    }
}
