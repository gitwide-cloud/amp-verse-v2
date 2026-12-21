//! Local profile snapshots. A restore is applied before Core opens any live state.
use amp_engine_sdk::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, ApiError>;
const MAX: u64 = 16 * 1024 * 1024;
const SETTINGS: &str = "settings.json";
const PODCASTS: &str = "engines/podcasts/subscriptions.json";
const REQUESTS: &str = "engines/dj.ai/requests.json";
const WEIGHTS: &str = "engines/genius/genius_weights.json";
const PENDING: &str = "backups/pending";

fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "Could not read or save profile state.")
}
fn invalid() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Invalid or damaged backup.")
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn id(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

// Never descend through links or Windows junctions. All names are fixed internally
// except the validated hexadecimal backup ID.
fn checked(profile: &Path, relative: &str) -> Result<PathBuf> {
    let mut p = profile.to_owned();
    let mut parts = Path::new(relative).iter().peekable();
    loop {
        match fs::symlink_metadata(&p) {
            Ok(m) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if m.file_attributes() & 0x400 != 0 {
                        return Err(failed());
                    }
                }
                let valid = if parts.peek().is_some() {
                    m.is_dir()
                } else {
                    m.is_file()
                };
                if !valid {
                    return Err(failed());
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(failed()),
        }
        let Some(part) = parts.next() else {
            return Ok(p);
        };
        p.push(part);
    }
}
fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(failed()),
    };
    let mut bytes = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failed())?;
    if bytes.len() as u64 > MAX {
        return Err(failed());
    }
    Ok(Some(bytes))
}
fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    if bytes.len() as u64 > MAX {
        return Err(failed());
    }
    let dir = path.parent().ok_or_else(failed)?;
    fs::create_dir_all(dir).map_err(|_| failed())?;
    let mut tmp = NamedTempFile::new_in(dir).map_err(|_| failed())?;
    tmp.write_all(bytes).map_err(|_| failed())?;
    tmp.as_file().sync_all().map_err(|_| failed())?;
    Ok(tmp)
}
fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    stage(path, bytes)?.persist(path).map_err(|_| failed())?;
    Ok(())
}
fn live(profile: &Path, name: &str) -> Result<Option<Value>> {
    read(&checked(profile, name)?)?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| failed()))
        .transpose()
}

fn preferences(s: &Value) -> Value {
    let mut kept = json!({});
    for (section, field) in [
        ("player", "volume"),
        ("player", "crossfade"),
        ("player", "on"),
        ("player", "target_lufs"),
        ("stems", "quality"),
        ("stems", "cap"),
        ("ui", "theme"),
        ("ui", "layout"),
    ] {
        let v = &s[section][field];
        let valid = match field {
            "volume" => v.as_f64().is_some_and(|n| (0.0..=1.).contains(&n)),
            "crossfade" => v
                .as_f64()
                .is_some_and(|n| n == 0. || (0.5..=30.).contains(&n)),
            "target_lufs" => v.as_f64().is_some_and(|n| (-24.0..=-9.).contains(&n)),
            "on" => v.is_boolean(),
            "quality" => matches!(v.as_str(), Some("compact" | "standard" | "high")),
            "cap" => v
                .as_u64()
                .is_some_and(|n| (1_000_000..=10_000_000_000_000).contains(&n)),
            "theme" => matches!(v.as_str(), Some("light" | "dark" | "system")),
            "layout" => matches!(v.as_str(), Some("phone" | "tv" | "web" | "desktop")),
            _ => false,
        };
        if valid {
            kept[section][field] = v.clone();
        }
    }
    kept
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
    song: String,
    from: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Queue {
    pending: Vec<Request>,
    seen: Vec<Request>,
    blocked: Vec<String>,
    next: Option<String>,
    serial: u64,
}
impl Queue {
    fn valid(&self) -> bool {
        let label = |s: &str| {
            !s.trim().is_empty()
                && s.len() <= 128
                && !s.chars().any(char::is_control)
                && !s.contains("://")
        };
        self.pending.len() <= 100
            && self.seen.len() <= 256
            && self
                .pending
                .iter()
                .chain(&self.seen)
                .all(|r| label(&r.id) && label(&r.song) && label(&r.from))
            && self.blocked.iter().all(|g| label(g))
            && self
                .next
                .as_ref()
                .is_none_or(|n| self.pending.iter().any(|r| &r.id == n))
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u8,
    created: u64,
    settings: Value,
    requests: Option<Queue>,
    weights: Option<[f64; 4]>,
    progress: Option<Value>,
}
impl Snapshot {
    fn validate(&self) -> Result<()> {
        if self.version != 1
            || preferences(&self.settings) != self.settings
            || self.requests.as_ref().is_some_and(|q| !q.valid())
            || self
                .weights
                .is_some_and(|ws| ws.iter().any(|w| !(-4.0..=4.).contains(w)))
            || self.progress.as_ref().is_some_and(|p| {
                !p.as_object().is_some_and(|m| {
                    m.iter()
                        .all(|(k, v)| id(k) && v.as_f64().is_some_and(|seconds| seconds >= 0.))
                })
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
    fn summary(&self, key: &str, len: usize) -> Value {
        json!({"backup":key,"created":self.created,"bytes":len})
    }
}
fn location(profile: &Path, key: &str) -> Result<PathBuf> {
    if !id(key) {
        return Err(invalid());
    }
    checked(profile, &format!("backups/{key}.json"))
}
fn load(profile: &Path, key: &str) -> Result<(Snapshot, usize)> {
    let bytes = read(&location(profile, key)?)?
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Backup not found."))?;
    if digest(&bytes) != key {
        return Err(invalid());
    }
    let snap: Snapshot = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    snap.validate()?;
    Ok((snap, bytes.len()))
}

pub fn create(profile: &Path) -> Result<Value> {
    let snap = Snapshot {
        version: 1,
        created: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| failed())?
            .as_millis() as u64,
        settings: preferences(&live(profile, SETTINGS)?.unwrap_or_default()),
        requests: live(profile, REQUESTS)?
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| failed())?,
        weights: live(profile, WEIGHTS)?
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| failed())?,
        progress: live(profile, PODCASTS)?.map(|p| p["progress"].clone()),
    };
    snap.validate()?;
    let bytes = serde_json::to_vec(&snap).map_err(|_| failed())?;
    let key = digest(&bytes);
    publish(&location(profile, &key)?, &bytes)?;
    Ok(snap.summary(&key, bytes.len()))
}

pub fn list(profile: &Path) -> Result<Value> {
    let marker = checked(profile, PENDING)?;
    let entries = match fs::read_dir(marker.parent().ok_or_else(failed)?) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(json!([])),
        Err(_) => return Err(failed()),
    };
    let mut summaries = vec![];
    for entry in entries {
        let path = entry.map_err(|_| failed())?.path();
        if path.extension().is_some_and(|ext| ext == "json")
            && let Some(key) = path.file_stem().and_then(|s| s.to_str())
            && let Ok((snap, size)) = load(profile, key)
        {
            summaries.push(snap.summary(key, size));
        }
    }
    summaries.sort_by_key(|row| std::cmp::Reverse(row["created"].as_u64()));
    Ok(Value::Array(summaries))
}

pub fn restore(profile: &Path, backup: &str) -> Result<Value> {
    load(profile, backup)?;
    publish(&checked(profile, PENDING)?, backup.as_bytes())?;
    Ok(json!({"backup":backup,"restart_required":true}))
}

struct Change {
    path: PathBuf,
    old: Option<Vec<u8>>,
    staged: Option<NamedTempFile>,
}
impl Change {
    fn new(profile: &Path, name: &str, value: Value) -> Result<Self> {
        let path = checked(profile, name)?;
        let old = read(&path)?;
        let bytes = serde_json::to_vec(&value).map_err(|_| failed())?;
        let staged = Some(stage(&path, &bytes)?);
        Ok(Self { path, old, staged })
    }
    fn undo(&self) -> Result<()> {
        if let Some(old) = &self.old {
            publish(&self.path, old)
        } else {
            fs::remove_file(&self.path).map_err(|_| failed())
        }
    }
}

fn commit(changes: &mut [Change], marker: &Path) -> Result<()> {
    let mut count = 0;
    let result = (|| {
        for change in changes.iter_mut() {
            change
                .staged
                .take()
                .ok_or_else(failed)?
                .persist(&change.path)
                .map_err(|_| failed())?;
            count += 1;
        }
        fs::remove_file(marker).map_err(|_| failed())
    })();
    if result.is_err() {
        // Keep the marker until success. An interrupted restore is safe to replay at next startup.
        let mut incomplete = false;
        for change in changes[..count].iter().rev() {
            incomplete |= change.undo().is_err();
        }
        if incomplete {
            return Err(ApiError::new(
                ErrorCode::Failed,
                "Restore rollback incomplete. Retry startup before using this profile.",
            ));
        }
    }
    result
}

pub fn apply_pending(profile: &Path) -> Result<()> {
    let marker = checked(profile, PENDING)?;
    let Some(bytes) = read(&marker)? else {
        return Ok(());
    };
    let (snap, _) = load(profile, std::str::from_utf8(&bytes).map_err(|_| invalid())?)?;
    let mut changes = Vec::new();
    let mut settings = live(profile, SETTINGS)?.unwrap_or_else(|| json!({}));
    if !settings.is_object() {
        return Err(failed());
    }
    for (section, fields) in snap.settings.as_object().ok_or_else(invalid)? {
        let dest = &mut settings[section];
        if dest.is_null() {
            *dest = json!({});
        }
        dest.as_object_mut()
            .ok_or_else(failed)?
            .extend(fields.as_object().ok_or_else(invalid)?.clone());
    }
    changes.push(Change::new(profile, SETTINGS, settings)?);
    if let Some(progress) = snap.progress {
        let mut state =
            live(profile, PODCASTS)?.unwrap_or_else(|| json!({"feeds":{},"offline":{},"cache":{}}));
        if !state.is_object() {
            return Err(failed());
        }
        state["progress"] = progress;
        changes.push(Change::new(profile, PODCASTS, state)?);
    }
    if let Some(q) = snap.requests {
        changes.push(Change::new(profile, REQUESTS, json!(q))?);
    }
    if let Some(w) = snap.weights {
        changes.push(Change::new(profile, WEIGHTS, json!(w))?);
    }
    commit(&mut changes, &marker)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_at_restart_keeps_private_state_and_rejects_disallowed_fields() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = "a".repeat(64);
        let settings = root.join(SETTINGS);
        publish(&settings,br#"{"ui":{"theme":"dark","custom":"omit"},"player":{"volume":0.25,"device_id":"omit"},"server":{"omit":true},"library":{"folders":["omit"]}}"#).unwrap();
        publish(
            &root.join(PODCASTS),
            json!({"feeds":{"omit":{}},"progress":{(hash.clone()):12.0},"cache":{"omit":true}})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        publish(&root.join(WEIGHTS), b"[1,2,3,4]").unwrap();
        publish(&root.join(REQUESTS),br#"{"pending":[{"song":"track","from":"guest","id":"r"}],"seen":[],"blocked":[],"next":"r","serial":1}"#).unwrap();
        publish(&root.join("secrets/omit"), b"omit").unwrap();
        let meta = create(root).unwrap();
        assert_eq!(list(root).unwrap(), json!([meta]));
        let key = meta["backup"].as_str().unwrap();
        let bytes = fs::read_to_string(location(root, key).unwrap()).unwrap();
        assert!(!bytes.contains("omit"));
        assert!(!bytes.contains("device_id"));
        publish(
            &settings,
            br#"{"ui":{"theme":"light"},"server":{"local":true}}"#,
        )
        .unwrap();
        publish(
            &root.join(PODCASTS),
            br#"{"feeds":{"new":{}},"progress":{}}"#,
        )
        .unwrap();
        fs::remove_file(root.join(REQUESTS)).unwrap();
        assert_eq!(restore(root, key).unwrap()["restart_required"], true);
        assert_eq!(
            live(root, SETTINGS).unwrap().unwrap()["ui"]["theme"],
            "light"
        );
        apply_pending(root).unwrap();
        apply_pending(root).unwrap();
        let loaded = live(root, SETTINGS).unwrap().unwrap();
        assert_eq!(loaded["server"]["local"], true);
        assert_eq!(loaded["ui"]["theme"], "dark");
        assert_eq!(loaded["player"]["volume"], 0.25);
        let podcasts = live(root, PODCASTS).unwrap().unwrap();
        assert!(podcasts["feeds"]["new"].is_object());
        assert_eq!(podcasts["progress"][&hash], 12.0);
        assert_eq!(live(root, REQUESTS).unwrap().unwrap()["next"], "r");
        assert!(restore(root, "../settings").is_err());
        let mut tampered: Value = serde_json::from_str(&bytes).unwrap();
        tampered["settings"]["server"] = json!({"extra":true});
        let forged = serde_json::to_vec(&tampered).unwrap();
        let new_key = digest(&forged);
        publish(&location(root, &new_key).unwrap(), &forged).unwrap();
        assert!(restore(root, &new_key).is_err());
        publish(&location(root, key).unwrap(), b"{}").unwrap();
        assert!(restore(root, key).is_err());
        assert_eq!(list(root).unwrap(), json!([]));
    }

    #[test]
    fn rollback_restores_replaced_file_and_removes_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(SETTINGS), b"{}").unwrap();
        let mut changes = [
            Change::new(root, SETTINGS, json!({"ui":{"theme":"light"}})).unwrap(),
            Change::new(root, WEIGHTS, json!([1., 1., 1., 1.])).unwrap(),
        ];
        // Missing marker simulates the final commit step failing.
        assert!(commit(&mut changes, &root.join(PENDING)).is_err());
        assert_eq!(fs::read(root.join(SETTINGS)).unwrap(), b"{}");
        assert!(!root.join(WEIGHTS).exists());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_backup_directory() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), root.path().join("backups")).unwrap();
        assert!(create(root.path()).is_err());
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    }
}
