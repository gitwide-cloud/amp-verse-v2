//! Source playlist slots: missing entries survive without pretending to be audio.
use crate::{
    Library, Playlist,
    playlist_text_import::{Wanted, match_recordings, recording_title},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub const FIELD: &str = "_amp_import";
const MAX_BYTES: usize = 512 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub artist: String,
    pub title: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub reference: Option<crate::song_registry::Reference>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub version: u32,
    pub id: String,
    pub url: String,
    pub auto_fill: bool,
    pub entries: Vec<Entry>,
}
impl Source {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || self.id.is_empty()
            || self.id.len() > 128
            || self.id.chars().any(char::is_control)
            || self.entries.is_empty()
            || self.entries.len() > 1000
        {
            return Err("Imported playlist details are invalid or too large.".into());
        }
        let valid_url = |s: &str| {
            s.is_empty()
                || (s.len() <= 2048
                    && url::Url::parse(s).is_ok_and(|u| {
                        matches!(u.scheme(), "https" | "http")
                            && u.host_str().is_some()
                            && u.username().is_empty()
                            && u.password().is_none()
                    }))
        };
        if !valid_url(&self.url) {
            return Err("Invalid playlist source link.".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        for e in &self.entries {
            if e.id.is_empty()
                || e.id.len() > 128
                || e.id.chars().any(char::is_control)
                || !ids.insert(&e.id)
                || e.title.trim().is_empty()
                || e.title.len() > 2000
                || e.artist.len() > 1000
                || e.version.len() > 1000
                || !valid_url(&e.url)
            {
                return Err("An imported playlist entry is invalid.".into());
            }
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > MAX_BYTES {
            return Err("Imported playlist details exceed the saved-file limit.".into());
        }
        Ok(())
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        self.entries.iter().filter_map(|e| e.path.clone()).collect()
    }
    pub fn missing(&self) -> usize {
        self.entries.iter().filter(|e| e.path.is_none()).count()
    }
    fn wanted(&self) -> Vec<Wanted> {
        self.entries
            .iter()
            .map(|e| Wanted {
                artist: e.artist.clone(),
                title: recording_title(&e.title, &e.version),
            })
            .collect()
    }
    fn match_missing(&mut self, library: &Library) -> usize {
        let matches = match_recordings(library, &self.wanted());
        let mut changed = 0;
        for (entry, matched) in self.entries.iter_mut().zip(matches) {
            if entry.path.is_none()
                && let Some(track) = matched.track.and_then(|i| library.tracks.get(i))
            {
                entry.path = Some(track.path.clone());
                changed += 1;
            }
        }
        changed
    }
}
fn bytes(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = match crate::catalog_db::read(path)? {
        Some(bytes) => bytes,
        None => {
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .map_err(|e| e.to_string())?
                .take(1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            bytes
        }
    };
    if bytes.len() > 1024 * 1024 {
        return Err("Playlist document exceeds 1 MiB.".into());
    }
    Ok(bytes)
}
fn document(path: &Path) -> Result<Value, String> {
    serde_json::from_slice(&bytes(path)?).map_err(|e| e.to_string())
}
pub fn read(path: &Path) -> Result<Option<Source>, String> {
    let doc = document(path)?;
    let Some(value) = doc.get(FIELD) else {
        return Ok(None);
    };
    let source: Source = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    source.validate()?;
    Ok(Some(source))
}
fn write(root: &Path, path: &Path, mut doc: Value, mut source: Source) -> Result<(), String> {
    source.validate()?;
    for audio in source.paths() {
        crate::resolve(root, &audio).map_err(|e| e.to_string())?;
    }
    doc["tracks"] = json!(source.paths());
    crate::song_registry::attach_playlist_document(root, &mut doc)?;
    let references: Vec<crate::song_registry::Reference> = match doc.get("_amp_song_refs") {
        Some(value) => serde_json::from_value(value.clone()).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    if !references.is_empty() && references.len() != source.paths().len() {
        return Err("Imported playlist identity count disagrees with its songs.".into());
    }
    for (entry, reference) in source
        .entries
        .iter_mut()
        .filter(|e| e.path.is_some())
        .zip(references)
    {
        entry.reference = Some(reference);
    }
    source.validate()?;
    doc[FIELD] = serde_json::to_value(&source).map_err(|e| e.to_string())?;
    if serde_json::to_vec(&doc).map_err(|e| e.to_string())?.len() > 1024 * 1024 {
        return Err("Playlist exceeds the saved document limit.".into());
    }
    crate::coordination::save_document(path, &doc, &crate::coordination::library_id(root)?)
}
pub fn create(
    root: &Path,
    name: &str,
    mut source: Source,
    library: &Library,
) -> Result<crate::playlist_import::Saved, String> {
    source.validate()?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 180 {
        return Err("Enter a playlist name of 1–180 characters.".into());
    }
    for existing in crate::catalog_db::playlist_paths(root)?
        .into_iter()
        .filter(|p| managed(p))
    {
        if read(&existing)
            .ok()
            .flatten()
            .is_some_and(|saved| saved.id == source.id)
        {
            return Err(
                "This source import is already saved. Open its playlist or To find list instead."
                    .into(),
            );
        }
    }
    source.match_missing(library);
    let path = root
        .join("ampdj/playlists")
        .join(format!("source-{}.json", uuid::Uuid::new_v4()));
    let tracks = source.paths();
    let list = Playlist {
        song_references: Vec::new(),
        companion_available: false,
        sync: None,
        version: 1,
        name: name.into(),
        tracks: tracks.clone(),
    };
    write(
        root,
        &path,
        serde_json::to_value(list).map_err(|e| e.to_string())?,
        source,
    )?;
    Ok(crate::playlist_import::Saved {
        path,
        name: name.into(),
        added: tracks.len(),
        total: tracks.len(),
    })
}
/// Normal playlist editing preserves source slots, and disables auto-fill if the
/// owner changed the playable order/membership. Revision checks remain in save.
pub(crate) fn preserve(path: &Path, proposed: &mut Value) -> Result<(), String> {
    let doc = match document(path) {
        Ok(doc) => doc,
        Err(error) => {
            if !path.exists() && crate::catalog_db::read(path)?.is_none() {
                return Ok(());
            }
            return Err(error);
        }
    };
    let Some(value) = doc.get(FIELD) else {
        return Ok(());
    };
    let mut source: Source = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    source.validate()?;
    if proposed["tracks"] != doc["tracks"] {
        source.auto_fill = false;
    }
    proposed[FIELD] = serde_json::to_value(source).map_err(|e| e.to_string())?;
    Ok(())
}
fn resolved(root: &Path, path: &Path) -> Result<Option<(Value, Source)>, String> {
    let mut doc = document(path)?;
    if crate::playlist_sync_contract::is_deleted(&doc) {
        return Ok(None);
    }
    let Some(value) = doc.get(FIELD) else {
        return Ok(None);
    };
    let mut source: Source = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    source.validate()?;
    if !source.auto_fill {
        return Ok(None);
    }
    let paths: Vec<PathBuf> =
        serde_json::from_value(doc["tracks"].clone()).map_err(|e| e.to_string())?;
    if paths != source.paths() {
        return Err(
            "Imported playlist was edited; review its missing songs before filling slots.".into(),
        );
    }
    crate::song_registry::resolve_playlist_document(root, &mut doc)?;
    let resolved: Vec<PathBuf> =
        serde_json::from_value(doc["tracks"].clone()).map_err(|e| e.to_string())?;
    if resolved.len() != paths.len() {
        return Err("A saved imported recording needs Library review.".into());
    }
    for (entry, path) in source
        .entries
        .iter_mut()
        .filter(|e| e.path.is_some())
        .zip(resolved)
    {
        entry.path = Some(path);
    }
    Ok(Some((doc, source)))
}
/// Called on ingestion/rescan completion, never on a timer or during rendering.
fn managed(path: &Path) -> bool {
    path.file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("source-"))
        .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
}
#[derive(Default)]
pub struct Reconciled {
    pub filled: usize,
    pub warnings: Vec<String>,
}
pub fn reconcile(root: &Path, library: &Library) -> Result<Reconciled, String> {
    let mut result = Reconciled::default();
    for path in crate::catalog_db::playlist_paths(root)?
        .into_iter()
        .filter(|p| managed(p))
    {
        let attempt = (|| -> Result<usize, String> {
            let Some((doc, mut source)) = resolved(root, &path)? else {
                return Ok(0);
            };
            let count = source.match_missing(library);
            if count > 0 {
                write(root, &path, doc, source)?;
            }
            Ok(count)
        })();
        match attempt {
            Ok(n) => result.filled += n,
            Err(error) => {
                if result.warnings.len() < 50 {
                    result.warnings.push(format!(
                        "Imported playlist {}: {}",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        error
                    ));
                }
            }
        }
    }
    Ok(result)
}
/// Exact binding exists only when the owner pasted a link into this wanted row.
pub fn fill_exact(
    root: &Path,
    import_id: &str,
    row_id: &str,
    audio: &Path,
) -> Result<usize, String> {
    crate::resolve(root, audio).map_err(|e| e.to_string())?;
    let mut changed = 0;
    for path in crate::catalog_db::playlist_paths(root)?
        .into_iter()
        .filter(|p| managed(p))
    {
        let candidate = match document(&path) {
            Ok(doc) => doc,
            Err(_) => continue,
        };
        if candidate[FIELD]["id"].as_str() != Some(import_id) {
            continue;
        }
        let Some((doc, mut source)) = resolved(root, &path)? else {
            continue;
        };
        if source.id != import_id {
            continue;
        }
        let row = source
            .entries
            .iter_mut()
            .find(|e| e.id == row_id)
            .ok_or("The requested playlist position no longer exists.")?;
        if let Some(existing) = &row.path {
            if existing != audio {
                return Err(
                    "This playlist position is already filled. Review it before replacing audio."
                        .into(),
                );
            }
            return Ok(0);
        }
        row.path = Some(audio.into());
        write(root, &path, doc, source)?;
        changed += 1;
    }
    if changed == 0 {
        return Err("Save the imported playlist in Library before filling this position.".into());
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> Source {
        Source {
            version: 1,
            id: "import-test".into(),
            url: "https://example.invalid/list".into(),
            auto_fill: true,
            entries: [
                ("a", "First", "Owned"),
                ("b", "Missing", "Later"),
                ("c", "First", "Owned"),
            ]
            .into_iter()
            .map(|(id, a, t)| Entry {
                id: id.into(),
                artist: a.into(),
                title: t.into(),
                version: String::new(),
                url: String::new(),
                path: None,
                reference: None,
            })
            .collect(),
        }
    }
    #[test]
    fn missing_slot_survives_restart_and_ingestion_fills_original_order_with_repeats() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("First - Owned.mp3"), b"original").unwrap();
        let lib = crate::scan(d.path()).unwrap();
        let saved = create(d.path(), "List", source(), &lib).unwrap();
        assert_eq!(read(&saved.path).unwrap().unwrap().missing(), 1);
        assert_eq!(
            Playlist::load(&saved.path, d.path()).unwrap().tracks.len(),
            2
        );
        std::fs::write(d.path().join("Missing - Later.mp3"), b"new").unwrap();
        let lib = crate::scan(d.path()).unwrap();
        assert_eq!(reconcile(d.path(), &lib).unwrap().filled, 1);
        let list = Playlist::load(&saved.path, d.path()).unwrap();
        assert_eq!(
            list.tracks,
            vec![
                PathBuf::from("First - Owned.mp3"),
                PathBuf::from("Missing - Later.mp3"),
                PathBuf::from("First - Owned.mp3")
            ]
        );
        assert_eq!(read(&saved.path).unwrap().unwrap().missing(), 0);
        assert_eq!(
            std::fs::read(d.path().join("First - Owned.mp3")).unwrap(),
            b"original"
        );
    }
    #[test]
    fn exact_row_fill_does_not_guess_from_a_download_filename_and_manual_edits_freeze_fill() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("First - Owned.mp3"), b"original").unwrap();
        std::fs::write(d.path().join("download.mp3"), b"new").unwrap();
        let lib = crate::scan(d.path()).unwrap();
        let saved = create(d.path(), "List", source(), &lib).unwrap();
        assert_eq!(
            fill_exact(d.path(), "import-test", "b", Path::new("download.mp3")).unwrap(),
            1
        );
        assert_eq!(
            Playlist::load(&saved.path, d.path()).unwrap().tracks[1],
            PathBuf::from("download.mp3")
        );
        let mut edited = source();
        edited.id = "edited-import".into();
        let second = create(d.path(), "Edited", edited, &lib).unwrap();
        let mut list = Playlist::load(&second.path, d.path()).unwrap();
        list.tracks.clear();
        list.save_in_library(&second.path, d.path()).unwrap();
        assert!(!read(&second.path).unwrap().unwrap().auto_fill);
        assert!(fill_exact(d.path(), "different", "b", Path::new("download.mp3")).is_err());
        assert!(
            Playlist::load(&second.path, d.path())
                .unwrap()
                .tracks
                .is_empty()
        );
    }
}

/// Small read-only completion receipts for Downloader; no local audio paths.
pub fn receipts(
    root: &Path,
    requested: &std::collections::BTreeSet<String>,
) -> Result<Value, String> {
    if requested.len() > 128 {
        return Err("Too many pending playlist imports".into());
    }
    let mut rows = Vec::new();
    for path in crate::catalog_db::playlist_paths(root)?
        .into_iter()
        .filter(|p| managed(p))
    {
        if let Ok(Some(source)) = read(&path) {
            if !requested.contains(&source.id) {
                continue;
            }
            rows.push(json!({"id":source.id,"paused":!source.auto_fill,"filled":source.entries.iter().filter(|e|e.path.is_some()).map(|e|e.id.clone()).collect::<Vec<_>>()}));
        }
    }
    Ok(json!(rows))
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    #[test]
    fn malformed_unrelated_list_isolated_from_reconciliation_and_exact_fill() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("First - Owned.mp3"), b"a").unwrap();
        let mut source = Source {
            version: 1,
            id: "recovery".into(),
            url: String::new(),
            auto_fill: true,
            entries: vec![Entry {
                id: "missing".into(),
                artist: "Later".into(),
                title: "Song".into(),
                version: String::new(),
                url: String::new(),
                path: None,
                reference: None,
            }],
        };
        let lib = crate::scan(d.path()).unwrap();
        let saved = create(d.path(), "Recovery", source.clone(), &lib).unwrap();
        let broken = d
            .path()
            .join("ampdj/playlists")
            .join(format!("source-{}.json", uuid::Uuid::new_v4()));
        std::fs::write(broken, b"invalid json").unwrap();
        let report = reconcile(d.path(), &lib).unwrap();
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.filled, 0);
        std::fs::write(d.path().join("download.mp3"), b"download").unwrap();
        assert_eq!(
            fill_exact(d.path(), "recovery", "missing", Path::new("download.mp3")).unwrap(),
            1
        );
        assert_eq!(read(&saved.path).unwrap().unwrap().missing(), 0);
        source.id = "another".into();
        assert!(create(d.path(), "Another", source, &lib).is_ok());
    }
    #[test]
    fn loose_import_reads_are_bounded_before_parsing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("too-large.json");
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(2 * 1024 * 1024).unwrap();
        assert!(read(&p).unwrap_err().contains("1 MiB"));
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    #[test]
    fn receipts_select_requested_imports_beyond_fifty_older_lists() {
        let root = tempfile::tempdir().unwrap();
        let lib = crate::scan(root.path()).unwrap();
        for i in 0..52 {
            let source = Source {
                version: 1,
                id: format!("import-{i}"),
                url: String::new(),
                auto_fill: true,
                entries: vec![Entry {
                    id: "row".into(),
                    artist: "Missing".into(),
                    title: "Song".into(),
                    version: String::new(),
                    url: String::new(),
                    path: None,
                    reference: None,
                }],
            };
            create(root.path(), "Imported", source, &lib).unwrap();
        }
        let requested = ["import-51".to_string()].into_iter().collect();
        let receipts = receipts(root.path(), &requested).unwrap();
        assert_eq!(receipts.as_array().unwrap().len(), 1);
        assert_eq!(receipts[0]["id"], "import-51");
    }
}
