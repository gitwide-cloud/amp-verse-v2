//! Explicit additional roots. Audio and preparation stay in each originating library.
use crate::{Folder, Library, coordination};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};
const MAX_SOURCES: usize = 128;
pub const PREFIX: &str = "__amp_sources";
pub fn display_name(name: &str) -> String {
    if name == PREFIX {
        "Additional music sources".into()
    } else {
        if let Ok(cached) = cache().read()
            && let Some(source) = cached.values().flatten().find(|source| source.id == name)
        {
            let leaf = source
                .root
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            if let Some(parent) = source.root.parent().and_then(Path::file_name) {
                return format!("{} / {leaf}", parent.to_string_lossy());
            }
        }
        if name.len() > 37
            && name.is_char_boundary(name.len() - 37)
            && name.as_bytes()[name.len() - 37] == b'-'
            && uuid::Uuid::parse_str(&name[name.len() - 36..]).is_ok()
        {
            return name[..name.len() - 37].into();
        }
        name.into()
    }
}
fn cache() -> &'static std::sync::RwLock<std::collections::HashMap<PathBuf, Vec<Source>>> {
    static CACHE: std::sync::OnceLock<
        std::sync::RwLock<std::collections::HashMap<PathBuf, Vec<Source>>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}
fn known(root: &Path) -> Result<Vec<Source>, String> {
    if let Ok(cache) = cache().read()
        && let Some(sources) = cache.get(root)
    {
        return Ok(sources.clone());
    }
    list(root)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub root: PathBuf,
    pub library_id: String,
    /// None includes the folder; Some includes only explicitly selected files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_files: Option<std::collections::BTreeSet<PathBuf>>,
    #[serde(default)]
    pub locations: std::collections::BTreeMap<String, PathBuf>,
}
#[derive(Default, Serialize, Deserialize)]
struct Sources {
    #[serde(default, rename = "_amp_sync", skip_serializing_if = "Option::is_none")]
    sync: Option<coordination::Revision>,
    #[serde(default)]
    sources: Vec<Source>,
}
fn document(root: &Path) -> PathBuf {
    root.join("ampdj/music-sources.json")
}
fn read(root: &Path) -> Result<Sources, String> {
    let file = document(root);
    let bytes = match crate::catalog_db::read(&file)? {
        Some(bytes) => bytes,
        None => match fs::read(&file) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Sources::default()),
            Err(e) => return Err(e.to_string()),
        },
    };
    let list: Sources = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    validate(&list)?;
    Ok(list)
}
fn validate(list: &Sources) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    if list.sources.len() > MAX_SOURCES
        || list.sources.iter().any(|s| {
            s.id.is_empty()
                || s.id.len() > 180
                || s.id.contains(['/', '\\'])
                || s.id == "."
                || s.id == ".."
                || !ids.insert(&s.id)
                || s.library_id.is_empty()
        })
    {
        return Err("Invalid saved music sources; existing music was retained.".into());
    }
    Ok(())
}
pub fn list(root: &Path) -> Result<Vec<Source>, String> {
    let mut sources = read(root)?.sources;
    if !sources.is_empty()
        && let Ok(device) = coordination::device_id()
    {
        for source in &mut sources {
            if let Some(path) = source.locations.get(&device) {
                source.root = path.clone();
            }
        }
    }
    // Server-local mount locations do not modify portable Windows/device paths.
    if let Ok(locations) = std::env::var("AMP_CAST_SOURCE_LOCATIONS") {
        apply_server_locations(&mut sources, &locations)?;
    }
    if let Ok(mut cache) = cache().write() {
        cache.insert(root.into(), sources.clone());
    }
    Ok(sources)
}
fn apply_server_locations(sources: &mut [Source], locations: &str) -> Result<(), String> {
    let mapping: std::collections::BTreeMap<String, PathBuf> =
        serde_json::from_str(locations).map_err(|_| "Invalid AMP_CAST_SOURCE_LOCATIONS mapping")?;
    for source in sources {
        if let Some(path) = mapping.get(&source.library_id) {
            if !path.is_absolute() || !identity_matches(path, &source.library_id) {
                return Err(format!(
                    "Server music mount unavailable or identity changed: {}",
                    source.library_id
                ));
            }
            source.root = path.clone();
        }
    }
    Ok(())
}
fn save(root: &Path, list: &Sources) -> Result<(), String> {
    validate(list)?;
    crate::storage::enroll(root)?;
    coordination::save_document(
        &document(root),
        &serde_json::to_value(list).map_err(|e| e.to_string())?,
        &coordination::library_id(root)?,
    )?;
    if let Ok(mut cached) = cache().write() {
        cached.clear();
    }
    Ok(())
}
fn saved_library_id(root: &Path) -> Option<String> {
    fs::read(root.join("ampdj/library.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value["id"].as_str().map(str::to_owned))
}
pub fn identity_matches(root: &Path, id: &str) -> bool {
    // Older clients must skip selected-file sources rather than scan the entire parent.
    let id = id.strip_prefix("selected:").unwrap_or(id);
    saved_library_id(root).as_deref() == Some(id)
}
pub fn add(root: &Path, folder: &Path) -> Result<Vec<Source>, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let folder = folder.canonicalize().map_err(|e| e.to_string())?;
    if !folder.is_dir() {
        return Err("Select a music folder.".into());
    }
    if crate::folder_contains(&folder, &root) {
        return Err(
            "That folder is already included in the main library, including its subfolders.".into(),
        );
    }
    if root.join(PREFIX).exists() {
        return Err(format!(
            "The reserved folder {PREFIX} already exists in the main library."
        ));
    }
    if crate::song_registry::uses_registered_preparation(&root)? {
        return Err("Additional-source enrollment requires identity ownership migration".into());
    }
    let mut sources = read(&root)?;
    let device = coordination::device_id()?;
    if let Some(source) = sources.sources.iter_mut().find(|source| {
        source.selected_files.is_some()
            && source.locations.get(&device).unwrap_or(&source.root) == &folder
    }) {
        source.selected_files = None;
        source.library_id = source.library_id.trim_start_matches("selected:").to_owned();
        save(&root, &sources)?;
        return list(&root);
    }
    if sources.sources.iter().any(|s| {
        s.selected_files.is_none()
            && crate::folder_contains(&folder, s.locations.get(&device).unwrap_or(&s.root))
    }) {
        return Err("That folder is already included in a music source.".into());
    }
    if sources.sources.len() >= MAX_SOURCES
        && !saved_library_id(&folder)
            .is_some_and(|id| sources.sources.iter().any(|source| source.library_id == id))
    {
        return Err(
            "Music source list is full; remove a source before adding another folder.".into(),
        );
    }
    let library_id = coordination::library_id(&folder)?;
    if let Some(source) = sources
        .sources
        .iter_mut()
        .find(|s| s.library_id == library_id)
    {
        source.locations.insert(device, folder);
    } else {
        let name: String = folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .take(24)
            .collect();
        let id = format!(
            "{}-{library_id}",
            if name.is_empty() { "Music" } else { &name }
        );
        sources.sources.push(Source {
            id,
            root: folder.clone(),
            library_id,
            selected_files: None,
            locations: std::collections::BTreeMap::from([(device, folder)]),
        });
    }
    save(&root, &sources)?;
    list(&root)
}
/// Add one existing audio file as a reference, never copy its audio or scan siblings.
pub fn add_file(root: &Path, file: &Path) -> Result<Vec<Source>, String> {
    add_files(root, &[file.to_owned()])
}
/// Validate the entire explicit selection, then persist source references once.
pub fn add_files(root: &Path, files: &[PathBuf]) -> Result<Vec<Source>, String> {
    if files.is_empty() || files.len() > 1000 {
        return Err("Choose 1–1000 audio files".into());
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let files = files
        .iter()
        .map(|file| {
            let file = file.canonicalize().map_err(|e| e.to_string())?;
            if !file.is_file() || !crate::supported(&file) {
                return Err("Choose supported audio files".into());
            }
            Ok(file)
        })
        .collect::<Result<std::collections::BTreeSet<_>, String>>()?;
    if files.iter().any(|file| !file.starts_with(&root))
        && crate::song_registry::uses_registered_preparation(&root)?
    {
        return Err("Additional-source enrollment requires identity ownership migration".into());
    }
    let device = coordination::device_id()?;
    let mut sources = read(&root)?;
    for file in files {
        if file.starts_with(&root) {
            continue;
        }
        if let Some(source) = sources
            .sources
            .iter_mut()
            .find(|source| file.starts_with(source.locations.get(&device).unwrap_or(&source.root)))
        {
            let base = source.locations.get(&device).unwrap_or(&source.root);
            if let Some(selected) = &mut source.selected_files {
                selected.insert(file.strip_prefix(base).map_err(|e| e.to_string())?.into());
            }
            continue;
        }
        if sources.sources.len() >= MAX_SOURCES {
            return Err("Music source limit reached".into());
        }
        let folder = file.parent().ok_or("Audio file has no parent folder")?;
        let library_id = format!("selected:{}", coordination::library_id(folder)?);
        sources.sources.push(Source {
            id: format!("Selected-{}", library_id.trim_start_matches("selected:")),
            root: folder.into(),
            library_id,
            selected_files: Some(std::collections::BTreeSet::from([file
                .file_name()
                .ok_or("Missing file name")?
                .into()])),
            locations: std::collections::BTreeMap::from([(device.clone(), folder.into())]),
        });
    }
    save(&root, &sources)?;
    list(&root)
}
pub fn remove(root: &Path, id: &str) -> Result<Vec<Source>, String> {
    let mut sources = read(root)?;
    sources.sources.retain(|s| s.id != id);
    save(root, &sources)?;
    list(root)
}
/// Returns the owning library for a virtual source path. No traversal or symlink escape.
pub fn owner(root: &Path, relative: &Path) -> io::Result<(PathBuf, PathBuf)> {
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(io::Error::other("Expected a relative library path"));
    }
    let mut components = relative.components();
    if components.next().is_some_and(|c| c.as_os_str() == PREFIX) {
        let id = components
            .next()
            .ok_or_else(|| io::Error::other("Missing music source"))?;
        let source = known(root)
            .map_err(io::Error::other)?
            .into_iter()
            .find(|s| std::ffi::OsStr::new(&s.id) == id.as_os_str())
            .ok_or_else(|| io::Error::other("Music source is no longer connected"))?;
        let base = source.root.canonicalize()?;
        if !identity_matches(&base, &source.library_id) {
            return Err(io::Error::other(
                "Music source identity changed; reconnect it in Library > Sources.",
            ));
        }
        crate::storage::register(&base);
        Ok((base, components.collect()))
    } else {
        Ok((root.canonicalize()?, relative.into()))
    }
}
pub fn relative(root: &Path, path: &Path) -> Option<PathBuf> {
    for source in known(root).ok()? {
        let base = source.root;
        if crate::folder_contains(path, &base) {
            let tail: PathBuf = path.components().skip(base.components().count()).collect();
            return Some(PathBuf::from(PREFIX).join(source.id).join(tail));
        }
    }
    None
}
/// Useful for existing callers needing an absolute display/drag path. Actual reads still
/// pass through resolve and its containment checks.
pub fn audio_path(root: &Path, path: &Path) -> PathBuf {
    let mut components = path.components();
    if components.next().is_some_and(|c| c.as_os_str() == PREFIX)
        && let Some(id) = components.next()
        && let Ok(sources) = known(root)
        && let Some(source) = sources
            .into_iter()
            .find(|s| std::ffi::OsStr::new(&s.id) == id.as_os_str())
    {
        return source.root.join(components.collect::<PathBuf>());
    }
    root.join(path)
}
pub(crate) fn append(root: &Path, library: &mut Library, metadata: bool) -> io::Result<()> {
    let mut group = Folder {
        name: PREFIX.into(),
        folders: vec![],
        tracks: vec![],
    };
    // scan_single enumerates real entries and rejects symlinks. Canonicalize the
    // roots once, not every song: per-song NAS round trips can stall preparation.
    let base = root.canonicalize()?;
    let mut seen: std::collections::HashSet<_> =
        library.tracks.iter().map(|t| base.join(&t.path)).collect();
    for source in list(root).map_err(io::Error::other)? {
        if !identity_matches(&source.root, &source.library_id) {
            if !metadata {
                return Err(io::Error::other(format!(
                    "Music source unavailable or identity changed: {}. Reconnect it in Library > Sources.",
                    source.root.display()
                )));
            }
            continue;
        }
        let mut extra = match source.selected_files.as_ref().map_or_else(
            || crate::scan_single(&source.root, metadata),
            |selected| crate::scan_selected(&source.root, selected, metadata),
        ) {
            Ok(extra) => extra,
            Err(error) if !metadata => {
                return Err(io::Error::other(format!(
                    "Cannot scan music source {}: {error}",
                    source.root.display()
                )));
            }
            Err(_) => continue,
        };
        let source_base = source.root.canonicalize()?;
        let mut indexes = std::collections::HashMap::new();
        for (old, mut track) in extra.tracks.into_iter().enumerate() {
            let absolute = source_base.join(&track.path);
            if !seen.insert(absolute) {
                continue;
            }
            indexes.insert(old, library.tracks.len());
            track.path = PathBuf::from(PREFIX).join(&source.id).join(track.path);
            library.tracks.push(track);
        }
        fn remap(folder: &mut Folder, indexes: &std::collections::HashMap<usize, usize>) {
            folder.tracks = folder
                .tracks
                .iter()
                .filter_map(|i| indexes.get(i).copied())
                .collect();
            for f in &mut folder.folders {
                remap(f, indexes);
            }
        }
        remap(&mut extra.tree, &indexes);
        extra.tree.name = source.id;
        group.folders.push(extra.tree);
    }
    if !group.folders.is_empty() {
        library.tree.folders.push(group);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn additional_folder_cannot_publish_more_sources_than_can_be_reopened() {
        let root = tempfile::tempdir().unwrap();
        let prior = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        let sources = Sources {
            sync: None,
            sources: (0..MAX_SOURCES)
                .map(|index| Source {
                    id: format!("fixture-{index}"),
                    root: prior.path().into(),
                    library_id: format!("fixture-library-{index}"),
                    selected_files: None,
                    locations: Default::default(),
                })
                .collect(),
        };
        save(root.path(), &sources).unwrap();
        let before = fs::read(document(root.path())).unwrap();
        assert!(add(root.path(), extra.path()).is_err());
        assert!(
            !extra.path().join("ampdj").exists(),
            "rejected addition must not enroll the new folder"
        );
        assert_eq!(fs::read(document(root.path())).unwrap(), before);
        assert_eq!(read(root.path()).unwrap().sources.len(), MAX_SOURCES);
        let mut invalid = read(root.path()).unwrap();
        invalid.sources[1].id = invalid.sources[0].id.clone();
        assert!(save(root.path(), &invalid).is_err());
        assert_eq!(fs::read(document(root.path())).unwrap(), before);
        assert_eq!(read(root.path()).unwrap().sources.len(), MAX_SOURCES);
    }
    #[test]
    fn library_does_not_expose_in_progress_download_audio() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join(".amp-work-123-0");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("converted.mp3"), b"unfinished").unwrap();
        fs::write(root.path().join("finished.mp3"), b"published").unwrap();
        let library = crate::scan(root.path()).unwrap();
        assert_eq!(library.tracks.len(), 1);
        assert_eq!(library.tracks[0].path, Path::new("finished.mp3"));
    }
    #[test]
    fn batch_references_validate_before_commit_and_preserve_audio_and_preparation() {
        let main = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let one = source.path().join("one.wav");
        let two = source.path().join("two.wav");
        let other = source.path().join("other.wav");
        for path in [&one, &two, &other] {
            fs::write(path, b"source audio").unwrap();
        }
        let prep = crate::Preparation {
            manual_override: true,
            cue_in: 4.,
            ..Default::default()
        };
        let sidecar = crate::sidecar(&one);
        fs::write(&sidecar, serde_json::to_vec(&prep).unwrap()).unwrap();
        let before = fs::read(&sidecar).unwrap();
        add_file(main.path(), &one).unwrap();
        let original_id = list(main.path()).unwrap()[0].id.clone();
        assert!(
            add_files(
                main.path(),
                &[two.clone(), source.path().join("missing.wav")]
            )
            .is_err()
        );
        assert_eq!(crate::scan(main.path()).unwrap().tracks.len(), 1);
        add_files(main.path(), &[one.clone(), two.clone()]).unwrap();
        let library = crate::scan(main.path()).unwrap();
        assert_eq!(library.tracks.len(), 2);
        assert_eq!(list(main.path()).unwrap()[0].id, original_id);
        assert_eq!(fs::read(sidecar).unwrap(), before);
        assert_eq!(fs::read(one).unwrap(), b"source audio");
        assert_eq!(fs::read(two).unwrap(), b"source audio");
        assert_eq!(fs::read(other).unwrap(), b"source audio");
    }
    #[test]
    fn selected_file_stays_in_place_survives_reload_and_does_not_import_siblings() {
        let main = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let song = source.path().join("chosen.wav");
        fs::write(&song, b"original audio bytes").unwrap();
        fs::write(source.path().join("other.wav"), b"sibling stays private").unwrap();
        let preparation = crate::Preparation {
            manual_override: true,
            cue_in: 1.5,
            ..Default::default()
        };
        fs::write(
            crate::sidecar(&song),
            serde_json::to_vec(&preparation).unwrap(),
        )
        .unwrap();
        add_file(main.path(), &song).unwrap();
        add_file(main.path(), &song).unwrap();
        cache().write().unwrap().clear();
        let library = crate::scan(main.path()).unwrap();
        assert_eq!(library.tracks.len(), 1);
        assert_eq!(library.tracks[0].preparation.cue_in, 1.5);
        assert!(library.tracks[0].preparation.manual_override);
        assert_ne!(
            list(main.path()).unwrap()[0].library_id,
            coordination::library_id(source.path()).unwrap()
        );
        assert_eq!(
            crate::resolve(main.path(), &library.tracks[0].path).unwrap(),
            song.canonicalize().unwrap()
        );
        assert_eq!(fs::read(&song).unwrap(), b"original audio bytes");
        assert_eq!(list(main.path()).unwrap().len(), 1);
        assert!(
            main.path()
                .read_dir()
                .unwrap()
                .all(|e| e.unwrap().file_name() != "chosen.wav")
        );
        let source_id = list(main.path()).unwrap()[0].id.clone();
        add(main.path(), source.path()).unwrap();
        let expanded = crate::scan(main.path()).unwrap();
        assert_eq!(expanded.tracks.len(), 2);
        assert_eq!(list(main.path()).unwrap()[0].id, source_id);
        assert!(list(main.path()).unwrap()[0].selected_files.is_none());
    }
    #[test]
    fn server_mounts_preserve_portable_sources_and_check_identity() {
        let mount = tempfile::tempdir().unwrap();
        let id = coordination::library_id(mount.path()).unwrap();
        let original = Source {
            id: "portable-source".into(),
            root: PathBuf::from("Windows-path"),
            library_id: id.clone(),
            selected_files: None,
            locations: Default::default(),
        };
        let mut sources = vec![original.clone()];
        let map = serde_json::json!({id.clone(): mount.path()}).to_string();
        apply_server_locations(&mut sources, &map).unwrap();
        assert_eq!(sources[0].root, mount.path());
        assert_eq!(sources[0].locations, original.locations);
        assert_eq!(original.root, PathBuf::from("Windows-path"));
        let bad = serde_json::json!({id: "relative"}).to_string();
        assert!(apply_server_locations(&mut sources, &bad).is_err());
        let other = tempfile::tempdir().unwrap();
        let bad = serde_json::json!({sources[0].library_id.clone(): other.path()}).to_string();
        assert!(apply_server_locations(&mut sources, &bad).is_err());
    }
    #[test]
    fn job_enumeration_does_not_parse_metadata_and_reports_disconnected_sources() {
        let main = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        fs::create_dir_all(extra.path().join("Artist/Album")).unwrap();
        fs::write(extra.path().join("Artist/Album/song.mp3"), b"audio").unwrap();
        fs::write(
            extra.path().join("Artist/Album/song.mp3.amp.json"),
            b"broken preparation",
        )
        .unwrap();
        add(main.path(), extra.path()).unwrap();
        let jobs = crate::scan_job_inputs(main.path()).unwrap();
        assert_eq!(jobs.tracks.len(), 1);
        let mut input = jobs.tracks[0].preparation.clone();
        assert!(input.extensions.remove("scan_source_stat").is_some());
        assert_eq!(input, crate::Preparation::default());
        assert!(crate::scan(extra.path()).is_err());
        fs::rename(
            extra.path().join("ampdj/library.json"),
            extra.path().join("ampdj/library.offline"),
        )
        .unwrap();
        assert!(
            crate::scan_job_inputs(main.path())
                .unwrap_err()
                .to_string()
                .contains("Music source unavailable")
        );
    }
    #[test]
    fn added_roots_persist_combine_and_keep_their_metadata_and_ids() {
        let main = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        fs::write(main.path().join("a.mp3"), b"audio").unwrap();
        fs::create_dir_all(extra.path().join("Rock/Live")).unwrap();
        fs::write(extra.path().join("Rock/Live/b.mp3"), b"audio").unwrap();
        let sources = add(main.path(), extra.path()).unwrap();
        assert_eq!(list(main.path()).unwrap().len(), 1);
        let lib = crate::scan(main.path()).unwrap();
        assert_eq!(lib.tracks.len(), 2);
        assert_eq!(
            crate::scan_job_inputs(main.path())
                .unwrap()
                .tracks
                .iter()
                .map(|t| &t.path)
                .collect::<Vec<_>>(),
            lib.tracks.iter().map(|t| &t.path).collect::<Vec<_>>()
        );
        let b = lib.tracks.iter().find(|t| t.title == "b").unwrap();
        let id = crate::show::song_id(b);
        assert_eq!(
            crate::resolve(main.path(), &b.path).unwrap(),
            extra.path().join("Rock/Live/b.mp3").canonicalize().unwrap()
        );
        let p = crate::Preparation {
            bpm: Some(123.),
            ..Default::default()
        };
        crate::preparation::save(main.path(), &b.path, &p).unwrap();
        assert_eq!(
            crate::scan(extra.path()).unwrap().tracks[0].preparation.bpm,
            Some(123.)
        );
        let refreshed = crate::scan(main.path()).unwrap();
        let b = refreshed.tracks.iter().find(|t| t.title == "b").unwrap();
        assert_eq!(b.preparation.bpm, Some(123.));
        assert_eq!(crate::show::song_id(b), id);
        let mut rules = crate::show::Settings::default().playlists.remove(0);
        rules.folders = vec![b.path.parent().unwrap().into()];
        rules.restrict_folders = true;
        assert!(crate::show::eligible(&rules, b));
        assert!(!crate::show::eligible(&rules, &refreshed.tracks[0]));
        let playlist = crate::Playlist {
            song_references: Vec::new(),
            version: 1,
            name: "Combined".into(),
            tracks: refreshed.tracks.iter().map(|t| t.path.clone()).collect(),
            sync: None,
            companion_available: false,
        };
        let file = main.path().join("ampdj/playlists/combined.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        playlist.save_in_library(&file, main.path()).unwrap();
        assert_eq!(
            crate::Playlist::load(&file, main.path())
                .unwrap()
                .tracks
                .len(),
            2
        );
        crate::catalog_db::compact(main.path()).unwrap();
        assert!(
            crate::catalog_db::read(&document(main.path()))
                .unwrap()
                .is_some()
        );
        assert!(add(main.path(), extra.path()).is_err());
        assert!(add(main.path(), &extra.path().join("Rock")).is_err());
        assert!(
            crate::resolve(
                main.path(),
                &PathBuf::from(PREFIX).join(&sources[0].id).join("../a.mp3")
            )
            .is_err()
        );
        remove(main.path(), &sources[0].id).unwrap();
        assert_eq!(crate::scan(main.path()).unwrap().tracks.len(), 1);
        assert!(extra.path().join("Rock/Live/b.mp3").exists());
    }
    #[test]
    fn disconnected_sources_remain_saved_and_can_be_remapped_without_changing_ids() {
        let main = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        let moved = tempfile::tempdir().unwrap();
        fs::write(main.path().join("main.mp3"), b"audio").unwrap();
        fs::write(extra.path().join("extra.mp3"), b"audio").unwrap();
        let source = add(main.path(), extra.path()).unwrap().remove(0);
        let path = moved.path().join("new-location");
        fs::rename(extra.path(), &path).unwrap();
        assert_eq!(crate::scan(main.path()).unwrap().tracks.len(), 1);
        assert_eq!(list(main.path()).unwrap().len(), 1);
        let connected = add(main.path(), &path).unwrap();
        assert_eq!(connected[0].id, source.id);
        assert_eq!(crate::scan(main.path()).unwrap().tracks.len(), 2);
        assert_eq!(
            read(main.path()).unwrap().sources[0].root,
            source.root,
            "Device remap replaced the shared default path"
        );
        assert_eq!(
            list(main.path()).unwrap()[0].root,
            path.canonicalize().unwrap()
        );
        assert!(add(main.path(), &path).is_err());
    }
}
