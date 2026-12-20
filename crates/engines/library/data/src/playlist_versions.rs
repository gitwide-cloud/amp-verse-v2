//! Versions of one song, for switching a playlist entry between them.
//!
//! A song's versions are the Library songs with the same artist and the same
//! title once version notes ("Live", "Music video", "Remix") are taken off.
//! Versions the Library lacks are listed too, so an app can show them in red;
//! choosing one leaves the entry on its current song, remembers the version
//! that was wanted, and adds a download request for the Downloader. When that
//! version is imported, the entry shows it as ready, and the person switches
//! when they choose.
//!
//! Remembered versions live in `ampdj/playlist-wanted.json` and download
//! requests in `ampdj/download-requests.json`; neither changes the playlist
//! document format, so every app keeps reading playlists as before.

use crate::import_organize::{self, Info};
use crate::playlist_text_import;
use crate::{Library, Track};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const WANTED: &str = "ampdj/playlist-wanted.json";
const REQUESTS: &str = "ampdj/download-requests.json";

/// Versions listed even when the Library has none of them. "" is the original.
pub const COMMON: [&str; 8] = [
    "",
    "Music video",
    "Live",
    "Remix",
    "Acoustic",
    "Radio edit",
    "Extended mix",
    "Clean",
];

/// A song's name split into its parts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Song {
    pub artist: String,
    /// The title without version notes or "feat." credits.
    pub title: String,
    /// The version label; empty for the original.
    pub version: String,
}

impl Song {
    /// Splits "Title (Live)" style names.
    pub fn from_name(artist: &str, title: &str) -> Self {
        let version = import_organize::version(&Info {
            title: title.to_string(),
            ..Default::default()
        })
        .label();
        Self {
            artist: artist.trim().to_string(),
            title: import_organize::clean_title(title).0,
            version,
        }
    }
    /// What to paste into a search box to find this version.
    pub fn search(&self) -> String {
        let name = if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} - {}", self.artist, self.title)
        };
        match self.version.as_str() {
            "" => name,
            "Music video" => format!("{name} (Official Music Video)"),
            v => format!("{name} ({v})"),
        }
    }
    fn key(&self) -> (String, String) {
        (norm(first_artist(&self.artist)), norm(&self.title))
    }
    /// Artist, title and version, normalised: equal for the same recording
    /// however its tags are spelled.
    pub fn identity(&self) -> (String, String, String) {
        let (artist, title) = self.key();
        (artist, title, norm(&self.version))
    }
}

/// Display name for a version label.
pub fn display(version: &str) -> String {
    if version.is_empty() {
        "Original".into()
    } else {
        version.into()
    }
}

fn norm(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .filter(|w| *w != "the")
        .collect::<Vec<_>>()
        .join(" ")
}

fn first_artist(credit: &str) -> &str {
    let lower = credit.to_lowercase();
    let mut end = credit.len();
    for marker in [" feat", " ft.", " featuring", ",", " & ", ";", " x "] {
        if let Some(at) = lower.find(marker) {
            end = end.min(at);
        }
    }
    credit[..end].trim()
}

/// The song a Library track is.
pub fn of(track: &Track) -> Song {
    let (mut artist, mut title) = playlist_text_import::track_artist_title(track);
    // Cold scans retain embedded tags separately from reviewed fields.
    if let Some(tag) = crate::song_identity::tag(&track.preparation, "artist", "TrackArtist")
        .filter(|v| !v.trim().is_empty())
    {
        artist = tag.to_owned();
        if let Some(tag) = crate::song_identity::tag(&track.preparation, "title", "TrackTitle")
            .filter(|v| !v.trim().is_empty())
        {
            title = tag.to_owned();
        }
    }
    let stored = track
        .preparation
        .extensions
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let extension = track
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_string();
    let album = track
        .preparation
        .extensions
        .get("album")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let version = stored.unwrap_or_else(|| {
        import_organize::version(&Info {
            title: title.clone(),
            album,
            extension,
            ..Default::default()
        })
        .label()
    });
    Song {
        artist,
        title: import_organize::clean_title(&title).0,
        version,
    }
}

/// One version of a song, present or not.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    /// Label; empty for the original.
    pub version: String,
    /// Display name ("Original", "Live", …).
    pub label: String,
    /// The Library song with this version, when there is one.
    pub path: Option<PathBuf>,
}

/// Every version of `song`: the ones the Library has first (original at the
/// top), then common versions it lacks. `also` adds a version that should be
/// listed even if uncommon (a remembered wanted version).
pub fn versions(library: &Library, song: &Song, also: Option<&str>) -> Vec<Choice> {
    let key = song.key();
    let mut have: BTreeMap<String, PathBuf> = BTreeMap::new();
    if !key.1.is_empty() {
        for track in &library.tracks {
            let other = of(track);
            if other.key() == key {
                have.entry(other.version)
                    .or_insert_with(|| track.path.clone());
            }
        }
    }
    let mut out: Vec<Choice> = Vec::new();
    // "" sorts first, so the original leads.
    for (version, path) in &have {
        out.push(Choice {
            version: version.clone(),
            label: display(version),
            path: Some(path.clone()),
        });
    }
    let extra = also.filter(|v| !COMMON.contains(v)).into_iter();
    for version in COMMON.into_iter().chain(extra) {
        if !have.contains_key(version) {
            out.push(Choice {
                version: version.into(),
                label: display(version),
                path: None,
            });
        }
    }
    out
}

/// The closest version the Library has to `wanted`: the same version, then
/// the original, then a clean or radio edit, then any.
pub fn similar<'a>(choices: &'a [Choice], wanted: &str) -> Option<&'a Choice> {
    let present = |v: &str| choices.iter().find(|c| c.version == v && c.path.is_some());
    present(wanted)
        .or_else(|| present(""))
        .or_else(|| present("Radio edit"))
        .or_else(|| present("Clean"))
        .or_else(|| choices.iter().find(|c| c.path.is_some()))
}

/// A playlist entry that should be another version once it is in the Library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wanted {
    pub artist: String,
    pub title: String,
    pub version: String,
}

/// Playlist document key → current entry path → the version wanted there.
type WantedFile = BTreeMap<String, BTreeMap<String, Wanted>>;

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn document_key(root: &Path, document: &Path) -> String {
    portable(document.strip_prefix(root).unwrap_or(document))
}

fn read<T: for<'de> Deserialize<'de> + Default>(root: &Path, file: &str) -> T {
    std::fs::read(root.join(file))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Entries of one playlist that are waiting for another version, by path.
pub fn wanted(root: &Path, document: &Path) -> BTreeMap<String, Wanted> {
    read::<WantedFile>(root, WANTED)
        .remove(&document_key(root, document))
        .unwrap_or_default()
}

fn set_wanted(
    root: &Path,
    document: &Path,
    path: &Path,
    wanted: Option<Wanted>,
) -> Result<(), String> {
    let mut all: WantedFile = read(root, WANTED);
    let doc = all.entry(document_key(root, document)).or_default();
    match wanted {
        Some(w) => {
            doc.insert(portable(path), w);
        }
        None => {
            doc.remove(&portable(path));
        }
    }
    all.retain(|_, entries| !entries.is_empty());
    crate::coordination::atomic_write(&root.join(WANTED), &all)
}

/// A song someone asked the Downloader to find.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub artist: String,
    pub title: String,
    pub version: String,
    /// Text to paste into a search box.
    pub search: String,
    /// Seconds since 1970.
    pub added: u64,
    #[serde(default)]
    pub done: bool,
}

/// Download requests, newest first.
pub fn requests(root: &Path) -> Vec<Request> {
    let mut list: Vec<Request> = read(root, REQUESTS);
    list.sort_by_key(|r| std::cmp::Reverse(r.added));
    list
}

/// Adds a request unless the same search is already waiting.
pub fn request(root: &Path, song: &Song) -> Result<Request, String> {
    let mut list: Vec<Request> = read(root, REQUESTS);
    let search = song.search();
    if let Some(open) = list.iter().find(|r| !r.done && r.search == search) {
        return Ok(open.clone());
    }
    let id = crate::coordination::token();
    let added = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let made = Request {
        id: id.chars().take(16).collect(),
        artist: song.artist.clone(),
        title: song.title.clone(),
        version: song.version.clone(),
        search,
        added,
        done: false,
    };
    list.push(made.clone());
    // Keep the list short: drop the oldest finished requests.
    if list.len() > 500 {
        list.sort_by(|a, b| a.done.cmp(&b.done).then(b.added.cmp(&a.added)));
        list.truncate(500);
    }
    crate::coordination::atomic_write(&root.join(REQUESTS), &list)?;
    Ok(made)
}

/// Marks a request done; returns false when there is no such request.
pub fn finish(root: &Path, id: &str) -> Result<bool, String> {
    let mut list: Vec<Request> = read(root, REQUESTS);
    let Some(found) = list.iter_mut().find(|r| r.id == id) else {
        return Ok(false);
    };
    found.done = true;
    crate::coordination::atomic_write(&root.join(REQUESTS), &list)?;
    Ok(true)
}

/// Marks requests done whose version is now in the Library.
pub fn settle_requests(root: &Path, library: &Library) -> Result<usize, String> {
    let mut list: Vec<Request> = read(root, REQUESTS);
    let mut settled = 0;
    for r in list.iter_mut().filter(|r| !r.done) {
        let song = Song {
            artist: r.artist.clone(),
            title: r.title.clone(),
            version: r.version.clone(),
        };
        if versions(library, &song, Some(&r.version))
            .iter()
            .any(|c| c.version == r.version && c.path.is_some())
        {
            r.done = true;
            settled += 1;
        }
    }
    if settled > 0 {
        crate::coordination::atomic_write(&root.join(REQUESTS), &list)?;
    }
    Ok(settled)
}

/// Switches every playlist entry that was waiting for a version the Library
/// now has (the Downloader brought it in). Returns how many entries switched.
pub fn apply_ready(root: &Path, library: &Library) -> Result<usize, String> {
    let all: WantedFile = read(root, WANTED);
    let mut switched = 0;
    for (doc, entries) in all {
        let document = root.join(&doc);
        for (path, wanted) in entries {
            let song = Song {
                artist: wanted.artist.clone(),
                title: wanted.title.clone(),
                version: wanted.version.clone(),
            };
            let ready = versions(library, &song, Some(&wanted.version))
                .into_iter()
                .any(|c| c.version == wanted.version && c.path.is_some());
            if !ready {
                continue;
            }
            let Some(list) = crate::playlist_names::stored(&document, root) else {
                continue;
            };
            if !list.tracks.iter().any(|t| portable(t) == path) {
                // The entry was removed or changed by hand: nothing to switch.
                set_wanted(root, &document, Path::new(&path), None)?;
                continue;
            }
            // The entry's current song may be gone; switch works from the
            // remembered name in that case.
            if matches!(
                switch(root, library, &document, Path::new(&path), &wanted.version),
                Ok(Switched::Now { .. })
            ) {
                switched += 1;
            }
        }
    }
    Ok(switched)
}

/// What switching an entry did.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Switched {
    /// The entry now plays this song.
    Now { path: PathBuf },
    /// The Library lacks that version: the entry stays, the version is
    /// remembered, and the Downloader has a request.
    Requested { request: Request },
}

/// Switches every entry of `path` in the playlist `document` to `version`.
pub fn switch(
    root: &Path,
    library: &Library,
    document: &Path,
    path: &Path,
    version: &str,
) -> Result<Switched, String> {
    let mut list = crate::playlist_names::stored(document, root).ok_or("Playlist not found")?;
    let at = portable(path);
    if !list.tracks.iter().any(|t| portable(t) == at) {
        return Err("That song is not in this playlist".into());
    }
    let song = library
        .tracks
        .iter()
        .find(|t| portable(&t.path) == at)
        .map(of)
        .or_else(|| {
            wanted(root, document).get(&at).map(|w| Song {
                artist: w.artist.clone(),
                title: w.title.clone(),
                version: w.version.clone(),
            })
        })
        .ok_or("This song is not in the Library, so its versions are unknown")?;
    let choices = versions(library, &song, Some(version));
    let choice = choices
        .iter()
        .find(|c| c.version == version)
        .ok_or("Unknown version")?;
    match &choice.path {
        Some(new) => {
            for track in &mut list.tracks {
                if portable(track) == at {
                    *track = new.clone();
                }
            }
            list.save_in_library(document, root)
                .map_err(|e| e.to_string())?;
            set_wanted(root, document, path, None)?;
            // Forward slashes, as playlists store them on every system.
            Ok(Switched::Now {
                path: PathBuf::from(portable(new)),
            })
        }
        None => {
            let want = Song {
                version: version.to_string(),
                ..song
            };
            Ok(Switched::Requested {
                request: self::want(root, document, path, &want)?,
            })
        }
    }
}

/// Remembers that the entry at `path` should become `song` (a version the
/// Library lacks) and asks the Downloader for it.
pub fn want(root: &Path, document: &Path, path: &Path, song: &Song) -> Result<Request, String> {
    let request = request(root, song)?;
    set_wanted(
        root,
        document,
        path,
        Some(Wanted {
            artist: song.artist.clone(),
            title: song.title.clone(),
            version: song.version.clone(),
        }),
    )?;
    Ok(request)
}

/// Forgets a wanted version (the entry was switched by hand).
pub fn forget(root: &Path, document: &Path, path: &Path) -> Result<(), String> {
    set_wanted(root, document, path, None)
}

/// For an entry whose song is gone and whose exact version the Library lacks:
/// the closest version it has, remembering the one wanted.
pub(crate) fn stand_in(
    root: &Path,
    library: &Library,
    document: &Path,
    old: &Path,
    artist: &str,
    title: &str,
) -> Option<PathBuf> {
    let song = Song::from_name(artist, title);
    let choices = versions(library, &song, Some(&song.version));
    let pick = similar(&choices, &song.version)?.path.clone()?;
    if pick == old {
        return None;
    }
    let wanted = (of_path(library, &pick)?.version != song.version).then(|| Wanted {
        artist: song.artist.clone(),
        title: song.title.clone(),
        version: song.version.clone(),
    });
    if wanted.is_some() {
        let _ = request(root, &song);
    }
    let _ = set_wanted(root, document, &pick, wanted);
    Some(pick)
}

fn of_path(library: &Library, path: &Path) -> Option<Song> {
    library.tracks.iter().find(|t| t.path == path).map(of)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Playlist, Preparation};

    fn track(path: &str, artist: &str, title: &str, version: Option<&str>) -> Track {
        let mut preparation = Preparation::default();
        preparation
            .extensions
            .insert("artist".into(), serde_json::json!(artist));
        if let Some(v) = version {
            preparation
                .extensions
                .insert("version".into(), serde_json::json!(v));
        }
        Track {
            path: path.into(),
            title: title.into(),
            preparation,
        }
    }

    fn library(root: &Path, tracks: Vec<Track>) -> Library {
        for t in &tracks {
            let file = root.join(&t.path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"audio").unwrap();
        }
        Library {
            tracks,
            tree: crate::Folder {
                name: String::new(),
                folders: Vec::new(),
                tracks: Vec::new(),
            },
        }
    }

    #[test]
    fn lists_present_versions_then_missing_ones() {
        let root = tempfile::tempdir().unwrap();
        let lib = library(
            root.path(),
            vec![
                track("a.mp3", "Daft Punk", "One More Time", None),
                track(
                    "b.mp3",
                    "Daft Punk feat. Romanthony",
                    "One More Time (Live)",
                    None,
                ),
                track("c.mp3", "Other", "One More Time", None),
            ],
        );
        let song = of(&lib.tracks[0]);
        let choices = versions(&lib, &song, None);
        assert_eq!(choices[0].label, "Original");
        assert_eq!(choices[0].path.as_deref(), Some(Path::new("a.mp3")));
        assert_eq!(choices[1].label, "Live");
        assert_eq!(choices[1].path.as_deref(), Some(Path::new("b.mp3")));
        let video = choices.iter().find(|c| c.label == "Music video").unwrap();
        assert!(video.path.is_none(), "missing versions are listed");
        assert_eq!(
            Song {
                version: "Music video".into(),
                ..song
            }
            .search(),
            "Daft Punk - One More Time (Official Music Video)"
        );
    }

    fn playlist(root: &Path, tracks: &[&str]) -> PathBuf {
        let document = root.join("ampdj/playlists/mix.json");
        std::fs::create_dir_all(document.parent().unwrap()).unwrap();
        Playlist {
            song_references: Vec::new(),
            companion_available: false,
            sync: None,
            version: 1,
            name: "Mix".into(),
            tracks: tracks.iter().map(PathBuf::from).collect(),
        }
        .save_in_library(&document, root)
        .unwrap();
        document
    }

    #[test]
    fn switching_to_a_present_version_changes_the_entry() {
        let root = tempfile::tempdir().unwrap();
        let lib = library(
            root.path(),
            vec![
                track("a.mp3", "Band", "Song", None),
                track("b.mp3", "Band", "Song", Some("Live")),
            ],
        );
        let document = playlist(root.path(), &["a.mp3", "a.mp3"]);
        let done = switch(root.path(), &lib, &document, Path::new("a.mp3"), "Live").unwrap();
        assert_eq!(
            done,
            Switched::Now {
                path: "b.mp3".into()
            }
        );
        let saved = crate::playlist_names::stored(&document, root.path()).unwrap();
        assert_eq!(
            saved.tracks,
            vec![PathBuf::from("b.mp3"), PathBuf::from("b.mp3")]
        );
    }

    #[test]
    fn switching_keeps_the_owner_and_sharing_fields() {
        let root = tempfile::tempdir().unwrap();
        let lib = library(
            root.path(),
            vec![
                track("a.mp3", "Band", "Song", None),
                track("b.mp3", "Band", "Song", Some("Live")),
            ],
        );
        let document = playlist(root.path(), &["a.mp3"]);
        let mut raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&document).unwrap()).unwrap();
        raw["_amp_owner"] = serde_json::json!("phone-1");
        raw["_amp_visibility"] = serde_json::json!("shared");
        std::fs::write(&document, serde_json::to_vec(&raw).unwrap()).unwrap();
        switch(root.path(), &lib, &document, Path::new("a.mp3"), "Live").unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&document).unwrap()).unwrap();
        assert_eq!(saved["_amp_owner"], "phone-1");
        assert_eq!(saved["_amp_visibility"], "shared");
        assert_eq!(saved["tracks"][0], "b.mp3");
    }

    #[test]
    fn a_missing_version_is_remembered_and_requested_then_ready_after_import() {
        let root = tempfile::tempdir().unwrap();
        let mut lib = library(root.path(), vec![track("a.mp3", "Band", "Song", None)]);
        let document = playlist(root.path(), &["a.mp3"]);
        let done = switch(
            root.path(),
            &lib,
            &document,
            Path::new("a.mp3"),
            "Music video",
        )
        .unwrap();
        let Switched::Requested { request } = done else {
            panic!("expected a request")
        };
        assert_eq!(request.search, "Band - Song (Official Music Video)");
        assert_eq!(
            wanted(root.path(), &document)["a.mp3"].version,
            "Music video"
        );
        // Asking again doesn't duplicate the request.
        switch(
            root.path(),
            &lib,
            &document,
            Path::new("a.mp3"),
            "Music video",
        )
        .unwrap();
        assert_eq!(requests(root.path()).len(), 1);
        // The Downloader brings it in.
        lib.tracks.push(track(
            "Band/Song (Music video).mp3",
            "Band",
            "Song (Music video)",
            None,
        ));
        std::fs::create_dir_all(root.path().join("Band")).unwrap();
        std::fs::write(root.path().join("Band/Song (Music video).mp3"), b"audio").unwrap();
        assert_eq!(settle_requests(root.path(), &lib).unwrap(), 1);
        assert!(requests(root.path())[0].done);
        let ready = versions(&lib, &of(&lib.tracks[0]), Some("Music video"));
        assert!(
            ready
                .iter()
                .any(|c| c.version == "Music video" && c.path.is_some())
        );
        // Switching now uses it and forgets the wish.
        switch(
            root.path(),
            &lib,
            &document,
            Path::new("a.mp3"),
            "Music video",
        )
        .unwrap();
        assert!(wanted(root.path(), &document).is_empty());
    }

    #[test]
    fn an_imported_wanted_version_switches_the_playlist_by_itself() {
        let root = tempfile::tempdir().unwrap();
        let mut lib = library(root.path(), vec![track("a.mp3", "Band", "Song", None)]);
        let document = playlist(root.path(), &["a.mp3"]);
        switch(root.path(), &lib, &document, Path::new("a.mp3"), "Live").unwrap();
        assert_eq!(
            apply_ready(root.path(), &lib).unwrap(),
            0,
            "not imported yet"
        );
        lib.tracks
            .push(track("b.mp3", "Band", "Song", Some("Live")));
        std::fs::write(root.path().join("b.mp3"), b"audio").unwrap();
        assert_eq!(apply_ready(root.path(), &lib).unwrap(), 1);
        let saved = crate::playlist_names::stored(&document, root.path()).unwrap();
        assert_eq!(saved.tracks, vec![PathBuf::from("b.mp3")]);
        assert!(wanted(root.path(), &document).is_empty());
    }

    #[test]
    fn a_lost_version_falls_back_to_the_original_and_is_remembered() {
        let root = tempfile::tempdir().unwrap();
        let lib = library(root.path(), vec![track("a.mp3", "Band", "Song", None)]);
        let document = playlist(root.path(), &["a.mp3"]);
        let pick = stand_in(
            root.path(),
            &lib,
            &document,
            Path::new("gone.mp3"),
            "Band",
            "Song (Official Video)",
        )
        .unwrap();
        assert_eq!(pick, PathBuf::from("a.mp3"));
        assert_eq!(
            wanted(root.path(), &document)["a.mp3"].version,
            "Music video"
        );
        assert_eq!(requests(root.path()).len(), 1);
    }
}
