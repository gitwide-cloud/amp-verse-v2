//! Playlists follow songs by name. The engine remembers every playlist
//! entry's artist, title and version; when an entry's file is replaced by a
//! better copy, moved, or gone, it assigns the Library song with the same
//! name, using the playlist importer's conservative matching (version
//! qualifiers like Live or Remix must agree, and ambiguous names are left
//! alone).
//!
//! The remembered names live in `ampdj/playlist-names.json`, keyed by song
//! path, and are refreshed each run from the songs that are still present.

use crate::playlist_text_import::{self, Wanted};
use crate::{Library, Playlist};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const INDEX: &str = "ampdj/playlist-names.json";

/// Playlist document field: each entry's song name, keyed by the entry's
/// path. Paths are where a song was; names are what it is, so any device
/// can find its own copy. Saves keep the field (see
/// `playlist_sync_contract::retain_visibility`).
pub const FIELD: &str = "_amp_names";

/// What a playlist entry is: artist, title without version notes, version.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EntryName {
    pub artist: String,
    pub title: String,
    /// Empty for the original.
    #[serde(default)]
    pub version: String,
}

fn raw(document: &Path) -> Option<serde_json::Value> {
    let bytes = match crate::catalog_db::read(document).ok()? {
        Some(bytes) => bytes,
        None => std::fs::read(document).ok()?,
    };
    serde_json::from_slice(&bytes).ok()
}

/// The names stored in a playlist document, by entry path.
pub fn names(document: &Path) -> BTreeMap<String, EntryName> {
    raw(document)
        .and_then(|v| serde_json::from_value(v.get(FIELD)?.clone()).ok())
        .unwrap_or_default()
}

/// Stores the name of every entry whose song is present. Names of missing
/// entries are kept; names of paths no longer in the playlist are dropped.
fn write_names(
    root: &Path,
    document: &Path,
    present: &HashMap<&Path, &crate::Track>,
    background: bool,
) -> Result<bool, String> {
    let Some(mut value) = raw(document) else {
        return Ok(false);
    };
    // Importing a pending phone song must not itself advance the revision
    // of the playlist the phone is about to edit. Its owner saves its names.
    if (background && crate::playlist_sync_contract::owner(&value).is_some())
        || crate::playlist_sync_contract::is_deleted(&value)
    {
        return Ok(false);
    }
    let tracks: Vec<String> = value["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(|s| s.replace('\\', "/")))
        .collect();
    let old: BTreeMap<String, EntryName> = value
        .get(FIELD)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let mut next = BTreeMap::new();
    for path in &tracks {
        let name = present
            .get(Path::new(path))
            .map(|t| {
                let song = crate::playlist_versions::of(t);
                EntryName {
                    artist: song.artist,
                    title: song.title,
                    version: song.version,
                }
            })
            .or_else(|| old.get(path).cloned());
        if let Some(name) = name {
            next.insert(path.clone(), name);
        }
    }
    if next == old {
        return Ok(false);
    }
    crate::coordination::adopt_legacy(&mut value)?;
    value[FIELD] = serde_json::to_value(&next).map_err(|e| e.to_string())?;
    let library = crate::coordination::library_id(root)?;
    crate::coordination::save_document(document, &value, &library)?;
    Ok(true)
}

/// Stores the names of a playlist's entries from this device's Library, right
/// after a save, so the new paths are known by name everywhere.
pub fn remember(root: &Path, document: &Path, library: &Library) -> Result<bool, String> {
    let present: HashMap<&Path, &crate::Track> = library
        .tracks
        .iter()
        .map(|t| (t.path.as_path(), t))
        .collect();
    write_names(root, document, &present, false)
}

/// Opens a playlist on this device: entries whose path isn't here are
/// matched by their stored name, the same version first, else the closest
/// one. Returns the playlist and how many entries were matched by name.
pub fn open(root: &Path, document: &Path, library: &Library) -> Option<(Playlist, usize)> {
    let mut list = stored(document, root)?;
    let names = names(document);
    let here: std::collections::HashSet<&Path> =
        library.tracks.iter().map(|t| t.path.as_path()).collect();
    let mut matched = 0;
    for track in &mut list.tracks {
        if here.contains(track.as_path()) {
            continue;
        }
        let Some(name) = names.get(&portable(track)) else {
            continue;
        };
        let song = crate::playlist_versions::Song {
            artist: name.artist.clone(),
            title: name.title.clone(),
            version: name.version.clone(),
        };
        let choices = crate::playlist_versions::versions(library, &song, Some(&song.version));
        if let Some(path) =
            crate::playlist_versions::similar(&choices, &song.version).and_then(|c| c.path.clone())
        {
            *track = path;
            matched += 1;
        }
    }
    Some((list, matched))
}

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The name a playlist entry is known by: artist and title with its version.
pub fn label(track: &crate::Track) -> Wanted {
    let (artist, mut title) = playlist_text_import::track_artist_title(track);
    if let Some(version) = track
        .preparation
        .extensions
        .get("version")
        .and_then(|v| v.as_str())
    {
        title = playlist_text_import::recording_title(&title, version);
    }
    Wanted { artist, title }
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Entries pointed at a different file.
    pub relinked: usize,
    /// Entries whose file is gone and no single song has their name.
    pub unresolved: usize,
    /// Playlists saved.
    pub playlists: usize,
}

fn load_index(root: &Path) -> BTreeMap<String, (String, String)> {
    std::fs::read(root.join(INDEX))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_index(root: &Path, index: &BTreeMap<String, (String, String)>) -> Result<(), String> {
    crate::coordination::atomic_write(&root.join(INDEX), index)
}

pub(crate) fn stored(document: &Path, root: &Path) -> Option<Playlist> {
    if let Ok(list) = Playlist::load(document, root) {
        return Some(list);
    }
    let bytes = match crate::catalog_db::read(document).ok()? {
        Some(bytes) => bytes,
        None => std::fs::read(document).ok()?,
    };
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if crate::playlist_sync_contract::is_deleted(&value) {
        return None;
    }
    crate::coordination::adopt_legacy(&mut value).ok()?;
    let mut list: Playlist = serde_json::from_value(value).ok()?;
    for track in &mut list.tracks {
        *track = PathBuf::from(portable(track));
    }
    (list.version == 1).then_some(list)
}

/// Relinks every saved playlist. `replaced` maps a retired path to the song
/// that took its place (a better copy in another file type).
pub fn relink(
    root: &Path,
    library: &Library,
    replaced: &[(PathBuf, PathBuf)],
) -> Result<Outcome, String> {
    let present: HashMap<&Path, &crate::Track> = library
        .tracks
        .iter()
        .map(|t| (t.path.as_path(), t))
        .collect();
    let mut index = load_index(root);
    let moved: HashMap<String, &PathBuf> = replaced
        .iter()
        .map(|(old, new)| (portable(old), new))
        .collect();
    let mut outcome = Outcome::default();
    for document in crate::catalog_db::playlist_paths(root)? {
        // A playlist whose song file is gone can't be loaded normally, so the
        // document is read as stored.
        let Some(mut list) = stored(&document, root) else {
            continue;
        };
        let mut changed = false;
        let stored_names = names(&document);
        for track in &mut list.tracks {
            let key = portable(track);
            if let Some(new) = moved.get(&key) {
                *track = (*new).clone();
                outcome.relinked += 1;
                changed = true;
                continue;
            }
            if let Some(song) = present.get(track.as_path()) {
                let name = label(song);
                index.insert(key, (name.artist, name.title));
                continue;
            }
            if crate::resolve(root, track).is_ok_and(|file| file.is_file()) {
                // Present but outside this scan (another music source).
                continue;
            }
            let from_document = || {
                stored_names.get(&key).map(|n| {
                    (
                        n.artist.clone(),
                        playlist_text_import::recording_title(&n.title, &n.version),
                    )
                })
            };
            let Some((artist, title)) = index.get(&key).cloned().or_else(from_document) else {
                outcome.unresolved += 1;
                continue;
            };
            let wanted = Wanted { artist, title };
            let found =
                playlist_text_import::match_recordings(library, std::slice::from_ref(&wanted))
                    .into_iter()
                    .next()
                    .and_then(|m| m.track);
            // No song with this exact name: use the closest version and
            // remember the one the playlist asked for.
            let found = found.map(|i| library.tracks[i].path.clone()).or_else(|| {
                crate::playlist_versions::stand_in(
                    root,
                    library,
                    &document,
                    track,
                    &wanted.artist,
                    &wanted.title,
                )
            });
            match found {
                Some(path) => {
                    *track = path;
                    outcome.relinked += 1;
                    changed = true;
                }
                None => outcome.unresolved += 1,
            }
        }
        // Saving needs every entry to point at a real song; a list with
        // names nobody has yet keeps waiting, unchanged.
        let complete = list
            .tracks
            .iter()
            .all(|t| crate::resolve(root, t).is_ok_and(|f| f.is_file()));
        if changed && complete {
            list.save_in_library(&document, root)
                .map_err(|e| format!("{}: {e}", document.display()))?;
            outcome.playlists += 1;
        }
    }
    // Remember names of songs that took over, too.
    for track in &library.tracks {
        if moved.values().any(|p| **p == track.path) {
            let name = label(track);
            index.insert(portable(&track.path), (name.artist, name.title));
        }
    }
    save_index(root, &index)?;
    // Every playlist keeps its entries' names, so other devices can find
    // their own copies.
    for document in crate::catalog_db::playlist_paths(root)? {
        write_names(root, &document, &present, true)?;
    }
    crate::playlist_versions::settle_requests(root, library)?;
    crate::playlist_versions::apply_ready(root, library)?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(root: &Path, path: &str, artist: &str, version: Option<&str>) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, path.as_bytes()).unwrap();
        let mut p = crate::Preparation::default();
        p.extensions
            .insert("artist".into(), serde_json::json!(artist));
        if let Some(v) = version {
            p.extensions.insert("version".into(), serde_json::json!(v));
        }
        crate::preparation::save(root, Path::new(path), &p).unwrap();
    }

    fn playlist(root: &Path, tracks: &[&str]) -> PathBuf {
        let document = root.join("ampdj/playlists/party.json");
        std::fs::create_dir_all(document.parent().unwrap()).unwrap();
        Playlist {
            song_references: Vec::new(),
            companion_available: false,
            sync: None,
            version: 1,
            name: "Party".into(),
            tracks: tracks.iter().map(PathBuf::from).collect(),
        }
        .save_in_library(&document, root)
        .unwrap();
        document
    }

    #[test]
    fn import_preserves_the_phone_base_and_can_name_legacy_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        song(root, "One.mp3", "Artist", None);
        let library = crate::scan(root).unwrap();
        let doc = playlist(root, &["One.mp3"]);
        let mut data = raw(&doc).unwrap();
        data.as_object_mut().unwrap().remove(FIELD);
        data[crate::playlist_sync_contract::OWNER] = serde_json::json!("pixel");
        let id = crate::coordination::library_id(root).unwrap();
        crate::coordination::save_document(&doc, &data, &id).unwrap();
        let before = raw(&doc).unwrap();
        let legacy = doc.with_file_name("legacy.json");
        std::fs::write(
            &legacy,
            r#"{"name":"Old","tracks":["One.mp3"],"version":1,"companion_available":false}"#,
        )
        .unwrap();
        relink(root, &library, &[]).unwrap();
        assert_eq!(raw(&doc).unwrap(), before);
        assert_eq!(names(&legacy)["One.mp3"].artist, "Artist");
    }
    #[test]
    fn entries_follow_their_song_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        song(root, "Old/Run.mp3", "The Band", None);
        song(root, "Old/Run (Live).mp3", "The Band", Some("Live"));
        song(root, "Old/Walk.mp3", "The Band", None);
        let document = playlist(root, &["Old/Run.mp3", "Old/Run (Live).mp3", "Old/Walk.mp3"]);
        // First run learns the names.
        let first = relink(root, &crate::scan(root).unwrap(), &[]).unwrap();
        assert_eq!(first, Outcome::default());

        // Run moves and becomes a FLAC elsewhere.
        std::fs::remove_file(root.join("Old/Run.mp3")).unwrap();
        song(
            root,
            "AMP Imports/The Band/Singles/Run.flac",
            "The Band",
            None,
        );
        let outcome = relink(root, &crate::scan(root).unwrap(), &[]).unwrap();
        assert_eq!(
            (outcome.relinked, outcome.unresolved, outcome.playlists),
            (1, 0, 1)
        );
        let list = Playlist::load(&document, root).unwrap();
        assert_eq!(
            list.tracks,
            [
                PathBuf::from("AMP Imports/The Band/Singles/Run.flac"),
                PathBuf::from("Old/Run (Live).mp3"),
                PathBuf::from("Old/Walk.mp3")
            ],
            "the live take is untouched; it is a different recording"
        );

        // Walk disappears and no song has its name: the list waits unchanged.
        std::fs::remove_file(root.join("Old/Walk.mp3")).unwrap();
        let outcome = relink(root, &crate::scan(root).unwrap(), &[]).unwrap();
        assert_eq!(
            (outcome.relinked, outcome.unresolved, outcome.playlists),
            (0, 1, 0)
        );
        // When a song with that name arrives, the entry follows it.
        song(root, "New/Walk.mp3", "The Band", None);
        let outcome = relink(root, &crate::scan(root).unwrap(), &[]).unwrap();
        assert_eq!((outcome.relinked, outcome.playlists), (1, 1));
        assert_eq!(
            Playlist::load(&document, root).unwrap().tracks[2],
            PathBuf::from("New/Walk.mp3")
        );
    }

    #[test]
    fn names_are_stored_and_another_library_opens_the_playlist_by_name() {
        let root = tempfile::tempdir().unwrap();
        song(root.path(), "Server/Song.mp3", "Band", Some("Live"));
        let document = playlist(root.path(), &["Server/Song.mp3"]);
        let library = crate::scan(root.path()).unwrap();
        relink(root.path(), &library, &[]).unwrap();
        let stored = names(&document);
        assert_eq!(
            stored["Server/Song.mp3"],
            EntryName {
                artist: "Band".into(),
                title: "Song".into(),
                version: "Live".into()
            }
        );
        // The same playlist on a device whose files are elsewhere.
        let other = tempfile::tempdir().unwrap();
        song(other.path(), "Phone/Song.mp3", "Band", None);
        song(other.path(), "Phone/Song (Live).mp3", "Band", Some("Live"));
        let local = crate::scan(other.path()).unwrap();
        let (list, matched) = open(root.path(), &document, &local).unwrap();
        assert_eq!(matched, 1);
        assert_eq!(list.tracks, vec![PathBuf::from("Phone/Song (Live).mp3")]);
    }

    #[test]
    fn a_save_on_another_device_records_names_for_its_paths() {
        let root = tempfile::tempdir().unwrap();
        song(root.path(), "Server/Song.mp3", "Band", None);
        let document = playlist(root.path(), &["Server/Song.mp3"]);
        relink(root.path(), &crate::scan(root.path()).unwrap(), &[]).unwrap();
        // This device saved its own path for the song.
        song(root.path(), "PC/Song.mp3", "Band", None);
        let mut list = stored(&document, root.path()).unwrap();
        list.tracks = vec![PathBuf::from("PC/Song.mp3")];
        list.save_in_library(&document, root.path()).unwrap();
        assert!(remember(root.path(), &document, &crate::scan(root.path()).unwrap()).unwrap());
        let stored = names(&document);
        assert_eq!(stored.len(), 1, "names follow the playlist's current paths");
        assert_eq!(stored["PC/Song.mp3"].title, "Song");
    }

    #[test]
    fn replaced_songs_are_swapped_directly() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        song(root, "a.mp3", "A", None);
        song(root, "b.flac", "B", None);
        let document = playlist(root, &["a.mp3"]);
        let library = crate::scan(root).unwrap();
        let outcome = relink(root, &library, &[("a.mp3".into(), "b.flac".into())]).unwrap();
        assert_eq!(outcome.relinked, 1);
        assert_eq!(
            Playlist::load(&document, root).unwrap().tracks,
            [PathBuf::from("b.flac")]
        );
    }
}
