//! Where an imported song goes, and what happens when the server already has
//! the same recording. Pure decisions plus a small tag reader; the server does
//! the file moves.
//!
//! - Titles lose packaging noise ("(Official Audio)", "[Lyrics]") and keep
//!   featured artists separately.
//! - Versions (live, remix, music video, acoustic, …) are separate songs with
//!   a version tag, so a live take never replaces the studio one.
//! - For the same recording and version, the better copy wins: lossless over
//!   lossy, then higher bitrate. Durations must agree within a few seconds.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What we know about one audio or video file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub track: Option<u32>,
    pub year: Option<u32>,
    pub duration: Option<f64>,
    /// Kilobits per second, as the container reports it.
    pub bitrate: Option<u32>,
    pub lossless: bool,
    pub extension: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum Version {
    Original,
    Live,
    MusicVideo,
    /// Remixer name when the title gives one.
    Remix(String),
    Acoustic,
    RadioEdit,
    Extended,
    Instrumental,
    Clean,
    Demo,
}

impl Version {
    /// The tag stored on the song and shown in apps.
    pub fn label(&self) -> String {
        match self {
            Self::Original => String::new(),
            Self::Live => "Live".into(),
            Self::MusicVideo => "Music video".into(),
            Self::Remix(by) if by.is_empty() => "Remix".into(),
            Self::Remix(by) => format!("{by} Remix"),
            Self::Acoustic => "Acoustic".into(),
            Self::RadioEdit => "Radio edit".into(),
            Self::Extended => "Extended mix".into(),
            Self::Instrumental => "Instrumental".into(),
            Self::Clean => "Clean".into(),
            Self::Demo => "Demo".into(),
        }
    }
}

const VIDEO: [&str; 5] = ["mp4", "m4v", "mkv", "webm", "mov"];
const LOSSLESS: [&str; 6] = ["flac", "wav", "aiff", "aif", "alac", "ape"];

/// Bracketed parts that only describe the upload, never the recording.
const NOISE: [&str; 14] = [
    "official audio",
    "official video",
    "official music video",
    "official lyric video",
    "lyric video",
    "lyrics",
    "audio",
    "visualizer",
    "visualiser",
    "hd",
    "hq",
    "4k",
    "explicit",
    "remastered",
];

fn brackets(title: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = title.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (start, c) = chars[i];
        let close = match c {
            '(' => ')',
            '[' => ']',
            _ => {
                i += 1;
                continue;
            }
        };
        if let Some(j) = chars[i + 1..].iter().position(|(_, d)| *d == close) {
            let (end, _) = chars[i + 1 + j];
            out.push((start, end + 1, title[start + 1..end].trim().to_string()));
            i += j + 2;
        } else {
            i += 1;
        }
    }
    out
}

fn words(value: &str) -> String {
    value.to_lowercase().replace(['-', '_'], " ")
}

/// Finds the version from the title, album and file type.
pub fn version(info: &Info) -> Version {
    if VIDEO.contains(&info.extension.to_lowercase().as_str()) {
        return Version::MusicVideo;
    }
    let mut parts: Vec<String> = brackets(&info.title)
        .into_iter()
        .map(|(_, _, s)| words(&s))
        .collect();
    // "Song - Live at Wembley", "Song - Radio Edit"
    if let Some((_, tail)) = info.title.split_once(" - ") {
        parts.push(words(tail));
    }
    let album = words(&info.album);
    for part in &parts {
        if part.contains("official video") || part.contains("music video") || part == "video" {
            return Version::MusicVideo;
        }
        if part.starts_with("live") || part.contains(" live") && !part.contains("deliver") {
            return Version::Live;
        }
        if part.contains("remix")
            || part.ends_with(" mix")
                && !part.contains("radio")
                && !part.contains("extended")
                && !part.contains("original")
        {
            let by = part
                .replace("remix", "")
                .replace(" mix", "")
                .trim()
                .to_string();
            let by = by
                .split_whitespace()
                .map(|w| {
                    let mut c = w.chars();
                    c.next().map_or(String::new(), |f| {
                        f.to_uppercase().collect::<String>() + c.as_str()
                    })
                })
                .collect::<Vec<_>>()
                .join(" ");
            return Version::Remix(by);
        }
        if part.contains("acoustic") || part.contains("unplugged") {
            return Version::Acoustic;
        }
        if part.contains("radio edit")
            || part.contains("radio version")
            || part.contains("single edit")
        {
            return Version::RadioEdit;
        }
        if part.contains("extended") || part.contains("club mix") {
            return Version::Extended;
        }
        if part.contains("instrumental") {
            return Version::Instrumental;
        }
        if part.contains("clean") {
            return Version::Clean;
        }
        if part.contains("demo") {
            return Version::Demo;
        }
    }
    if album.starts_with("live ")
        || album.contains("(live")
        || album.ends_with(" live")
        || album.contains("mtv unplugged")
    {
        return Version::Live;
    }
    Version::Original
}

/// The title without packaging noise, version notes or "feat." credits, and
/// the featured artists separately.
pub fn clean_title(title: &str) -> (String, Vec<String>) {
    let mut featured = Vec::new();
    let mut out = title.to_string();
    for (start, end, inner) in brackets(title).into_iter().rev() {
        let lower = words(&inner);
        let feat = ["feat. ", "feat ", "ft. ", "ft ", "featuring "]
            .iter()
            .find_map(|p| {
                lower
                    .starts_with(p)
                    .then(|| inner[p.len()..].trim().to_string())
            });
        if let Some(names) = feat {
            featured.extend(
                names
                    .split([',', '&'])
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
            );
            out.replace_range(start..end, "");
        } else if NOISE
            .iter()
            .any(|n| lower == *n || lower.starts_with(&format!("{n} ")))
            || is_version_note(&lower)
        {
            out.replace_range(start..end, "");
        }
    }
    // "Title feat. Someone" without brackets
    for marker in [" feat. ", " ft. ", " featuring "] {
        if let Some(at) = out.to_lowercase().find(marker) {
            let names = out[at + marker.len()..].to_string();
            featured.extend(
                names
                    .split([',', '&'])
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
            );
            out.truncate(at);
        }
    }
    if let Some((head, tail)) = out.split_once(" - ")
        && is_version_note(&words(tail))
    {
        out = head.to_string();
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (out, featured)
}

fn is_version_note(lower: &str) -> bool {
    [
        "live",
        "remix",
        " mix",
        "acoustic",
        "unplugged",
        "radio edit",
        "radio version",
        "single edit",
        "extended",
        "instrumental",
        "clean",
        "demo",
        "video",
        "remaster",
    ]
    .iter()
    .any(|w| lower.starts_with(w.trim()) || lower.contains(w))
}

fn normalize(value: &str) -> String {
    let lower = value.to_lowercase().replace('&', " and ");
    let kept: String = lower
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let mut words: Vec<&str> = kept.split_whitespace().collect();
    if words.first() == Some(&"the") && words.len() > 1 {
        words.remove(0);
    }
    words.join(" ")
}

/// Same recording, same version → same key.
pub fn recording_key(info: &Info) -> String {
    let artist = info
        .artist
        .split([',', '&', ';'])
        .next()
        .unwrap_or("")
        .split(" feat")
        .next()
        .unwrap_or("");
    format!(
        "{}|{}|{}",
        normalize(artist),
        normalize(&clean_title(&info.title).0),
        normalize(&version(info).label())
    )
}

/// Higher is better: lossless first, then bitrate.
pub fn quality(info: &Info) -> u32 {
    let lossless = info.lossless || LOSSLESS.contains(&info.extension.to_lowercase().as_str());
    (if lossless { 100_000 } else { 0 }) + info.bitrate.unwrap_or(0).min(99_999)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    /// No copy of this recording and version yet.
    New,
    /// The server's copy is as good or better; don't store the upload.
    KeepExisting(PathBuf),
    /// The upload is better; it takes the existing song's place.
    Replace(PathBuf),
}

/// Durations closer than this are the same recording.
const SAME_LENGTH: f64 = 4.0;

pub fn decide(incoming: &Info, existing: &[(PathBuf, Info)]) -> Decision {
    if incoming.artist.trim().is_empty() || clean_title(&incoming.title).0.is_empty() {
        // Without a title and artist we can't tell; keep it as a new song.
        return Decision::New;
    }
    let key = recording_key(incoming);
    let same = existing.iter().filter(|(_, info)| {
        recording_key(info) == key
            && match (info.duration, incoming.duration) {
                (Some(a), Some(b)) => (a - b).abs() <= SAME_LENGTH,
                _ => false,
            }
    });
    let Some((path, best)) = same.max_by_key(|(_, info)| quality(info)) else {
        return Decision::New;
    };
    if quality(incoming) > quality(best) {
        Decision::Replace(path.clone())
    } else {
        Decision::KeepExisting(path.clone())
    }
}

pub fn safe(value: &str, fallback: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).trim();
    let short: String = trimmed.chars().take(120).collect();
    if short.is_empty() {
        fallback.into()
    } else {
        short
    }
}

/// `AMP Imports/Artist/Album/NN Title (Version).ext`; audio from a music
/// video is `Title (Music video).ext` in the artist's folder.
pub fn organized_path(info: &Info) -> PathBuf {
    let version = version(info);
    let (title, featured) = clean_title(&info.title);
    let mut name = safe(&title, "Untitled");
    if !featured.is_empty() {
        name.push_str(&format!(" (feat. {})", safe(&featured.join(", "), "")));
    }
    let label = version.label();
    if !label.is_empty() {
        name.push_str(&format!(" ({label})"));
    }
    let artist = safe(
        info.artist.split(';').next().unwrap_or(""),
        "Unknown artist",
    );
    let extension = safe(&info.extension.to_lowercase(), "mp3");
    let root = PathBuf::from("AMP Imports");
    // Audio taken from a music video keeps its own tag beside the studio take.
    let album = safe(&info.album, "Singles");
    let number = info
        .track
        .filter(|n| *n > 0 && *n < 1000)
        .map_or(String::new(), |n| format!("{n:02} "));
    root.join(artist)
        .join(album)
        .join(format!("{number}{name}.{extension}"))
}

/// A path next to `wanted` that doesn't exist yet: "Title (2).mp3", …
pub fn free_path(root: &Path, wanted: &Path) -> PathBuf {
    if !root.join(wanted).exists() {
        return wanted.to_path_buf();
    }
    let stem = wanted
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Song");
    let ext = wanted.extension().and_then(|s| s.to_str()).unwrap_or("mp3");
    for n in 2..1000 {
        let candidate = wanted.with_file_name(format!("{stem} ({n}).{ext}"));
        if !root.join(&candidate).exists() {
            return candidate;
        }
    }
    wanted.with_file_name(format!("{stem} ({}).{ext}", crate::coordination::token()))
}

/// Reads tags and audio properties. Missing fields stay empty.
pub fn read(path: &Path) -> Info {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    read_as(path, extension, name)
}

/// Like [`read`] for a file whose own name says nothing (an upload being
/// staged): `extension` and the sender's original `name` stand in for it.
pub fn read_as(path: &Path, extension: &str, name: &str) -> Info {
    let extension = extension.to_lowercase();
    let mut info = Info {
        extension: extension.clone(),
        lossless: LOSSLESS.contains(&extension.as_str()),
        ..Default::default()
    };
    if let Ok(probe) = lofty::probe::Probe::open(path)
        && let Ok(probe) = probe.guess_file_type()
        && let Ok(file) = probe.read()
    {
        read_tags(&file, &mut info);
    }
    if info.title.is_empty() {
        // "Artist - Title.mp3" is the common untagged name.
        let stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        match stem.split_once(" - ") {
            Some((artist, title)) if info.artist.is_empty() => {
                info.artist = artist.trim().to_string();
                info.title = title.trim().to_string();
            }
            _ => info.title = stem.to_string(),
        }
    }
    info
}

fn read_tags(file: &lofty::file::TaggedFile, info: &mut Info) {
    use lofty::{file::AudioFile, file::TaggedFileExt, prelude::Accessor, tag::ItemKey};
    let properties = file.properties();
    let seconds = properties.duration().as_secs_f64();
    info.duration = (seconds > 0.).then_some(seconds);
    info.bitrate = properties.audio_bitrate().or(properties.overall_bitrate());
    if properties.bit_depth().is_some()
        && matches!(
            file.file_type(),
            lofty::file::FileType::Flac | lofty::file::FileType::Wav | lofty::file::FileType::Aiff
        )
    {
        info.lossless = true;
    }
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        info.artist = tag.artist().map(|s| s.to_string()).unwrap_or_default();
        info.title = tag.title().map(|s| s.to_string()).unwrap_or_default();
        info.album = tag.album().map(|s| s.to_string()).unwrap_or_default();
        info.track = tag.track();
        info.year = tag.date().map(|d| u32::from(d.year));
        if info.artist.is_empty() {
            info.artist = tag
                .get_string(ItemKey::AlbumArtist)
                .unwrap_or("")
                .to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(artist: &str, title: &str, duration: f64, bitrate: u32, ext: &str) -> Info {
        Info {
            artist: artist.into(),
            title: title.into(),
            album: "Album".into(),
            duration: Some(duration),
            bitrate: Some(bitrate),
            extension: ext.into(),
            ..Default::default()
        }
    }

    #[test]
    fn titles_lose_packaging_and_keep_featured_artists() {
        assert_eq!(clean_title("Levels (Official Audio)").0, "Levels");
        assert_eq!(clean_title("Song [Lyrics] (HD)").0, "Song");
        assert_eq!(
            clean_title("Gold (feat. Ana & Bo)"),
            ("Gold".into(), vec!["Ana".into(), "Bo".into()])
        );
        assert_eq!(clean_title("Gold ft. Ana").0, "Gold");
        assert_eq!(clean_title("Run (Live at Wembley)").0, "Run");
        assert_eq!(clean_title("Run - Radio Edit").0, "Run");
        assert_eq!(
            clean_title("Love (Is Blind)").0,
            "Love (Is Blind)",
            "real title words stay"
        );
    }

    #[test]
    fn versions_are_recognised() {
        let v = |t: &str| version(&info("A", t, 200., 320, "mp3"));
        assert_eq!(v("Run (Live at Wembley)"), Version::Live);
        assert_eq!(v("Run - Live"), Version::Live);
        assert_eq!(v("Run (Kaskade Remix)"), Version::Remix("Kaskade".into()));
        assert_eq!(v("Run (Acoustic)"), Version::Acoustic);
        assert_eq!(v("Run (Radio Edit)"), Version::RadioEdit);
        assert_eq!(v("Run (Extended Mix)"), Version::Extended);
        assert_eq!(v("Run (Instrumental)"), Version::Instrumental);
        assert_eq!(v("Run (Official Video)"), Version::MusicVideo);
        assert_eq!(v("Run (Official Audio)"), Version::Original);
        assert_eq!(v("Run"), Version::Original);
        assert_eq!(
            version(&info("A", "Run", 200., 0, "mp4")),
            Version::MusicVideo
        );
        let mut live_album = info("A", "Run", 200., 320, "mp3");
        live_album.album = "Live at Red Rocks".into();
        assert_eq!(version(&live_album), Version::Live);
    }

    #[test]
    fn better_copy_wins_and_versions_stay_separate() {
        let existing = vec![
            (
                PathBuf::from("a/run.mp3"),
                info("The Band", "Run", 200., 192, "mp3"),
            ),
            (
                PathBuf::from("a/run-live.mp3"),
                info("The Band", "Run (Live)", 260., 320, "mp3"),
            ),
        ];
        assert_eq!(
            decide(
                &info("Band", "Run (Official Audio)", 201.5, 320, "mp3"),
                &existing
            ),
            Decision::Replace("a/run.mp3".into())
        );
        assert_eq!(
            decide(&info("The Band", "Run", 199., 128, "mp3"), &existing),
            Decision::KeepExisting("a/run.mp3".into())
        );
        assert_eq!(
            decide(&info("The Band", "Run", 200., 900, "flac"), &existing),
            Decision::Replace("a/run.mp3".into()),
            "lossless beats any MP3"
        );
        assert_eq!(
            decide(
                &info("The Band", "Run (Acoustic)", 200., 320, "mp3"),
                &existing
            ),
            Decision::New,
            "a new version is a new song"
        );
        assert_eq!(
            decide(&info("The Band", "Run", 320., 320, "mp3"), &existing),
            Decision::New,
            "a much longer track is a different recording"
        );
        assert_eq!(
            decide(&info("", "", 200., 320, "mp3"), &existing),
            Decision::New
        );
    }

    #[test]
    fn organized_paths() {
        let mut song = info(
            "Daft Punk",
            "One More Time (Official Audio)",
            320.,
            320,
            "MP3",
        );
        song.album = "Discovery".into();
        song.track = Some(1);
        assert_eq!(
            organized_path(&song),
            PathBuf::from("AMP Imports/Daft Punk/Discovery/01 One More Time.mp3")
        );
        let live = Info {
            album: String::new(),
            track: None,
            ..info("A/B", "Run (Live)", 200., 320, "mp3")
        };
        assert_eq!(
            organized_path(&live),
            PathBuf::from("AMP Imports/A_B/Singles/Run (Live).mp3")
        );
        let video = info("Artist", "Run (Official Video)", 200., 0, "mp4");
        assert_eq!(
            organized_path(&video),
            PathBuf::from("AMP Imports/Artist/Album/Run (Music video).mp4")
        );
        let feat = Info {
            album: String::new(),
            ..info("A", "Gold (feat. Bo)", 200., 320, "mp3")
        };
        assert_eq!(
            organized_path(&feat),
            PathBuf::from("AMP Imports/A/Singles/Gold (feat. Bo).mp3")
        );
    }

    #[test]
    fn free_path_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = PathBuf::from("AMP Imports/A/Singles/Run.mp3");
        assert_eq!(free_path(dir.path(), &wanted), wanted);
        std::fs::create_dir_all(dir.path().join("AMP Imports/A/Singles")).unwrap();
        std::fs::write(dir.path().join(&wanted), b"x").unwrap();
        assert_eq!(
            free_path(dir.path(), &wanted),
            PathBuf::from("AMP Imports/A/Singles/Run (2).mp3")
        );
    }

    #[test]
    fn untagged_files_use_the_artist_dash_title_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Some Artist - Some Song.mp3");
        std::fs::write(&path, b"not audio").unwrap();
        let info = read(&path);
        assert_eq!(info.title, "Some Song");
        assert_eq!(info.extension, "mp3");
    }
}
