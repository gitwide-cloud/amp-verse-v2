//! Opt-in retention of app-managed podcast downloads, never arbitrary library files.
use crate::{
    bad, failed,
    feed::{Episode, http_url},
    missing,
};
use amp_engine_sdk::ApiError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Clone, Serialize, Deserialize)]
struct Download {
    file: PathBuf,
    id: String,
    title: String,
    saved: u64,
    digest: [u8; 32],
    bytes: u64,
    pinned: bool,
    directory: PathBuf,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Cache {
    enabled: bool,
    days: u32,
    files: Vec<Download>,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            enabled: false,
            days: 30,
            files: vec![],
        }
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn extension(e: &Episode) -> &'static str {
    let path = http_url(&e.url)
        .ok()
        .map(|u| u.path().to_ascii_lowercase())
        .unwrap_or_default();
    if path.ends_with(".wav") || e.mime.contains("wav") {
        "wav"
    } else if path.ends_with(".aac") || e.mime.contains("aac") {
        "aac"
    } else if path.ends_with(".m4a") || path.ends_with(".m4b") || e.mime.contains("mp4") {
        "m4a"
    } else if path.ends_with(".ogg") || e.mime.contains("ogg") {
        "ogg"
    } else if path.ends_with(".opus") || e.mime.contains("opus") {
        "opus"
    } else if path.ends_with(".flac") || e.mime.contains("flac") {
        "flac"
    } else {
        "mp3"
    }
}
pub fn duration_seconds(text: &str) -> f64 {
    let mut value = 0.;
    for part in text.split(':') {
        let Ok(part) = part.trim().parse::<f64>() else {
            return 0.;
        };
        if !part.is_finite() || part < 0. {
            return 0.;
        }
        value = value * 60. + part;
    }
    value.min(7. * 86400.)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
}
pub fn target(dir: &Path, e: &Episode) -> PathBuf {
    if !valid_id(&e.id) {
        return dir.to_owned();
    }
    dir.join(format!("{}.{}", e.id, extension(e)))
}

fn managed(path: &Path, id: &str) -> Result<PathBuf, ApiError> {
    if !valid_id(id)
        || path.file_stem().and_then(|s| s.to_str()) != Some(id)
        || !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("aac" | "m4a" | "ogg" | "opus" | "wav" | "flac" | "mp3")
        )
    {
        return Err(bad());
    }
    let dir = path.parent().ok_or_else(bad)?;
    let meta = fs::symlink_metadata(dir).map_err(|_| missing())?;
    if !meta.is_dir() {
        return Err(bad());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(bad());
        }
    }
    dir.canonicalize().map_err(|_| failed())
}

// SMB modification times may lag writes. Hash streaming audio to detect same-size edits.
fn fingerprint(path: &Path) -> Result<(u64, [u8; 32]), ApiError> {
    if !fs::symlink_metadata(path).map_err(|_| missing())?.is_file() {
        return Err(bad());
    }
    let mut file = fs::File::open(path).map_err(|_| failed())?;
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut file, &mut hash).map_err(|_| failed())?;
    Ok((size, hash.finalize().into()))
}

impl Cache {
    pub(crate) fn digest(&self, id: &str) -> Option<[u8; 32]> {
        self.files.iter().find(|r| r.id == id).map(|r| r.digest)
    }
    pub fn record(&mut self, path: &Path, id: &str, title: &str) -> Result<(), ApiError> {
        let directory = managed(path, id)?;
        let file = PathBuf::from(path.file_name().ok_or_else(bad)?);
        if self.files.iter().any(|r| r.id == id) {
            return if self.contains(path, id) {
                Ok(())
            } else {
                Err(failed())
            };
        }
        let (bytes, digest) = fingerprint(path)?;
        self.files.push(Download {
            file,
            id: id.into(),
            title: title.into(),
            saved: now(),
            digest,
            bytes,
            pinned: false,
            directory,
        });
        Ok(())
    }

    fn index(&self, path: &Path, id: &str) -> Result<usize, ApiError> {
        let directory = managed(path, id)?;
        let i = self
            .files
            .iter()
            .position(|r| {
                r.id == id
                    && r.directory == directory
                    && Some(r.file.as_os_str()) == path.file_name()
            })
            .ok_or_else(missing)?;
        let r = &self.files[i];
        if fingerprint(path)? != (r.bytes, r.digest) {
            return Err(failed());
        }
        Ok(i)
    }
    pub fn contains(&self, path: &Path, id: &str) -> bool {
        self.index(path, id).is_ok()
    }
    pub fn delete(&mut self, path: &Path, id: &str) -> Result<(), ApiError> {
        let i = self.index(path, id)?;
        fs::remove_file(path).map_err(|_| failed())?;
        self.files.remove(i);
        Ok(())
    }
    pub fn purge(&mut self, root: &Path, protected: &[PathBuf]) -> Result<Vec<PathBuf>, ApiError> {
        self.purge_at(root, protected, now())
    }
    fn purge_at(
        &mut self,
        root: &Path,
        protected: &[PathBuf],
        time: u64,
    ) -> Result<Vec<PathBuf>, ApiError> {
        if !self.enabled {
            return Ok(vec![]);
        }
        let protected: Vec<_> = protected
            .iter()
            .map(|p| p.canonicalize().map_err(|_| failed()))
            .collect::<Result<_, _>>()?;
        let mut removed = Vec::new();
        for i in (0..self.files.len()).rev() {
            let r = &self.files[i];
            if r.pinned
                || time.saturating_sub(r.saved) < u64::from(self.days.clamp(1, 3650)) * 86400
                || r.file.file_name() != Some(r.file.as_os_str())
            {
                continue;
            }
            let file = root.join(&r.file);
            if self.index(&file, &r.id).ok() != Some(i)
                || protected.contains(&file.canonicalize().map_err(|_| failed())?)
            {
                continue;
            }
            fs::remove_file(file).map_err(|_| failed())?;
            removed.push(self.files.remove(i).file);
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::parse_feed;
    #[test]
    fn purge_only_expires_unchanged_unpinned_managed_files() {
        let root = tempfile::tempdir().unwrap();
        let mut cache = Cache {
            enabled: true,
            days: 1,
            ..Default::default()
        };
        let mut paths = Vec::new();
        for (i, title) in ["old", "pinned", "loaded", "changed"].iter().enumerate() {
            let id = format!("{i:064x}");
            let path = root.path().join(format!("{id}.mp3"));
            fs::write(&path, b"audio").unwrap();
            cache.record(&path, &id, title).unwrap();
            cache.files[i].saved = 1;
            cache.files[i].pinned = i == 1;
            paths.push(path);
        }
        fs::write(&paths[3], b"other").unwrap();
        let external = root.path().join("untracked.mp3");
        fs::write(&external, b"untracked").unwrap();
        let removed = cache.purge_at(root.path(), &paths[2..3], 86402).unwrap();
        assert_eq!(removed, vec![PathBuf::from(paths[0].file_name().unwrap())]);
        assert!(!paths[0].exists());
        assert!(external.exists());
        assert!(paths[1..].iter().all(|p| p.exists()));
    }
    #[test]
    fn delete_requires_the_original_directory_and_content() {
        let mut cache = Cache::default();
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let id = "a".repeat(64);
        let path = root.path().join(format!("{id}.mp3"));
        let duplicate = other.path().join(format!("{id}.mp3"));
        fs::write(&path, b"audio").unwrap();
        fs::write(&duplicate, b"audio").unwrap();
        cache.record(&path, &id, "episode").unwrap();
        assert!(cache.delete(&duplicate, &id).is_err());
        fs::write(&path, b"other").unwrap();
        assert!(cache.delete(&path, &id).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"other");
        fs::write(&path, b"audio").unwrap();
        cache.delete(&path, &id).unwrap();
        assert!(!path.exists());
        assert!(duplicate.exists());
        assert_eq!(duration_seconds("1:02:03"), 3723.);
        assert_eq!(duration_seconds("NaN"), 0.);
    }
    #[test]
    fn rss_filters_video_deduplicates_and_resolves_audio_urls() {
        let xml = r#"<rss><channel><title>Show</title><item><title>A</title><guid>1</guid><enclosure url="one.mp3" type="audio/mpeg"/></item><item><guid>1</guid><enclosure url="two.mp3" type="audio/mpeg"/></item><item><enclosure url="movie.mp4" type="video/mp4"/></item><item><enclosure url="file:///tmp/audio.mp3" type="audio/mpeg"/></item></channel></rss>"#;
        let f = parse_feed("https://example.com/feed.xml", xml).unwrap();
        assert_eq!(f.episodes.len(), 1);
        assert_eq!(f.episodes[0].url, "https://example.com/one.mp3");
        assert!(parse_feed("https://example.com", "<html/>").is_err());
    }
    #[test]
    fn atom_and_stable_offline_filename() {
        let f=parse_feed("https://example.com/rss",r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Show</title><entry><id>x</id><title>Episode</title><link rel="enclosure" href="https://example.com/audio" type="audio/mp4"/></entry></feed>"#).unwrap();
        assert_eq!(f.episodes.len(), 1);
        assert_eq!(extension(&f.episodes[0]), "m4a");
        let mut changed = f.episodes[0].clone();
        changed.title = "../bad: /title".into();
        let dir = Path::new("downloads");
        assert_eq!(target(dir, &f.episodes[0]), target(dir, &changed));
        assert_eq!(target(dir, &changed).parent(), Some(dir));
    }
}
