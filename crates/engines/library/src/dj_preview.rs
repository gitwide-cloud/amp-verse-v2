//! Preview only. Paths in exports are identifiers, never files for a reader to open.
use super::*;
use std::collections::BTreeMap;
use tokio::sync::oneshot;
mod engine_dj;
mod export_xml;
mod mixxx;
mod rekordbox;
mod serato;
mod traktor;
mod virtualdj;
fn plain(path: &Path) -> R<std::fs::Metadata> {
    let m = std::fs::symlink_metadata(path).map_err(|_| missing())?;
    if m.is_symlink() {
        return Err(bad());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(bad());
        }
    }
    Ok(m)
}

type R<T> = Result<T, ApiError>;
fn snapshot(
    path: &Path,
    filename: &str,
    invalid: fn() -> ApiError,
    read: impl FnOnce(&rusqlite::Connection) -> R<Export>,
) -> R<Export> {
    use rusqlite::{Connection, OpenFlags};
    use std::{fs, io::Read};
    let file = path.join(filename);
    if !plain(path)?.is_dir() || !plain(&file)?.is_file() {
        return Err(invalid());
    }
    let stable = || -> R<()> {
        for side in [format!("{filename}-wal"), format!("{filename}-journal")] {
            if path.join(side).try_exists().map_err(|_| invalid())? {
                return Err(invalid());
            }
        }
        Ok(())
    };
    stable()?;
    let mut src = fs::File::open(&file).map_err(|_| invalid())?;
    let before = src.metadata().map_err(|_| invalid())?;
    let size = before.len();
    if !(100..=512 * 1024 * 1024).contains(&size) {
        return Err(invalid());
    }
    let mut temp = tempfile::NamedTempFile::new().map_err(|_| failed())?;
    if std::io::copy(&mut (&mut src).take(size + 1), temp.as_file_mut()).map_err(|_| failed())?
        != size
        || plain(&file)?.modified().ok() != before.modified().ok()
    {
        return Err(invalid());
    }
    stable()?;
    let db = Connection::open_with_flags(
        temp.path(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| invalid())?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")
        .map_err(|_| invalid())?;
    read(&db)
}

trait DjSource: Send + Sync {
    fn app(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn detect(&self) -> Option<PathBuf>;
    fn scan(&self, root: &Path) -> R<Export>;
    fn inspect(&self, _track: &mut Track, _path: &Path) -> R<()> {
        Ok(())
    }
}
pub(super) mod apply;
const READERS: &[&dyn DjSource] = &[
    &virtualdj::VirtualDj,
    &mixxx::Mixxx,
    &serato::Serato,
    &rekordbox::Rekordbox,
    &traktor::Traktor,
    &engine_dj::EngineDj,
];

#[derive(Default)]
struct Export {
    tracks: BTreeMap<String, Track>,
    crates: Vec<List>,
    playlists: Vec<List>,
}
struct List {
    name: String,
    paths: Vec<String>,
    note: Option<&'static str>,
}
#[derive(Default)]
struct Track {
    path: String,
    title: String,
    artist: String,
    hash: Option<String>,
    audio: Option<String>,
    bpm: Option<f64>,
    key: Option<String>,
    cues: Vec<Value>,
    grids: Vec<f64>,
    color: Option<String>,
    locked: Option<bool>,
}

fn normalized(path: &str) -> String {
    let s = path.trim().replace('\\', "/");
    let s = if let Some(unc) = s.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else {
        s.trim_start_matches("//?/").to_owned()
    };
    if s.starts_with("//") || s.as_bytes().get(1) == Some(&b':') {
        s.to_lowercase()
    } else {
        s
    }
}

struct Song {
    path: PathBuf,
    id: String,
    hash: Option<String>,
    audio: Option<String>,
    stamp: Value,
    has_cues: bool,
}
fn valid_hash(v: &str) -> bool {
    v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit())
}
fn unique(map: &mut HashMap<String, Option<usize>>, key: String, i: usize) {
    map.entry(key)
        .and_modify(|entry| {
            if *entry != Some(i) {
                *entry = None
            }
        })
        .or_insert(Some(i));
}
// A generated display suffix must never claim a literal name in this
// export. The internal identity below is independent of that suffix.
fn labels(items: &[List]) -> Vec<(String, usize)> {
    let mut reserved = items
        .iter()
        .map(|l| l.name.trim().to_owned())
        .collect::<std::collections::HashSet<_>>();
    let mut counts = HashMap::new();
    let mut suffixes = HashMap::new();
    items
        .iter()
        .map(|item| {
            let original = item.name.trim();
            let ordinal = counts.entry(original).or_insert(0usize);
            *ordinal += 1;
            if *ordinal == 1 && original.len() <= 256 {
                return (original.to_owned(), 1);
            }
            // Bound the search even if thousands of long names share a
            // prefix. The readers admit at most 500,000 lists, so ten bytes
            // leave room for every possible suffix and the separator.
            let base = &original[..original.floor_char_boundary(246)];
            if *ordinal == 1 && reserved.insert(base.to_owned()) {
                return (base.to_owned(), 1);
            }
            let next = suffixes.entry(base).or_insert(1usize);
            loop {
                *next += 1;
                let display = format!("{base} ({next})");
                if reserved.insert(display.clone()) {
                    return (display, *ordinal);
                }
            }
        })
        .collect()
}

fn plan(export: Export, songs: Vec<Song>, reader: &dyn DjSource) -> Value {
    let (mut paths, mut hashes, mut audio) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (i, s) in songs.iter().enumerate() {
        let raw = s.path.to_string_lossy();
        unique(&mut paths, normalized(&raw), i);
        if let Some(hash) = s.hash.as_deref().filter(|h| valid_hash(h)) {
            unique(&mut hashes, hash.to_lowercase(), i)
        }
        if let Some(a) = s.audio.as_deref().filter(|a| !a.is_empty()) {
            unique(&mut audio, a.into(), i)
        }
    }
    let mut rows = Vec::new();
    let mut matched = HashMap::new();
    let mut unmatched = Vec::new();
    let mut other_version = Vec::new();
    let (mut with_cues, mut total, mut conflicts, mut grids, mut bpm_key) = (0, 0, 0, 0, 0);
    let mut examples = Vec::new();
    let mut drives = HashMap::<String, String>::new();
    let mut exact_rows = BTreeMap::new();
    let mut warnings = Vec::new();
    for (key, t) in export.tracks {
        let alias = if key.as_bytes().get(1) == Some(&b':') && key.is_char_boundary(2) {
            let drive = key[..2].to_string();
            let mapped = drives
                .entry(drive.clone())
                .or_insert_with(|| normalized(&network::mapped(format!("{drive}\\"))));
            Some(format!("{}{}", mapped.trim_end_matches('/'), &key[2..]))
        } else {
            None
        };
        let by_path = paths
            .get(&key)
            .or_else(|| alias.as_ref().and_then(|k| paths.get(k)))
            .copied()
            .flatten();
        let by_hash = t
            .hash
            .as_deref()
            .and_then(|h| hashes.get(&h.to_lowercase()))
            .copied()
            .flatten();
        let by_audio = t
            .audio
            .as_ref()
            .and_then(|h| audio.get(h))
            .copied()
            .flatten();
        // A filename can have been reused for a different recording.
        // In that case use an unambiguous content match, never the stale path.
        let path_conflict = by_path.filter(|&i| {
            matches!((&t.hash, &songs[i].hash),
            (Some(a),Some(b)) if valid_hash(a)&&valid_hash(b)&&!a.eq_ignore_ascii_case(b))
        });
        let verified_path = by_path.filter(|i| Some(*i) != path_conflict);
        let Some(i) = verified_path.or(by_hash).or(by_audio) else {
            if let Some(stale) = path_conflict {
                other_version.push(json!({"path":t.path,"song":songs[stale].id,"reason":"Different version, skipped"}));
                continue;
            }
            unmatched.push(json!({"path":t.path,"title":t.title,"artist":t.artist}));
            continue;
        };
        let song = &songs[i];
        let exact = (verified_path == Some(i) || by_hash == Some(i))
            && !matches!((&t.hash,&song.hash),(Some(a),Some(b)) if !a.eq_ignore_ascii_case(b));
        matched.insert(key, i);
        if !exact {
            other_version
                .push(json!({"path":t.path,"song":song.id,"reason":"Different version, skipped"}));
            continue;
        }
        // Multiple export aliases may point at one recording. Keep every
        // playlist slot, but prepare at most one change per song for undo.
        let metadata = !t.cues.is_empty()
            || !t.grids.is_empty()
            || t.bpm.is_some()
            || t.key.is_some()
            || !t.title.is_empty()
            || !t.artist.is_empty()
            || t.color.is_some();
        let priority = (metadata, verified_path.is_some(), by_hash.is_some());
        if exact_rows.get(&i).is_none_or(|(rank, _)| priority > *rank) {
            exact_rows.insert(i, (priority, t));
        }
    }
    for (i, (_, mut t)) in exact_rows {
        let song = &songs[i];
        if reader.inspect(&mut t, &song.path).is_err() {
            warnings.push(json!({"song":song.id,"reason":"Could not read all DJ metadata."}));
            continue;
        }
        if !t.cues.is_empty() {
            with_cues += 1;
            total += t.cues.len();
            if song.has_cues {
                conflicts += 1;
            }
        }
        grids += t.grids.len();
        if t.bpm.is_some() || t.key.is_some() {
            bpm_key += 1
        }
        rows.push(json!({"id":song.id,"path":song.path,"stamp":song.stamp,"app":reader.app(),"cues":t.cues,"grids":t.grids,"bpm":t.bpm,"key":t.key,"color":t.color,"title":t.title,"artist":t.artist}));
        if examples.len() < 10 {
            examples
                .push(json!({"song":song.id,"cues":t.cues,"grids":t.grids,"bpm":t.bpm,"key":t.key,"color":t.color,"bpm_locked":t.locked}))
        }
    }
    let mut collections = Vec::new();
    let mut lists = |kind: &str, items: Vec<List>| {
        let labels = labels(&items);
        items
            .into_iter()
            .zip(labels)
            .map(|(l, (name, ordinal))| {
                let ids = l
                    .paths
                    .iter()
                    .filter_map(|path| matched.get(path).map(|i| &songs[*i].id))
                    .collect::<Vec<_>>();
                let hits = ids.len();
                if hits > 0
                    || (reader.app() == "engine_dj" && kind == "playlists" && l.paths.is_empty())
                {
                    let mut list = json!({"kind":kind,"name":name,"ids":ids});
                    if ordinal != 1 || name != l.name {
                        list["_source_name"] = json!(l.name);
                        list["_ordinal"] = json!(ordinal);
                    }
                    collections.push(list);
                }
                json!({"name":name,"tracks":l.paths.len(),"matched":hits,"note":l.note})
            })
            .collect::<Vec<_>>()
    };
    let crates = lists("crates", export.crates);
    let playlists = lists("playlists", export.playlists);
    json!({"_lists":collections,"_rows":rows,"state":"ready","matched":matched.len(),"unmatched":unmatched,"other_version":other_version,"crates":crates,"playlists":playlists,"cues":{"songs":with_cues,"total":total,"conflicts":conflicts},"grids":grids,"bpm_key":bpm_key,"examples":examples,"warnings":warnings})
}
fn destination(result: &mut Value, folder: Option<&Path>) {
    if let Some(lists) = result["_lists"].as_array_mut() {
        lists.retain_mut(|list| {
            if list["kind"] != "playlists" || !list["ids"].as_array().is_some_and(Vec::is_empty) {
                return true;
            }
            if let Some(root) = folder {
                list["root"] = json!(root);
                list["empty_playlist"] = json!(true);
                true
            } else {
                false
            }
        });
    }
    if folder.is_none()
        && let Some(lists) = result["playlists"].as_array_mut()
    {
        for list in lists
            .iter_mut()
            .filter(|list| list["tracks"] == 0 && list["note"].is_null())
        {
            list["note"] =
                json!("Empty playlist skipped. Import with one music folder configured.");
        }
    }
}
pub(super) struct Job {
    id: String,
    receive: oneshot::Receiver<R<Value>>,
    result: Option<R<Value>>,
    rows: Vec<Value>,
    lists: Vec<Value>,
    source: String,
    pending: Option<(Value, apply::Answers)>,
    conflicts: Vec<Value>,
}
impl Job {
    fn poll(&mut self) -> R<Value> {
        if self.result.is_none() {
            match self.receive.try_recv() {
                Ok(result) => {
                    self.result = Some(result.map(|mut r| {
                        self.lists = serde_json::from_value(
                            r.as_object_mut().unwrap().remove("_lists").unwrap(),
                        )
                        .unwrap();
                        self.rows = serde_json::from_value(
                            r.as_object_mut().unwrap().remove("_rows").unwrap(),
                        )
                        .unwrap();
                        r
                    }))
                }
                Err(oneshot::error::TryRecvError::Empty) => {
                    return Ok(json!({"state":"scanning","job":self.id}));
                }
                Err(_) => self.result = Some(Err(failed())),
            }
        }
        self.result.as_ref().unwrap().clone()
    }
}
fn sources() -> Value {
    let mut sources = Vec::new();
    for r in READERS {
        let path = r.detect();
        let export = path.as_deref().and_then(|dir| r.scan(dir).ok());
        let found = export.is_some();
        let export = export.unwrap_or_default();
        let cues = export.tracks.values().map(|t| t.cues.len()).sum::<usize>();
        sources.push(json!({
        "app":r.app(),"name":r.name(),"path":path,"found":found,
        "tracks":export.tracks.len(),"crates":export.crates.len(),
        "playlists":export.playlists.len(),"cues":cues
        }));
    }
    json!(sources)
}
impl LibraryEngine {
    pub(super) async fn dj_preview(&mut self, m: &str, p: Value) -> R<Value> {
        if m == "dj_sources" {
            return tokio::task::spawn_blocking(sources)
                .await
                .map_err(|_| failed());
        }
        if m == "dj_import_plan" {
            return self
                .dj_job
                .as_mut()
                .filter(|j| p["job"] == j.id)
                .ok_or_else(missing)?
                .poll();
        }
        if let Some(j) = self.dj_job.as_mut()
            && j.result.is_none()
            && j.poll().is_ok_and(|r| r["state"] == "scanning")
        {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "A DJ export is still being read.",
            ));
        }
        let reader = *READERS
            .iter()
            .find(|r| p["app"] == r.app())
            .ok_or_else(bad)?;
        let root = match p.get("path") {
            Some(v) => PathBuf::from(v.as_str().ok_or_else(bad)?),
            None => reader.detect().ok_or_else(missing)?,
        };
        if !root.is_absolute() {
            return Err(bad());
        }
        let songs = self
            .index
            .locations
            .iter()
            .zip(&self.index.library.tracks)
            .map(|(loc, t)| {
                let prep = &t.preparation;
                Song {
                    path: loc.root.join(&loc.relative),
                    id: loc.id.clone(),
                    hash: prep.source_sha256.clone(),
                    audio: prep
                        .extensions
                        .get("audio_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    stamp: json!([loc.size, loc.modified]),
                    has_cues: !prep.manual_cues.is_empty() || !prep.cues.is_empty(),
                }
            })
            .collect();
        let id = data::coordination::token();
        let source = format!("{}:{}", reader.app(), normalized(&root.to_string_lossy()));
        let sole_folder =
            (self.folders.len() == 1).then(|| self.folders.keys().next().unwrap().clone());
        let (send, receive) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let _ = send.send(reader.scan(&root).map(|e| {
                let mut result = plan(e, songs, reader);
                if reader.app() == "engine_dj" {
                    destination(&mut result, sole_folder.as_deref());
                }
                result
            }));
        });
        self.dj_job = Some(Job {
            id: id.clone(),
            receive,
            result: None,
            rows: Vec::new(),
            lists: Vec::new(),
            source,
            pending: None,
            conflicts: vec![],
        });
        Ok(json!({"job":id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dj_preview_version_guard_and_path_normalization() {
        assert_eq!(
            normalized(r"\\?\UNC\Nas\Music\A.wav"),
            normalized(r"\\nas\music\a.wav")
        );
        assert_eq!(normalized(r"\\?\D:\Set\A.wav"), normalized("d:/set/a.wav"));
        let hash = "f".repeat(64);
        let mut e = Export::default();
        for (path, sha) in [("old.wav", Some(hash.clone())), ("other.wav", None)] {
            e.tracks.insert(
                path.into(),
                Track {
                    path: path.into(),
                    audio: Some("same-audio".into()),
                    hash: sha,
                    cues: vec![json!({"position":1.0})],
                    ..Default::default()
                },
            );
        }
        let r = plan(
            e,
            vec![Song {
                id: "one".into(),
                path: "new.wav".into(),
                audio: Some("same-audio".into()),
                hash: Some(hash),
                stamp: Value::Null,
                has_cues: true,
            }],
            &virtualdj::VirtualDj,
        );
        assert_eq!(r["matched"], 2);
        assert_eq!(r["other_version"][0]["path"], "other.wav");
        assert_eq!(r["cues"]["total"], 1);
        assert_eq!(r["cues"]["conflicts"], 1);
    }
    #[test]
    fn reused_filename_does_not_redirect_track_edits_or_playlist_slots() {
        let digest = "a".repeat(64);
        let mut export = Export::default();
        for (path, hash, pos) in [
            ("stale.wav", digest.clone(), 1.0),
            ("other.wav", "c".repeat(64), 2.0),
            ("moved.wav", digest.clone(), 3.0),
            ("version.wav", "b".repeat(64), 4.0),
        ] {
            export.tracks.insert(
                path.into(),
                Track {
                    path: path.into(),
                    hash: Some(hash),
                    audio: (path == "version.wav").then(|| "recording".into()),
                    cues: vec![json!({"position":pos})],
                    ..Default::default()
                },
            );
        }
        export.playlists.push(List {
            name: "Mix".into(),
            paths: ["stale.wav", "other.wav", "stale.wav", "version.wav"]
                .map(String::from)
                .to_vec(),
            note: None,
        });
        let songs = [
            "stale.wav",
            "other.wav",
            "moved.wav",
            "version.wav",
            "audio.wav",
        ]
        .into_iter()
        .map(|path| Song {
            id: path.into(),
            path: path.into(),
            hash: Some(if path == "moved.wav" {
                digest.clone()
            } else {
                "f".repeat(64)
            }),
            audio: (path == "audio.wav").then(|| "recording".into()),
            stamp: Value::Null,
            has_cues: false,
        })
        .collect();
        let r = plan(export, songs, &virtualdj::VirtualDj);
        assert_eq!(r["other_version"].as_array().unwrap().len(), 2);
        assert_eq!(
            r["_lists"][0]["ids"],
            json!(["moved.wav", "moved.wav", "audio.wav"])
        );
        assert_eq!(r["_rows"].as_array().unwrap().len(), 1);
        assert_eq!(r["_rows"][0]["id"], "moved.wav");
        assert_eq!(r["_rows"][0]["cues"][0]["position"], 3.0);
    }

    #[test]
    fn repeated_names_reserve_literal_suffixes_and_fit_utf8_limits() {
        let large = "é".repeat(140);
        let items = ["Mix", "Mix", "Mix (2)", &large, &large].map(|s| List {
            name: s.to_owned(),
            paths: vec![],
            note: None,
        });
        let result = labels(&items);
        assert_eq!(
            &result[..3],
            &[
                ("Mix".to_string(), 1),
                ("Mix (3)".to_string(), 2),
                ("Mix (2)".to_string(), 1)
            ]
        );
        assert!(result.iter().all(|(s, _)| s.len() <= 256));
        assert_ne!(result[3].0, result[4].0);
        let many = (0..1000)
            .map(|i| List {
                name: format!("{large}{i}"),
                paths: vec![],
                note: None,
            })
            .collect::<Vec<_>>();
        let distinct = labels(&many)
            .into_iter()
            .map(|(s, _)| s)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(distinct.len(), many.len());
    }

    #[test]
    fn dj_preview_refuses_dtd() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("database.xml"),r#"<!DOCTYPE x [<!ENTITY name "hidden">]><VirtualDJ_Database>&name;</VirtualDJ_Database>"#).unwrap();
        assert!(virtualdj::VirtualDj.scan(d.path()).is_err())
    }
}
