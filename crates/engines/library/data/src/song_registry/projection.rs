//! Read-only scan projection. Moving audio must not discard the old preparation.
use super::{ID_FIELD, Index, Registry, Song, legacy_id, registered_id};
use crate::{Library, music_sources, preparation};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct PreparationLink {
    pub current_path: PathBuf,
    pub previous_path: PathBuf,
    /// Exact bytes are retained so publication can recheck the original revision.
    pub revision: Vec<u8>,
}
pub struct Projection {
    pub library: Library,
    pub preparation_links: Vec<PreparationLink>,
}

pub(super) fn verify_preparation_owner(
    index: &Index<'_>,
    prepared: &crate::Preparation,
    song_id: &str,
    song: &Song,
    path: &str,
) -> Result<(), String> {
    if prepared
        .source_sha256
        .as_ref()
        .is_some_and(|hash| hash != &song.sha256)
    {
        return Err(format!(
            "Preparation source differs from scanned song: {path}"
        ));
    }
    if let Some(saved_id) = registered_id(prepared) {
        if index.canonical_id(saved_id) != Some(song_id) {
            return Err(format!("Preparation belongs to another song: {path}"));
        }
    } else if prepared.source_sha256.is_none()
        && index.canonical_id(&legacy_id(path)) != Some(song_id)
    {
        // Unanalyzed manual cues may have no hash. The initial path-ID alias
        // attributes those old records; a replacement cannot inherit them.
        return Err(format!("Preparation identity needs review: {path}"));
    }
    Ok(())
}

/// `verified` must be the reconciliation of this complete scan's verified hashes.
/// Reads old records only; it does not publish, save preparation or modify audio.
/// A later migration publisher must recheck every returned preparation revision.
pub fn project(root: &Path, verified: &Registry, scanned: &Library) -> Result<Projection, String> {
    let index = verified.index()?;
    let bindings: std::collections::BTreeMap<_, _> = verified
        .songs
        .iter()
        .flat_map(|(id, song)| {
            song.present
                .iter()
                .map(move |path| (path.as_str(), (id, song)))
        })
        .collect();
    let mut library = scanned.clone();
    let mut preparation_links = Vec::new();
    for track in &mut library.tracks {
        let relative = track
            .path
            .to_str()
            .ok_or("Non-UTF8 song path needs review")?
            .replace('\\', "/");
        let (id, song) = bindings
            .get(relative.as_str())
            .ok_or("Scanned song is not registered")?;
        let audio = music_sources::audio_path(root, &track.path);
        let (current_preparation, current) = preparation::load_with_revision(&audio)?;
        if let Some(revision) = current {
            verify_preparation_owner(&index, &current_preparation, id, song, &relative)?;
            track.preparation = current_preparation;
            preparation_links.push(PreparationLink {
                current_path: track.path.clone(),
                previous_path: track.path.clone(),
                revision,
            });
        } else {
            let mut found: Option<(PathBuf, crate::Preparation, Vec<u8>)> = None;
            for old in song.paths.iter().filter(|path| path.as_str() != relative) {
                let old_audio = music_sources::audio_path(root, Path::new(old));
                let (previous, revision) = preparation::load_with_revision(&old_audio)?;
                let Some(revision) = revision else {
                    continue;
                };
                verify_preparation_owner(&index, &previous, id, song, old)?;
                if found
                    .as_ref()
                    .is_some_and(|(_, _, existing)| existing != &revision)
                {
                    return Err(format!(
                        "Multiple preparation records need review for {relative}"
                    ));
                }
                found = Some((old.into(), previous, revision));
            }
            if let Some((previous_path, previous, revision)) = found {
                track.preparation = previous;
                preparation_links.push(PreparationLink {
                    current_path: track.path.clone(),
                    previous_path,
                    revision,
                });
            }
        }
        crate::genres::read_embedded(&audio, &mut track.preparation);
        if let Some(title) = track
            .preparation
            .extensions
            .get("title")
            .and_then(|v| v.as_str())
        {
            track.title = title.into();
        }
        track
            .preparation
            .extensions
            .insert(ID_FIELD.into(), serde_json::json!(id));
        track.preparation.validate()?;
    }
    Ok(Projection {
        library,
        preparation_links,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Folder, Preparation, Track, show,
        song_registry::{Observation, legacy_id},
    };

    #[test]
    fn replacement_cannot_inherit_unhashed_manual_cues_or_another_saved_identity() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        crate::storage::register(&root);
        std::fs::create_dir_all(root.join("ampdj/tracks")).unwrap();
        let audio = root.join("same.wav");
        std::fs::write(&audio, b"original song").unwrap();
        let first = Registry::default()
            .reconcile(&[Observation {
                path: "same.wav".into(),
                sha256: preparation::fingerprint(&audio).unwrap(),
            }])
            .unwrap();
        let mut cues = Preparation {
            cue_in: 3.,
            manual_override: true,
            ..Default::default()
        };
        let record = preparation::portable(&audio);
        let bytes = serde_json::to_vec(&cues).unwrap();
        std::fs::write(&record, &bytes).unwrap();
        let original = crate::scan(&root).unwrap();
        assert_eq!(
            project(&root, &first, &original).unwrap().library.tracks[0]
                .preparation
                .cue_in,
            3.
        );
        std::fs::write(&audio, b"replacement song").unwrap();
        let hash = preparation::fingerprint(&audio).unwrap();
        let replacement = first
            .reconcile(&[Observation {
                path: "same.wav".into(),
                sha256: hash.clone(),
            }])
            .unwrap();
        let scanned = crate::scan(&root).unwrap();
        assert!(
            project(&root, &replacement, &scanned)
                .err()
                .unwrap()
                .contains("identity needs review")
        );
        assert_eq!(std::fs::read(&record).unwrap(), bytes);
        cues.source_sha256 = Some(hash);
        cues.extensions
            .insert(ID_FIELD.into(), serde_json::json!(legacy_id("same.wav")));
        let foreign = serde_json::to_vec(&cues).unwrap();
        std::fs::write(&record, &foreign).unwrap();
        assert!(
            project(&root, &replacement, &scanned)
                .err()
                .unwrap()
                .contains("another song")
        );
        assert_eq!(std::fs::read(&record).unwrap(), foreign);
        // An explicit reviewed attribution to B is accepted; projection itself
        // never makes that attribution or rewrites the record.
        cues.extensions.insert(
            ID_FIELD.into(),
            serde_json::json!(replacement.id_at("same.wav").unwrap()),
        );
        let reviewed = serde_json::to_vec(&cues).unwrap();
        std::fs::write(&record, &reviewed).unwrap();
        assert_eq!(
            project(&root, &replacement, &scanned)
                .unwrap()
                .library
                .tracks[0]
                .preparation
                .cue_in,
            3.
        );
        assert_eq!(std::fs::read(&record).unwrap(), reviewed);
        assert_eq!(std::fs::read(&audio).unwrap(), b"replacement song");
    }

    #[test]
    fn twenty_moved_songs_keep_manual_preparation_and_ids_without_writes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        crate::storage::register(&root);
        std::fs::create_dir_all(root.join("ampdj/tracks")).unwrap();
        std::fs::create_dir(root.join("moved")).unwrap();
        let mut observations = Vec::new();
        let mut originals = Vec::new();
        let mut records = Vec::new();
        for i in 0..20 {
            let path = format!("old-{i}.wav");
            std::fs::write(root.join(&path), [i as u8]).unwrap();
            let sha256 = preparation::fingerprint(&root.join(&path)).unwrap();
            let prepared = Preparation {
                cue_in: i as f64,
                cue_out: Some(i as f64 + 30.),
                manual_override: true,
                source_sha256: Some(sha256.clone()),
                manual_cues: vec![preparation::Cue {
                    id: format!("cue-{i}"),
                    label: "My cue".into(),
                    seconds: i as f64,
                    kind: "hot".into(),
                    number: Some(1),
                    extensions: Default::default(),
                }],
                ..Default::default()
            };
            let bytes = serde_json::to_vec(&prepared).unwrap();
            std::fs::write(preparation::portable(&root.join(&path)), &bytes).unwrap();
            records.push((preparation::portable(&root.join(&path)), bytes));
            originals.push(prepared);
            observations.push(Observation { path, sha256 });
        }
        let before = Registry::default().reconcile(&observations).unwrap();
        let mut moved = Vec::new();
        for (i, old) in observations.iter().enumerate() {
            let path = format!("moved/new-{i}.wav");
            std::fs::rename(root.join(&old.path), root.join(&path)).unwrap();
            moved.push(Observation {
                path: path.clone(),
                sha256: old.sha256.clone(),
            });
        }
        let after = before.reconcile(&moved).unwrap();
        let scanned = crate::scan(&root).unwrap();
        assert_eq!(scanned.tracks.len(), 20);
        let result = project(&root, &after, &scanned).unwrap();
        assert_eq!(result.preparation_links.len(), 20);
        for track in &result.library.tracks {
            let i = moved
                .iter()
                .position(|item| Path::new(&item.path) == track.path)
                .unwrap();
            assert_eq!(show::song_id(track), legacy_id(&observations[i].path));
            let mut preparation = track.preparation.clone();
            preparation.extensions.remove(ID_FIELD);
            assert_eq!(preparation, originals[i]);
            assert_eq!(std::fs::read(root.join(&track.path)).unwrap(), [i as u8]);
            assert!(
                preparation::load_with_revision(&root.join(&track.path))
                    .unwrap()
                    .1
                    .is_none()
            );
        }
        for (file, bytes) in records {
            assert_eq!(std::fs::read(file).unwrap(), bytes);
        }
        assert!(
            scanned
                .tracks
                .iter()
                .all(|track| !track.preparation.manual_override)
        );
    }

    #[test]
    fn conflicting_copy_preparations_require_review_and_remain_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        crate::storage::register(&root);
        std::fs::create_dir_all(root.join("ampdj/tracks")).unwrap();
        std::fs::write(root.join("new.wav"), b"identical audio").unwrap();
        let hash = preparation::fingerprint(&root.join("new.wav")).unwrap();
        let before = Registry::default()
            .reconcile(&["a.wav", "b.wav"].map(|path| Observation {
                path: path.into(),
                sha256: hash.clone(),
            }))
            .unwrap();
        let mut saved = Vec::new();
        for (i, path) in ["a.wav", "b.wav"].iter().enumerate() {
            let p = Preparation {
                cue_in: i as f64,
                manual_override: true,
                source_sha256: Some(hash.clone()),
                ..Default::default()
            };
            let bytes = serde_json::to_vec(&p).unwrap();
            let file = preparation::portable(&root.join(path));
            std::fs::write(&file, &bytes).unwrap();
            saved.push((file, bytes));
        }
        let after = before
            .reconcile(&[Observation {
                path: "new.wav".into(),
                sha256: hash,
            }])
            .unwrap();
        let scanned = Library {
            tracks: vec![Track {
                path: "new.wav".into(),
                title: "new".into(),
                preparation: Default::default(),
            }],
            tree: Folder {
                name: "fixture".into(),
                folders: vec![],
                tracks: vec![0],
            },
        };
        assert!(
            project(&root, &after, &scanned)
                .err()
                .unwrap()
                .contains("need review")
        );
        for (file, bytes) in saved {
            assert_eq!(std::fs::read(file).unwrap(), bytes);
        }
        assert!(preparation::revision(&root.join("new.wav")).is_none());
        assert_eq!(scanned.tracks[0].preparation.cue_in, 0.);
    }
}
