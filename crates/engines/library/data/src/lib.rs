pub mod batch;
pub mod beat_timeline;
pub mod coordination;
pub mod cue_policy;
pub mod energy_profile;
pub mod engine_api;
pub mod grid_review;
pub mod import_organize;
pub mod key_timeline;
pub mod library_commits;
pub mod library_engine;
pub mod loudness;
pub mod music_annotations;
pub mod music_location;
pub mod playlist_sync_contract;
pub mod show;
pub mod smart_filters;
pub mod song_identity;
pub mod song_registry;
pub mod test_profile;
pub(crate) use library_engine::catalog_shards;
#[cfg(test)]
#[ctor::ctor]
fn isolate_test_profile() {
    test_profile::isolate();
}
pub use library_engine::{
    analysis_queue, artwork, catalog_db, consolidate, genres, media_kind, music_sources, offline,
    preparation, review, storage,
};

use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Preparation {
    pub cue_in: f64,
    pub cue_out: Option<f64>,
    pub bpm: Option<f64>,
    pub beat_offset: Option<f64>,
    #[serde(default)]
    pub stems: Vec<String>,
    #[serde(default)]
    pub schema_version: Option<u32>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub harmonic_key: Option<String>,
    #[serde(default)]
    pub cues: Vec<preparation::Cue>,
    #[serde(default)]
    pub manual_cues: Vec<preparation::Cue>,
    #[serde(default)]
    pub manual_override: bool,
    #[serde(default)]
    pub analysis: Option<preparation::AnalysisInfo>,
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(flatten)]
    pub extensions: std::collections::BTreeMap<String, serde_json::Value>,
}
impl Preparation {
    pub fn validate(&self) -> Result<(), String> {
        if !self.cue_in.is_finite() || self.cue_in < 0.0 {
            return Err("Cue IN must be finite and nonnegative".into());
        }
        if self
            .cue_out
            .is_some_and(|x| !x.is_finite() || x <= self.cue_in)
        {
            return Err("Cue OUT must follow IN".into());
        }
        if self.bpm.is_some_and(|x| !x.is_finite() || x <= 0.0) {
            return Err("BPM must be positive".into());
        }
        if self.beat_offset.is_some_and(|x| !x.is_finite() || x < 0.0) {
            return Err("Beat offset must be nonnegative".into());
        }
        preparation::validate(self)?;
        song_registry::validate_preparation(self)?;
        music_annotations::validate(self)?;
        stem_mix::knobs(self)?;
        energy_profile::validate(self)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    /// Relative to the configured music root; never a remote executable or URL.
    pub path: PathBuf,
    pub title: String,
    pub preparation: Preparation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub folders: Vec<Folder>,
    pub tracks: Vec<usize>,
}
impl Folder {
    /// A branch is browsable when it contains indexed audio, directly or below it.
    /// This also works with cached trees that retain empty filesystem directories.
    pub fn has_tracks(&self) -> bool {
        !self.tracks.is_empty() || self.folders.iter().any(Self::has_tracks)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub tree: Folder,
}

pub fn sidecar(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_os_string();
    p.push(".amp.json");
    p.into()
}

pub fn scan(root: &Path) -> io::Result<Library> {
    scan_mode(root, true)
}
/// Enumerate job inputs without reading audio tags or preparation for every file.
/// Analysis workers reload preparation under the shared lease; these are not playback snapshots.
pub fn scan_job_inputs(root: &Path) -> io::Result<Library> {
    scan_mode(root, false)
}
fn scan_mode(root: &Path, metadata: bool) -> io::Result<Library> {
    let mut library = scan_single(root, metadata)?;
    music_sources::append(root, &mut library, metadata)?;
    Ok(library)
}
fn scan_single(root: &Path, metadata: bool) -> io::Result<Library> {
    let root = root.canonicalize()?;
    song_registry::recover_rollback(&root).map_err(io::Error::other)?;
    song_registry::recover_activation(&root).map_err(io::Error::other)?;
    storage::register(&root);
    if metadata {
        song_registry::refresh_registered_locations(&root).map_err(io::Error::other)?;
    }
    let mut tracks = Vec::new();
    // The legacy path-keyed cache cannot be an authority after ID adoption.
    // Registered reads must use the same validated route as editors and leases.
    let mut catalog = if metadata
        && !song_registry::uses_registered_preparation(&root).map_err(io::Error::other)?
    {
        catalog_db::preparations(&root).map_err(io::Error::other)?
    } else {
        Default::default()
    };
    fn visit(
        dir: &Path,
        root: &Path,
        tracks: &mut Vec<Track>,
        catalog: &mut std::collections::BTreeMap<String, Preparation>,
        metadata: bool,
    ) -> io::Result<Folder> {
        let mut folder = Folder {
            name: dir.file_name().unwrap_or_default().to_string_lossy().into(),
            folders: vec![],
            tracks: vec![],
        };
        let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let ty = entry.file_type()?;
            // Do not follow symlinks, including links outside the root or cyclic directories.
            if ty.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ty.is_dir()
                && (entry.file_name() == "ampdj"
                    || entry.file_name() == ".ampverse"
                    || entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".amp-work-"))
            {
                continue;
            }
            if ty.is_dir() {
                folder
                    .folders
                    .push(visit(&path, root, tracks, catalog, metadata)?);
            } else if ty.is_file() && supported(&path) {
                let key = format!(
                    "tracks/{}.json",
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                );
                let mut preparation = if !metadata {
                    Preparation::default()
                } else if let Some(prep) = catalog.remove(&key) {
                    prep
                } else {
                    preparation::load(&path).map_err(io::Error::other)?
                };
                if metadata {
                    genres::read_embedded(&path, &mut preparation);
                } else if let Ok(stat) = entry.metadata()
                    && let Ok(time) = stat.modified()
                    && let Ok(time) = time.duration_since(std::time::UNIX_EPOCH)
                {
                    preparation.extensions.insert("scan_source_stat".into(),serde_json::json!({"size":stat.len(),"modified_ns":time.as_nanos().to_string()}));
                }
                let content = media_kind::kind(&path, &preparation);
                if content != media_kind::Kind::Music {
                    preparation.extensions.insert(
                        "media_kind_detected".into(),
                        serde_json::json!(content.id()),
                    );
                }
                folder.tracks.push(tracks.len());
                tracks.push(Track {
                    path: path.strip_prefix(root).unwrap().into(),
                    title: preparation
                        .extensions
                        .get("title")
                        .and_then(|v| v.as_str())
                        .filter(|v| !v.trim().is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            path.file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into()
                        }),
                    preparation,
                });
            }
        }
        Ok(folder)
    }
    let tree = visit(&root, &root, &mut tracks, &mut catalog, metadata)?;
    Ok(Library { tracks, tree })
}
fn scan_selected(
    root: &Path,
    files: &std::collections::BTreeSet<PathBuf>,
    metadata: bool,
) -> io::Result<Library> {
    let root = root.canonicalize()?;
    song_registry::recover_rollback(&root).map_err(io::Error::other)?;
    song_registry::recover_activation(&root).map_err(io::Error::other)?;
    storage::register(&root);
    let mut tracks = Vec::new();
    for relative in files {
        if relative.is_absolute()
            || relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(io::Error::other("Invalid selected audio path"));
        }
        let path = root.join(relative).canonicalize()?;
        if !path.starts_with(&root) || !path.is_file() || !supported(&path) {
            return Err(io::Error::other("Selected audio unavailable"));
        }
        let mut preparation = if metadata {
            preparation::load(&path).map_err(io::Error::other)?
        } else {
            Preparation::default()
        };
        if metadata {
            genres::read_embedded(&path, &mut preparation);
        }
        let title = preparation
            .extensions
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into()
            });
        tracks.push(Track {
            path: relative.clone(),
            title,
            preparation,
        });
    }
    let tree = Folder {
        name: "Selected audio".into(),
        folders: vec![],
        tracks: (0..tracks.len()).collect(),
    };
    Ok(Library { tracks, tree })
}
pub fn supported(p: &Path) -> bool {
    p.extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_lowercase().as_str(),
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "m4b" | "aac"
        )
    })
}

/// Component-aware folder selection. Windows folder casing is not significant;
/// Unix libraries retain their native case-sensitive behavior.
pub fn folder_contains(path: &Path, folder: &Path) -> bool {
    if cfg!(windows) {
        let mut parts = path.components();
        folder.components().all(|wanted| {
            parts.next().is_some_and(|part| {
                part.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&wanted.as_os_str().to_string_lossy())
            })
        })
    } else {
        path.starts_with(folder)
    }
}
/// Return the original spelling of the relative portion, without substring-prefix matches.
pub fn relative_folder(path: &Path, root: &Path) -> Option<PathBuf> {
    if !folder_contains(path, root) {
        return music_sources::relative(root, path);
    }
    Some(path.components().skip(root.components().count()).collect())
}

/// Resolve an untrusted playlist entry without escaping the library root.
pub fn resolve(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(io::Error::other("Expected a relative library path"));
    }
    let (root, relative) = music_sources::owner(root, relative)?;
    let requested = root.join(&relative);
    let file = match requested.canonicalize() {
        Ok(file) => file,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && song_registry::uses_registered_preparation(&root)
                    .map_err(io::Error::other)? =>
        {
            let ledger = song_registry::load(&root).map_err(io::Error::other)?;
            let old = relative
                .to_str()
                .ok_or_else(|| io::Error::other("Non-UTF8 library reference"))?
                .replace('\\', "/");
            let current = ledger
                .registry()
                .resolve_path(&old)
                .map_err(io::Error::other)?
                .ok_or_else(|| io::Error::other("Registered song is offline"))?;
            root.join(current).canonicalize()?
        }
        Err(error) => return Err(error),
    };
    if !file.starts_with(root) || !file.is_file() {
        return Err(io::Error::other("Track outside library"));
    }
    Ok(file)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Playlist {
    #[serde(
        default,
        rename = "_amp_song_refs",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub song_references: Vec<song_registry::Reference>,
    #[serde(default)]
    pub companion_available: bool,
    #[serde(default, rename = "_amp_sync", skip_serializing_if = "Option::is_none")]
    pub sync: Option<coordination::Revision>,
    pub version: u32,
    pub name: String,
    pub tracks: Vec<PathBuf>,
}
impl Playlist {
    /// Refresh retained entry identities before path-based editing. In particular,
    /// a newly added file at a reused path must not inherit a retained entry's ID.
    /// This reads only; the next explicit save retains the existing revision guard.
    pub fn refresh_locations(&mut self, root: &Path) -> io::Result<()> {
        if self.tracks.is_empty() && self.song_references.is_empty() {
            return Ok(());
        }
        let mut value = serde_json::to_value(&*self).map_err(io::Error::other)?;
        song_registry::resolve_playlist_document(root, &mut value).map_err(io::Error::other)?;
        *self = serde_json::from_value(value).map_err(io::Error::other)?;
        Ok(())
    }
    pub fn load(path: &Path, root: &Path) -> io::Result<Self> {
        Self::load_members(path, root, &mut Vec::new())
    }
    // Keep paired IDs separate from v1 paths. Only real files enter path validation and song identity.
    pub fn load_members(
        path: &Path,
        root: &Path,
        paired: &mut Vec<(usize, String)>,
    ) -> io::Result<Self> {
        let bytes = if let Some(bytes) = catalog_db::read(path).map_err(io::Error::other)? {
            bytes
        } else {
            fs::read(path)?
        };
        let mut value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if playlist_sync_contract::is_deleted(&value) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "This playlist was deleted",
            ));
        }
        coordination::adopt_legacy(&mut value).map_err(io::Error::other)?;
        song_registry::resolve_playlist_document(root, &mut value).map_err(io::Error::other)?;
        if let Some(extra) = value.get_mut("_amp_server_songs") {
            *paired = serde_json::from_value(extra.take()).map_err(io::Error::other)?;
        }
        let mut list: Self = serde_json::from_value(value).map_err(io::Error::other)?;
        for path in &mut list.tracks {
            *path = PathBuf::from(path.to_string_lossy().replace('\\', "/"));
        }
        if list.version != 1 {
            return Err(io::Error::other("Expected version 1 playlist"));
        }
        for p in &list.tracks {
            resolve(root, p)?;
        }
        Ok(list)
    }
    /// Deletes a saved playlist. A small record stays behind so synced
    /// devices learn of the delete and remove their copies; every reader
    /// treats it as gone. Songs are never touched.
    pub fn delete(path: &Path, root: &Path) -> io::Result<()> {
        let bytes = match catalog_db::read(path).map_err(io::Error::other)? {
            Some(bytes) => bytes,
            None => match fs::read(path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e),
            },
        };
        let mut current: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if playlist_sync_contract::is_deleted(&current) {
            return Ok(());
        }
        coordination::adopt_legacy(&mut current).map_err(io::Error::other)?;
        let library = coordination::library_id(root).map_err(io::Error::other)?;
        let mut tombstone = serde_json::json!({
            "version": 1,
            "name": current["name"],
            "tracks": [],
            playlist_sync_contract::DELETED: {"at": coordination::now().unwrap_or(0)},
        });
        for key in [playlist_sync_contract::OWNER, "_amp_sync"] {
            if let Some(value) = current.get(key) {
                tombstone[key] = value.clone();
            }
        }
        coordination::save_document(path, &tombstone, &library).map_err(io::Error::other)
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        self.save_in_library(
            path,
            path.parent()
                .ok_or_else(|| io::Error::other("Playlist needs a parent"))?,
        )
    }
    pub fn save_in_library(&self, path: &Path, root: &Path) -> io::Result<()> {
        self.save_with_storage(path, root, root)
    }
    /// Resolve songs against the music folder and coordinate writes in storage.
    pub fn save_with_storage(&self, path: &Path, root: &Path, storage: &Path) -> io::Result<()> {
        self.save_members(path, root, storage, &[])
    }
    /// Build the same portable membership and references for a guarded import.
    pub fn import_document(&self, root: &Path) -> io::Result<serde_json::Value> {
        let mut portable = self.clone();
        for path in &mut portable.tracks {
            *path = PathBuf::from(path.to_string_lossy().replace('\\', "/"));
        }
        if portable.version != 1 {
            return Err(io::Error::other("Expected version 1 playlist"));
        }
        let mut proposed = serde_json::to_value(&portable).map_err(io::Error::other)?;
        song_registry::attach_playlist_document(root, &mut proposed).map_err(io::Error::other)?;

        Ok(proposed)
    }
    pub fn save_members(
        &self,
        path: &Path,
        root: &Path,
        storage: &Path,
        paired: &[(usize, String)],
    ) -> io::Result<()> {
        let mut proposed = self.import_document(root)?;
        if !paired.is_empty() {
            proposed["_amp_server_songs"] =
                serde_json::to_value(paired).map_err(io::Error::other)?;
        }
        playlist_source::preserve(path, &mut proposed).map_err(io::Error::other)?;
        let result = (|| {
            let tracks: Vec<PathBuf> =
                serde_json::from_value(proposed["tracks"].clone()).map_err(|e| e.to_string())?;
            for track in &tracks {
                resolve(root, track).map_err(|e| e.to_string())?;
            }
            let library_id = coordination::library_id(storage)?;
            coordination::save_document(path, &proposed, &library_id)
        })();
        result.map_err(|e| {
            io::Error::other(coordination::retain_document(
                path,
                &proposed,
                self.sync.as_ref().map_or("", |r| r.library_id.as_str()),
                e,
            ))
        })
    }
}

pub fn command(name: &str) -> Command {
    // Installed audio tools live beside the app; development can still use PATH.
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.parent().map(|p| {
                p.join(if cfg!(windows) {
                    format!("{name}.exe")
                } else {
                    name.to_owned()
                })
            })
        })
        .filter(|p| p.is_file());
    let executable = bundled.as_deref().unwrap_or_else(|| Path::new(name));
    amp_process::command(executable)
}
pub fn cue_args(prep: &Preparation) -> Result<Vec<String>, String> {
    prep.validate()?;
    let mut args = vec!["-ss".into(), prep.cue_in.to_string()];
    if let Some(end) = prep.cue_out {
        args.extend(["-t".into(), (end - prep.cue_in).to_string()]);
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cues_reject_bad_ranges_and_numbers() {
        for p in [
            Preparation {
                cue_in: -1.,
                ..Default::default()
            },
            Preparation {
                cue_out: Some(0.),
                ..Default::default()
            },
            Preparation {
                bpm: Some(f64::NAN),
                ..Default::default()
            },
        ] {
            assert!(p.validate().is_err());
        }
        assert_eq!(
            cue_args(&Preparation {
                cue_in: 2.,
                cue_out: Some(5.),
                ..Default::default()
            })
            .unwrap(),
            ["-ss", "2", "-t", "3"]
        );
    }
    #[test]
    fn tree_playlist_and_sidecars_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("Albums")).unwrap();
        fs::write(root.join("Albums/a.MP3"), []).unwrap();
        fs::write(root.join("ignore.txt"), []).unwrap();
        let prep = Preparation {
            cue_in: 1.,
            cue_out: Some(3.),
            ..Default::default()
        };
        fs::write(
            sidecar(&root.join("Albums/a.MP3")),
            serde_json::to_vec(&prep).unwrap(),
        )
        .unwrap();
        let library = scan(root).unwrap();
        assert_eq!(library.tracks.len(), 1);
        assert_eq!(library.tree.folders[0].tracks, [0]);
        assert_eq!(library.tracks[0].preparation, prep);
        let list = Playlist {
            song_references: Vec::new(),
            companion_available: false,
            sync: None,
            version: 1,
            name: "Evening".into(),
            tracks: vec!["Albums/a.MP3".into()],
        };
        list.save(&root.join("evening.json")).unwrap();
        assert_eq!(
            Playlist::load(&root.join("evening.json"), root)
                .unwrap()
                .tracks,
            list.tracks
        );
        assert!(resolve(root, Path::new("../outside.mp3")).is_err());
        assert!(resolve(root, &root.join("Albums/a.MP3")).is_err());
        // Deleting leaves a record every reader treats as gone; songs stay.
        let saved = root.join("ampdj/playlists/evening.json");
        list.save_in_library(&saved, root).unwrap();
        Playlist::delete(&saved, root).unwrap();
        let gone = Playlist::load(&saved, root).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
        Playlist::delete(&saved, root).unwrap();
        assert!(root.join("Albums/a.MP3").exists());
    }
    #[test]
    fn windows_playlist_paths_enroll_as_portable_paths() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("Albums")).unwrap();
        fs::write(root.path().join("Albums/a.mp3"), b"fixture").unwrap();
        let file = root.path().join("show.json");
        fs::write(
            &file,
            serde_json::to_vec(
                &serde_json::json!({"version":1,"name":"Show","tracks":["Albums\\a.mp3"]}),
            )
            .unwrap(),
        )
        .unwrap();
        let list = Playlist::load(&file, root.path()).unwrap();
        assert_eq!(list.tracks, vec![PathBuf::from("Albums/a.mp3")]);
        list.save_in_library(&file, root.path()).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(value["tracks"][0], "Albums/a.mp3");
    }
    #[test]
    fn malformed_preparation_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.wav"), []).unwrap();
        fs::write(tmp.path().join("a.wav.amp.json"), "broken").unwrap();
        assert!(scan(tmp.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_escape_or_recurse() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.mp3"), []).unwrap();
        symlink(
            outside.path().join("secret.mp3"),
            root.path().join("link.mp3"),
        )
        .unwrap();
        symlink(root.path(), root.path().join("cycle")).unwrap();
        assert!(scan(root.path()).unwrap().tracks.is_empty());
        assert!(resolve(root.path(), Path::new("link.mp3")).is_err());
    }
}

#[cfg(test)]
mod folder_visibility_tests {
    #[test]
    fn audio_branches_remain_visible_without_removing_empty_or_artwork_folders() {
        let root = tempfile::tempdir().unwrap();
        for folder in ["Empty", "Artwork", "Parent/Album", "audios/Empty"] {
            std::fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        std::fs::write(root.path().join("Artwork/cover.jpg"), b"cover").unwrap();
        std::fs::write(root.path().join("Parent/Album/song.mp3"), b"fixture").unwrap();
        let library = super::scan(root.path()).unwrap();
        assert!(library.tree.has_tracks());
        let visible: Vec<_> = library
            .tree
            .folders
            .iter()
            .filter(|f| f.has_tracks())
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(visible, ["Parent"]);
        assert!(
            library
                .tree
                .folders
                .iter()
                .find(|f| f.name == "Parent")
                .unwrap()
                .folders[0]
                .has_tracks()
        );
        assert!(root.path().join("Empty").is_dir());
        assert!(root.path().join("audios/Empty").is_dir());
        assert_eq!(
            std::fs::read(root.path().join("Artwork/cover.jpg")).unwrap(),
            b"cover"
        );
    }
}

pub mod playlist_import;
pub mod playlist_names;
pub mod playlist_source;
pub mod playlist_text_import;
pub mod playlist_versions;
pub use amp_dj_policy::section_navigation;
pub mod beat_worker_protocol;
pub mod content_advisory;
pub mod edm_sections;
pub mod functional_sections;
pub mod hype_sections;
pub mod memory;
pub mod mix_schedule;
pub mod playlist_learning;
pub mod smart;
pub mod smart_cycle;
pub mod stem_mix;
pub mod transition_plan;
