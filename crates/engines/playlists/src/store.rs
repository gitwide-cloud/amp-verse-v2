use crate::{Folder, bad, failed, missing, save_error};
use amp_engine_sdk::ApiError;
use amp_library_data::{Playlist, catalog_db, coordination};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub(super) fn checked(path: &Path, directory: bool) -> Result<(), ApiError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(bad());
                }
            }
            if (directory && meta.is_dir()) || (!directory && meta.is_file()) {
                Ok(())
            } else {
                Err(bad())
            }
        }
        // A catalog-backed playlist may have no corresponding loose file.
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(failed()),
    }
}

pub(super) fn directory(root: &Path) -> Result<PathBuf, ApiError> {
    let metadata = root.join("ampdj");
    checked(&metadata, true)?;
    let path = metadata.join("playlists");
    checked(&path, true)?;
    Ok(path)
}

// Resolve only names supplied by the v1 catalog or filesystem, never a client path.
fn documents(root: &Path) -> Result<Vec<(String, PathBuf)>, ApiError> {
    let dir = directory(root)?;
    let paths = catalog_db::playlist_paths(root).map_err(|_| failed())?;
    Ok(paths
        .into_iter()
        .filter_map(|path| {
            if path.parent() != Some(dir.as_path()) || path.extension()? != "json" {
                return None;
            }
            let id = path.file_stem()?.to_str()?;
            if id.contains([':', '/', '\\']) || checked(&path, false).is_err() {
                return None;
            }
            Some((id.to_owned(), path))
        })
        .collect())
}

fn existing(root: &Path, id: &str) -> Result<PathBuf, ApiError> {
    documents(root)?
        .into_iter()
        .find(|(key, _)| key == id)
        .map(|(_, path)| path)
        .ok_or_else(missing)
}

fn read(root: &Path, path: &Path) -> Result<Playlist, ApiError> {
    Playlist::load(path, root).map_err(|e| match e.kind() {
        ErrorKind::NotFound => missing(),
        _ => failed(),
    })
}

pub fn list(root: &Folder) -> Result<Vec<(String, String)>, ApiError> {
    // One malformed document or sync tombstone must not hide other playlists.
    Ok(documents(&root.storage)?
        .into_iter()
        .filter_map(|(id, path)| read(root, &path).ok().map(|playlist| (id, playlist.name)))
        .collect())
}

pub fn load(root: &Folder, id: &str) -> Result<Playlist, ApiError> {
    read(root, &existing(&root.storage, id)?)
}

pub fn members(root: &Folder, id: &str) -> Result<(Playlist, Vec<Member>), ApiError> {
    let mut paired = Vec::new();
    let mut p = Playlist::load_members(&existing(&root.storage, id)?, root, &mut paired)
        .map_err(|_| failed())?;
    let total = p.tracks.len().checked_add(paired.len()).ok_or_else(bad)?;
    let mut local = std::mem::take(&mut p.tracks).into_iter();
    let mut remote = paired.into_iter().peekable();
    let mut entries = Vec::with_capacity(total);
    for i in 0..total {
        if let Some((_, id)) = remote.next_if(|(at, _)| *at == i) {
            entries.push(Member::reference(id)?);
        } else {
            entries.push(Member::Local(local.next().ok_or_else(bad)?))
        }
    }
    Ok((p, entries))
}

pub enum Member {
    Local(PathBuf),
    Reference(String),
}
impl Member {
    // Cross-folder songs use their stable Library ID in the same ordered side
    // table as streams. A path from another root must never enter a v1 list.
    pub fn reference(id: String) -> Result<Self, ApiError> {
        if id
            .strip_prefix("song_")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Ok(Self::Reference(id));
        }
        Self::server(id)
    }
    pub fn server(id: String) -> Result<Self, ApiError> {
        let (source, song) = id
            .strip_prefix("server:")
            .and_then(|s| s.split_once(':'))
            .ok_or_else(bad)?;
        if source.len() != 64
            || !source.bytes().all(|c| c.is_ascii_hexdigit())
            || song.is_empty()
            || song.len() > 256
            || song.chars().any(char::is_control)
        {
            return Err(bad());
        }
        Ok(Self::Reference(id))
    }
}
pub fn save(root: &Folder, id: Option<&str>, playlist: &Playlist) -> Result<String, ApiError> {
    write_members(root, id, playlist, &[])
}
pub fn write_members(
    root: &Folder,
    id: Option<&str>,
    playlist: &Playlist,
    paired: &[(usize, String)],
) -> Result<String, ApiError> {
    let (key, path) = if let Some(id) = id {
        (id.to_owned(), existing(&root.storage, id)?)
    } else {
        let key = coordination::token();
        let path = directory(&root.storage)?.join(format!("{key}.json"));
        (key, path)
    };
    playlist
        .save_members(&path, root, &root.storage, paired)
        .map_err(save_error)?;
    Ok(key)
}

pub fn delete(root: &Folder, id: &str) -> Result<(), ApiError> {
    let path = existing(&root.storage, id)?;
    read(root, &path)?;
    Playlist::delete(&path, &root.storage).map_err(save_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_document_renames_in_place_and_deletes_with_tombstone() {
        let library = tempfile::tempdir().unwrap();
        let root = &Folder {
            paired_only: false,
            music: library.path().into(),
            storage: library.path().into(),
        };
        let dir = root.join("ampdj/playlists");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("legacy list.json");
        let bytes = br#"{"name":"Original","version":1,"tracks":[]}"#;
        fs::write(&path, bytes).unwrap();
        fs::write(dir.join("broken.json"), b"{").unwrap();
        let id = "legacy list";
        assert_eq!(list(root).unwrap(), vec![(id.into(), "Original".into())]);
        let mut item = load(root, id).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        item.name = "Updated".into();
        assert_eq!(save(root, Some(id), &item).unwrap(), id);
        assert_eq!(Playlist::load(&path, root).unwrap().name, "Updated");
        delete(root, id).unwrap();
        assert!(path.is_file());
        assert!(list(root).unwrap().is_empty());
        assert_eq!(
            Playlist::load(&path, root).unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }

    #[test]
    fn client_id_cannot_escape_playlist_folder() {
        let library = tempfile::tempdir().unwrap();
        let root = &Folder {
            paired_only: false,
            music: library.path().into(),
            storage: library.path().into(),
        };
        let path = root.join("outside.json");
        let bytes = br#"{"name":"Outside","version":1,"tracks":[]}"#;
        fs::write(&path, bytes).unwrap();
        assert!(delete(root, "../../outside").is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}
