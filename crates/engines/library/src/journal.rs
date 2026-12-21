//! Opt-in library file edits. Backups are private to the engine profile.
use crate::{bad, failed, missing};
use amp_engine_sdk::ApiError;
use amp_library_data::import_organize;
use lofty::{
    config::WriteOptions,
    prelude::*,
    tag::{Tag, TagType},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};

#[derive(Serialize, Deserialize)]
struct Entry {
    root: PathBuf,
    old: PathBuf,
    new: PathBuf,
    before: String,
    after: String,
    prior_tags: Option<Value>,
}

fn digest(path: &Path) -> Result<String, ApiError> {
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path).map_err(|_| missing())?;
    io::copy(&mut file, &mut hash).map_err(|_| failed())?;
    Ok(format!("{:x}", hash.finalize()))
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn checked(root: &Path, relative: &Path, create: bool) -> Result<PathBuf, ApiError> {
    if !root.is_absolute()
        || relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(bad());
    }
    let base = fs::symlink_metadata(root).map_err(|_| missing())?;
    if link(&base) || !base.is_dir() {
        return Err(bad());
    }
    let mut path = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let name = part.as_os_str().to_str().ok_or_else(bad)?;
        if name.contains([':', '\\']) || name.ends_with(['.', ' ']) {
            return Err(bad());
        }
        path.push(part);
        let last = parts.peek().is_none();
        match fs::symlink_metadata(&path) {
            Ok(meta)
                if !link(&meta)
                    && if last {
                        meta.is_file() && !create
                    } else {
                        meta.is_dir()
                    } =>
            {
                ()
            }
            Ok(_) => return Err(bad()),
            Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                if !last {
                    fs::create_dir(&path).map_err(|_| failed())?;
                }
            }
            Err(_) => return Err(missing()),
        }
    }
    Ok(path)
}

fn field<'a>(tags: &'a Value, key: &str) -> Option<&'a str> {
    tags[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}
fn destination(source: &Path, tags: &Value) -> Result<PathBuf, ApiError> {
    let mut info = import_organize::read(source);
    if let Some(title) = field(tags, "title") {
        info.title = title.into();
    }
    if let Some(version) = field(tags, "version")
        && !info.title.to_lowercase().contains(&version.to_lowercase())
    {
        info.title.push_str(&format!(" ({version})"));
    }
    if let Some(artist) = field(tags, "album_artist").or_else(|| field(tags, "artist")) {
        info.artist = artist.into();
    }
    if let Some(album) = field(tags, "album") {
        info.album = album.into();
    }
    if let Some(n) = tags["track"]
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| field(tags, "track")?.split('/').next()?.parse().ok())
    {
        info.track = Some(n);
    }
    let organized = import_organize::organized_path(&info);
    Ok(Path::new("Music").join(
        organized
            .strip_prefix("AMP Imports")
            .map_err(|_| failed())?,
    ))
}
fn write_tags(path: &Path, tags: &Value) -> Result<(), ApiError> {
    let file = lofty::read_from_path(path).map_err(|_| failed())?;
    // WAV INFO cannot hold MusicBrainz identifiers. Use WAV's ID3 chunk.
    let kind = if file.file_type() == lofty::file::FileType::Wav {
        TagType::Id3v2
    } else {
        file.primary_tag_type()
    };
    let mut tag = file.tag(kind).cloned().unwrap_or_else(|| Tag::new(kind));
    for (name, key) in [
        ("title", ItemKey::TrackTitle),
        ("artist", ItemKey::TrackArtist),
        ("album", ItemKey::AlbumTitle),
        ("album_artist", ItemKey::AlbumArtist),
        ("track", ItemKey::TrackNumber),
        ("mbid", ItemKey::MusicBrainzRecordingId),
        ("release_mbid", ItemKey::MusicBrainzReleaseId),
        ("artist_mbid", ItemKey::MusicBrainzArtistId),
        ("genre", ItemKey::Genre),
    ] {
        if let Some(value) = field(tags, name)
            && !tag.insert_text(key, value.to_owned())
        {
            return Err(bad());
        }
    }
    if let Some(n) = tags["track"].as_u64() {
        tag.set_track(n.try_into().map_err(|_| bad())?);
    }
    tag.save_to_path(path, WriteOptions::default())
        .map_err(|_| failed())
}
fn staged(original: &Path, target: &Path) -> Result<NamedTempFile, ApiError> {
    let ext = target
        .extension()
        .and_then(|s| s.to_str())
        .ok_or_else(bad)?;
    let mut file = Builder::new()
        .suffix(&format!(".{ext}"))
        .tempfile_in(target.parent().ok_or_else(bad)?)
        .map_err(|_| failed())?;
    let mut src = fs::File::open(original).map_err(|_| missing())?;
    io::copy(&mut src, &mut file).map_err(|_| failed())?;
    Ok(file)
}

// Refuse to undo over a later edit. For a rename, publish the verified copy
// before retiring the old name. For in-place edits replace atomically.
fn publish(
    stage: NamedTempFile,
    source: &Path,
    target: &Path,
    expected: &str,
) -> Result<(), ApiError> {
    stage.as_file().sync_all().map_err(|_| failed())?;
    if digest(source)? != expected || link(&fs::symlink_metadata(source).map_err(|_| missing())?) {
        return Err(failed());
    }
    if source == target {
        stage.persist(source).map_err(|_| failed())?;
    } else {
        stage.persist_noclobber(target).map_err(|_| failed())?;
        fs::remove_file(source).map_err(|_| failed())?;
    }
    Ok(())
}
fn latest(dir: &Path) -> Result<u64, ApiError> {
    let meta = fs::symlink_metadata(dir).map_err(|_| missing())?;
    if link(&meta) || !meta.is_dir() {
        return Err(bad());
    }
    let mut last = 0;
    for entry in fs::read_dir(dir).map_err(|_| missing())? {
        let path = entry.map_err(|_| failed())?.path();
        if path.extension().is_some_and(|s| s == "json")
            && let Some(n) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<u64>().ok())
        {
            last = last.max(n);
        }
    }
    Ok(last)
}
pub(super) fn apply(
    profile: &Path,
    root: &Path,
    relative: &Path,
    tags: &Value,
    write: bool,
    organize: bool,
) -> Result<PathBuf, ApiError> {
    let source = checked(root, relative, false)?;
    if !write && !organize {
        return Ok(relative.to_owned());
    }
    let new = if organize {
        destination(&source, tags)?
    } else {
        relative.to_owned()
    };
    let target = if new == relative {
        source.clone()
    } else {
        checked(root, &new, true)?
    };
    if source == target && !write {
        return Ok(new);
    }
    let dir = profile.join("file-journal");
    fs::create_dir_all(profile).map_err(|_| failed())?;
    match fs::create_dir(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(failed()),
    }
    let n = latest(&dir)?.checked_add(1).ok_or_else(failed)?;
    let mut original = NamedTempFile::new_in(&dir).map_err(|_| failed())?;
    io::copy(
        &mut fs::File::open(&source).map_err(|_| missing())?,
        &mut original,
    )
    .map_err(|_| failed())?;
    original.as_file().sync_all().map_err(|_| failed())?;
    let stage = staged(original.path(), &target)?;
    if write {
        write_tags(stage.path(), tags)?;
    }
    let entry = Entry {
        root: root.to_owned(),
        old: relative.to_owned(),
        new: new.clone(),
        before: digest(original.path())?,
        after: digest(stage.path())?,
        prior_tags: if source == target {
            Some(super::analysis::snapshot(
                &amp_library_data::preparation::load(&source).map_err(|_| failed())?,
            ))
        } else {
            None
        },
    };
    let mut record = NamedTempFile::new_in(&dir).map_err(|_| failed())?;
    serde_json::to_writer(&mut record, &entry).map_err(|_| failed())?;
    record.as_file().sync_all().map_err(|_| failed())?;
    let backup = dir.join(format!("{n}.bin"));
    let row = dir.join(format!("{n}.json"));
    original.persist_noclobber(&backup).map_err(|_| failed())?;
    if record.persist_noclobber(&row).is_err() {
        let _ = fs::remove_file(backup);
        return Err(failed());
    }
    if let Err(e) = publish(stage, &source, &target, &entry.before) {
        if digest(&source).is_ok_and(|hash| hash == entry.before)
            && (source == target || !target.exists())
        {
            let _ = fs::remove_file(row);
            let _ = fs::remove_file(backup);
        }
        return Err(e);
    }
    Ok(new)
}

pub(super) fn undo(profile: &Path) -> Result<(PathBuf, PathBuf, PathBuf), ApiError> {
    let dir = profile.join("file-journal");
    let n = latest(&dir)?;
    if n == 0 {
        return Err(missing());
    }
    let row = checked(profile, Path::new(&format!("file-journal/{n}.json")), false)?;
    let backup = checked(profile, Path::new(&format!("file-journal/{n}.bin")), false)?;
    let e: Entry = serde_json::from_reader(fs::File::open(&row).map_err(|_| missing())?)
        .map_err(|_| failed())?;
    let source = checked(&e.root, &e.new, false)?;
    let target = checked(&e.root, &e.old, e.new != e.old)?;
    let stage = staged(&backup, &target)?;
    if digest(stage.path())? != e.before {
        return Err(failed());
    }
    publish(stage, &source, &target, &e.after)?;
    if let Some(tags) = e.prior_tags {
        super::analysis::restore_tags(&target, &e.root, &e.old, &tags)?;
    }
    fs::remove_file(row).map_err(|_| failed())?;
    fs::remove_file(backup).map_err(|_| failed())?;
    Ok((e.root, e.new, e.old))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn audio() -> Vec<u8> {
        let mut bytes=b"RIFF\x24\x02\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x44\xac\x00\x00\x88\x58\x01\x00\x02\x00\x10\x00data\x00\x02\x00\x00".to_vec();
        bytes.resize(44 + 512, 0);
        bytes
    }

    #[test]
    fn rename_tag_and_undo_restore_original_bytes() {
        let profile = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let (profile, root) = (profile.path(), root.path());
        let source = Path::new("initial.wav");
        let original = audio();
        fs::write(root.join(source), &original).unwrap();
        let edits = json!({"title":"Words","artist":"Band","album_artist":"Ensemble","album":"Live album","track":"3","version":"Live","mbid":"01234567-89ab-cdef-0123-456789abcdef"});
        let renamed = apply(profile, root, source, &edits, true, true).unwrap();
        assert_eq!(
            renamed,
            Path::new("Music/Ensemble/Live album/03 Words (Live).wav")
        );
        assert!(!root.join(source).exists());
        let file = lofty::read_from_path(root.join(&renamed)).unwrap();
        let tag = file.tag(TagType::Id3v2).unwrap();
        assert_eq!(tag.title().as_deref(), Some("Words"));
        assert_eq!(
            tag.get_string(ItemKey::MusicBrainzRecordingId),
            edits["mbid"].as_str()
        );
        fs::write(root.join(source), b"collision").unwrap();
        assert!(undo(profile).is_err());
        assert_eq!(fs::read(root.join(source)).unwrap(), b"collision");
        fs::remove_file(root.join(source)).unwrap();
        assert_eq!(
            undo(profile).unwrap(),
            (root.to_owned(), renamed.clone(), source.to_owned())
        );
        assert_eq!(fs::read(root.join(source)).unwrap(), original);
        assert!(!root.join(renamed).exists());
        assert!(undo(profile).is_err());
    }
    #[test]
    fn reject_escape_and_later_edits() {
        let profile = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let (profile, root) = (profile.path(), root.path());
        let source = Path::new("initial.wav");
        fs::write(root.join(source), audio()).unwrap();
        assert!(checked(root, Path::new("../relative.wav"), false).is_err());
        assert!(checked(root, &root.join(source), false).is_err());
        let edits = json!({"title":"Song"});
        apply(profile, root, source, &edits, true, false).unwrap();
        fs::write(root.join(source), b"later edit").unwrap();
        assert!(undo(profile).is_err());
        assert_eq!(fs::read(root.join(source)).unwrap(), b"later edit");
    }
    #[cfg(unix)]
    #[test]
    fn reject_directory_links() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), root.path().join("Music")).unwrap();
        assert!(checked(root.path(), Path::new("Music/song.wav"), true).is_err());
    }
}
