//! Explicit playlist destinations for ordered, original-file handoffs.
use crate::Playlist;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
#[derive(Clone)]
pub enum Destination {
    New(String),
    Existing {
        path: PathBuf,
        snapshot: Box<Playlist>,
    },
}
pub struct Saved {
    pub path: PathBuf,
    pub name: String,
    pub added: usize,
    pub total: usize,
}
pub fn save(root: &Path, destination: Destination, tracks: &[PathBuf]) -> Result<Saved, String> {
    if tracks.is_empty() || tracks.len() > 1000 {
        return Err("Choose 1–1000 downloaded songs.".into());
    }
    for track in tracks {
        crate::resolve(root, track).map_err(|e| e.to_string())?;
    }
    let (path, mut list) = match destination {
        Destination::New(name) => {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 180 {
                return Err("Enter a playlist name (1–180 characters).".into());
            }
            let path = root
                .join("ampdj/playlists")
                .join(format!("download-{}.json", uuid::Uuid::new_v4()));
            (
                path,
                Playlist {
                    song_references: Vec::new(),
                    version: 1,
                    name: name.into(),
                    tracks: vec![],
                    companion_available: false,
                    sync: None,
                },
            )
        }
        Destination::Existing { path, mut snapshot } => {
            if !crate::catalog_db::playlist_paths(root)?.contains(&path) {
                return Err(
                    "This playlist is no longer in the selected Library. Reopen the chooser."
                        .into(),
                );
            }
            snapshot
                .refresh_locations(root)
                .map_err(|e| e.to_string())?;
            let current = Playlist::load(&path, root).map_err(|e| e.to_string())?;
            if serde_json::to_value(&current).map_err(|e| e.to_string())?
                != serde_json::to_value(&snapshot).map_err(|e| e.to_string())?
            {
                return Err("The playlist changed. Reopen the chooser before adding songs.".into());
            }
            (path, *snapshot)
        }
    };
    let before = list.tracks.len();
    let mut seen: BTreeSet<_> = list.tracks.iter().cloned().collect();
    for track in tracks {
        if seen.insert(track.clone()) {
            list.tracks.push(track.clone());
        }
    }
    if list.tracks.len() != before || before == 0 {
        list.save_in_library(&path, root)
            .map_err(|e| e.to_string())?;
    }
    Ok(Saved {
        path,
        name: list.name,
        added: list.tracks.len() - before,
        total: list.tracks.len(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn songs(root: &Path) -> Vec<PathBuf> {
        ["z.wav", "a.wav"]
            .iter()
            .map(|n| {
                std::fs::write(root.join(n), b"unchanged audio").unwrap();
                PathBuf::from(n)
            })
            .collect()
    }
    #[test]
    fn new_and_append_keep_order_skip_duplicates_and_preserve_files() {
        let d = tempfile::tempdir().unwrap();
        let tracks = songs(d.path());
        let prep = crate::Preparation {
            cue_in: 3.,
            manual_override: true,
            ..Default::default()
        };
        crate::preparation::save(d.path(), &tracks[0], &prep).unwrap();
        let revision = crate::preparation::revision(&d.path().join(&tracks[0]));
        let saved = save(
            d.path(),
            Destination::New("Downloaded playlist".into()),
            &[tracks[0].clone(), tracks[1].clone(), tracks[0].clone()],
        )
        .unwrap();
        let snapshot = Playlist::load(&saved.path, d.path()).unwrap();
        assert_eq!(snapshot.tracks, tracks);
        assert_eq!(saved.added, 2);
        std::fs::write(d.path().join("last.wav"), b"last audio").unwrap();
        let again = save(
            d.path(),
            Destination::Existing {
                path: saved.path.clone(),
                snapshot: Box::new(snapshot),
            },
            &[tracks[1].clone(), "last.wav".into()],
        )
        .unwrap();
        assert_eq!((again.added, again.total), (1, 3));
        assert_eq!(
            Playlist::load(&saved.path, d.path()).unwrap().tracks,
            vec![tracks[0].clone(), tracks[1].clone(), "last.wav".into()]
        );
        assert_eq!(
            crate::preparation::revision(&d.path().join(&tracks[0])),
            revision
        );
        for track in tracks {
            assert_eq!(
                std::fs::read(d.path().join(track)).unwrap(),
                b"unchanged audio"
            );
        }
    }
    #[test]
    fn external_downloads_stay_in_place_and_resolve_in_the_saved_playlist() {
        let root = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let tracks = songs(downloads.path());
        let files: Vec<_> = tracks
            .iter()
            .map(|p| downloads.path().join(p).canonicalize().unwrap())
            .collect();
        crate::music_sources::add_files(root.path(), &files).unwrap();
        let paths: Vec<_> = files
            .iter()
            .map(|p| crate::relative_folder(p, &root.path().canonicalize().unwrap()).unwrap())
            .collect();
        let saved = save(
            root.path(),
            Destination::New("External downloads".into()),
            &paths,
        )
        .unwrap();
        let list = Playlist::load(&saved.path, root.path()).unwrap();
        assert_eq!(list.tracks, paths);
        for (path, file) in list.tracks.iter().zip(&files) {
            assert_eq!(
                crate::resolve(root.path(), path).unwrap(),
                file.canonicalize().unwrap()
            );
            assert_eq!(std::fs::read(file).unwrap(), b"unchanged audio");
        }
        assert!(!root.path().join("z.wav").exists());
    }
    #[test]
    fn changed_playlist_and_missing_audio_cannot_be_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let tracks = songs(d.path());
        let saved = save(d.path(), Destination::New("Before".into()), &tracks).unwrap();
        let snapshot = Playlist::load(&saved.path, d.path()).unwrap();
        let mut changed = snapshot.clone();
        changed.name = "New edit".into();
        changed.save_in_library(&saved.path, d.path()).unwrap();
        assert!(
            save(
                d.path(),
                Destination::Existing {
                    path: saved.path.clone(),
                    snapshot: Box::new(snapshot)
                },
                &tracks
            )
            .is_err()
        );
        assert_eq!(
            Playlist::load(&saved.path, d.path()).unwrap().name,
            "New edit"
        );
        assert!(
            save(
                d.path(),
                Destination::New("Missing".into()),
                &["missing.wav".into()]
            )
            .is_err()
        );
        assert!(save(d.path(), Destination::New(" ".into()), &tracks).is_err());
    }
}
