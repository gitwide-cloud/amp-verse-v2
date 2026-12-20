//! Additive permanent references in version-one playlist documents.
//! Older path-only documents remain readable; identity-bearing documents never
//! silently fall back to a path when the registry is absent or inconsistent.
use super::{Reference, Registry, load};
use serde_json::Value;
use std::path::{Path, PathBuf};

const FIELD: &str = "_amp_song_refs";

pub(super) fn verify_origin(root: &Path, origin: &str) -> Result<(), String> {
    let identity: Value = serde_json::from_slice(
        &std::fs::read(root.join("ampdj/library.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if identity["id"].as_str() != Some(origin) {
        return Err(
            "Playlist belongs to another library; import its songs before remapping references"
                .into(),
        );
    }
    Ok(())
}

pub(super) fn bind_legacy_origin(root: &Path, value: &mut Value) -> Result<(), String> {
    if let Some(origin) = value["_amp_sync"]["library_id"]
        .as_str()
        .filter(|id| !id.is_empty())
    {
        return verify_origin(root, origin);
    }
    let identity: Value = serde_json::from_slice(
        &std::fs::read(root.join("ampdj/library.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let id = identity["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("Saved library identity is missing")?;
    let object = value.as_object_mut().ok_or("Expected a playlist object")?;
    let sync = object
        .entry("_amp_sync")
        .or_insert_with(|| serde_json::json!({}));
    sync.as_object_mut()
        .ok_or("Invalid playlist revision record")?
        .insert("library_id".into(), id.into());
    Ok(())
}

pub(crate) fn resolve_document(root: &Path, value: &mut Value) -> Result<(), String> {
    if super::source_playlist::apply(root, value, false)? {
        return Ok(());
    }
    resolve_local(root, value)
}
pub(super) fn resolve_local(root: &Path, value: &mut Value) -> Result<(), String> {
    let snapshot = load(root)?;
    let registry = snapshot.registry();
    if value.get(FIELD).is_none() && registry.songs.is_empty() {
        return Ok(());
    }
    let tracks: Vec<PathBuf> =
        serde_json::from_value(value["tracks"].clone()).map_err(|e| e.to_string())?;
    let references: Vec<Reference> = match value.get(FIELD) {
        Some(encoded) => serde_json::from_value(encoded.clone()).map_err(|e| e.to_string())?,
        None => registry.adopt_legacy_paths(&tracks)?,
    };
    if references.len() != tracks.len() {
        return Err("Playlist song references do not match its entries".into());
    }
    if value.get(FIELD).is_some() {
        let origin = value["_amp_sync"]["library_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Playlist references need their originating library identity")?;
        verify_origin(root, origin)?;
    } else {
        bind_legacy_origin(root, value)?;
    }
    let index = registry.index()?;
    let paths = references
        .iter()
        .zip(&tracks)
        .map(|(reference, hint)| {
            if reference.relative_path != hint.to_string_lossy().replace('\\', "/") {
                return Err("Playlist song reference has a different path hint".to_string());
            }
            index
                .resolve(reference)?
                .map(str::to_owned)
                .ok_or_else(|| format!("Playlist song is offline: {}", reference.relative_path))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let rebound: Vec<_> = references
        .into_iter()
        .zip(&paths)
        .map(|(mut reference, path)| {
            reference.relative_path = path.clone();
            reference
        })
        .collect();
    value["tracks"] = serde_json::to_value(paths).map_err(|e| e.to_string())?;
    value[FIELD] = serde_json::to_value(rebound).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn attach_document(root: &Path, value: &mut Value) -> Result<(), String> {
    if super::source_playlist::apply(root, value, true)? {
        return Ok(());
    }
    attach_local(root, value)
}
pub(super) fn attach_local(root: &Path, value: &mut Value) -> Result<(), String> {
    let snapshot = load(root)?;
    let registry = snapshot.registry();
    // Migration is not enabled by saving a playlist. Ordinary libraries retain
    // their original format until a complete identity registry is adopted.
    let saved: Vec<Reference> = value
        .get(FIELD)
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if registry.songs.is_empty() {
        return if saved.is_empty() {
            Ok(())
        } else {
            Err("Playlist identities need the saved song registry".into())
        };
    }
    if !saved.is_empty() {
        let origin = value["_amp_sync"]["library_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Playlist references need their originating library identity")?;
        verify_origin(root, origin)?;
    }
    let tracks: Vec<PathBuf> =
        serde_json::from_value(value["tracks"].clone()).map_err(|e| e.to_string())?;
    let references = references_for_current(registry, &tracks, &saved)?;
    value["tracks"] = serde_json::to_value(
        references
            .iter()
            .map(|r| &r.relative_path)
            .collect::<Vec<_>>(),
    )
    .map_err(|e| e.to_string())?;
    value[FIELD] = serde_json::to_value(references).map_err(|e| e.to_string())?;
    Ok(())
}

fn references_for_current(
    registry: &Registry,
    tracks: &[PathBuf],
    saved: &[Reference],
) -> Result<Vec<Reference>, String> {
    let index = registry.index()?;
    let mut previous = std::collections::BTreeMap::new();
    for reference in saved {
        if previous
            .insert(reference.relative_path.as_str(), reference)
            .is_some_and(|old: &Reference| old.song_id != reference.song_id)
        {
            return Err("Conflicting identities at the same playlist path".into());
        }
    }
    let paths: std::collections::BTreeMap<_, _> = registry
        .songs
        .iter()
        .flat_map(|(id, song)| {
            song.present
                .iter()
                .map(move |path| (path.as_str(), id.as_str()))
        })
        .collect();
    tracks
        .iter()
        .map(|path| {
            let path = path
                .to_str()
                .ok_or("Non-UTF8 playlist path needs review")?
                .replace('\\', "/");
            if let Some(reference) = previous.get(path.as_str()) {
                let current = index
                    .resolve(reference)?
                    .ok_or_else(|| format!("Playlist song is offline: {path}"))?;
                return Ok(Reference {
                    owner: None,
                    song_id: reference.song_id.clone(),
                    relative_path: current.into(),
                });
            }
            let song_id = paths
                .get(path.as_str())
                .ok_or("Song is not registered at this path")?;
            Ok(Reference {
                owner: None,
                song_id: (*song_id).into(),
                relative_path: path,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song_registry::{Observation, publish};

    #[test]
    fn playlist_document_survives_twenty_moves_repeats_and_reused_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let observations: Vec<_> = (0..20)
            .map(|i| {
                let path = format!("old-{i}.wav");
                std::fs::write(root.join(&path), [i as u8]).unwrap();
                Observation {
                    sha256: crate::preparation::fingerprint(&root.join(&path)).unwrap(),
                    path,
                }
            })
            .collect();
        let initial = Registry::default().reconcile(&observations).unwrap();
        publish(root, &load(root).unwrap(), &initial).unwrap();
        let mut paths: Vec<_> = observations.iter().map(|v| v.path.clone()).collect();
        paths.push(paths[0].clone());
        let file = root.join("playlist.json");
        let list: crate::Playlist = serde_json::from_value(serde_json::json!({
            "version":1,"name":"Repeated show","tracks": paths
        }))
        .unwrap();
        let legacy_file = root.join("legacy.json");
        std::fs::write(&legacy_file, serde_json::to_vec(&list).unwrap()).unwrap();
        list.save_in_library(&file, root).unwrap();
        let mut open_before_move = crate::Playlist::load(&file, root).unwrap();
        let saved = std::fs::read(&file).unwrap();
        let document: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(document[FIELD].as_array().unwrap().len(), 21);
        let mut moved = Vec::new();
        for old in &observations {
            let path = format!("new-{}", old.path);
            std::fs::rename(root.join(&old.path), root.join(&path)).unwrap();
            moved.push(Observation {
                path,
                sha256: old.sha256.clone(),
            });
        }
        // Reusing a legacy filename must not redirect the saved playlist.
        std::fs::write(root.join("old-0.wav"), b"different song").unwrap();
        moved.push(Observation {
            path: "old-0.wav".into(),
            sha256: crate::preparation::fingerprint(&root.join("old-0.wav")).unwrap(),
        });
        let next = initial.reconcile(&moved).unwrap();
        publish(root, &load(root).unwrap(), &next).unwrap();
        let reopened = crate::Playlist::load(&file, root).unwrap();
        assert_eq!(
            crate::Playlist::load(&legacy_file, root).unwrap().tracks,
            reopened.tracks
        );
        assert_eq!(reopened.tracks.len(), 21);
        for (i, path) in reopened.tracks.iter().enumerate() {
            assert_eq!(path, &PathBuf::from(format!("new-old-{}.wav", i % 20)));
            assert_eq!(std::fs::read(root.join(path)).unwrap(), [(i % 20) as u8]);
        }
        assert_eq!(std::fs::read(&file).unwrap(), saved);
        // Save the original still-open object, not a freshly reopened playlist.
        // A name-only edit must retain A even when B now occupies A's old path.
        open_before_move.name = "Renamed while open".into();
        open_before_move.save_in_library(&file, root).unwrap();
        assert_eq!(
            crate::Playlist::load(&file, root).unwrap().tracks,
            reopened.tracks
        );
        let still_open: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        for i in 0..21 {
            assert_eq!(
                still_open[FIELD][i]["song_id"],
                document[FIELD][i]["song_id"]
            );
        }
        // A later ordinary save refreshes path hints, retaining the same IDs.
        let reopened = crate::Playlist::load(&file, root).unwrap();
        reopened.save_in_library(&file, root).unwrap();
        let resaved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        for i in 0..21 {
            assert_eq!(resaved[FIELD][i]["song_id"], document[FIELD][i]["song_id"]);
        }
    }

    #[test]
    fn identity_documents_reject_missing_registry_and_misaligned_references() {
        let temp = tempfile::tempdir().unwrap();
        let library_id = crate::coordination::library_id(temp.path()).unwrap();
        let mut document = serde_json::json!({"tracks":["a.wav"],
            "_amp_sync":{"library_id":library_id},
            "_amp_song_refs":[{"song_id":super::super::legacy_id("a.wav"),"relative_path":"a.wav"}]});
        assert!(
            resolve_document(temp.path(), &mut document)
                .unwrap_err()
                .contains("Unknown")
        );
        document[FIELD][0]["relative_path"] = "b.wav".into();
        assert!(
            resolve_document(temp.path(), &mut document)
                .unwrap_err()
                .contains("path hint")
        );
        document[FIELD] = serde_json::json!([]);
        assert!(
            resolve_document(temp.path(), &mut document)
                .unwrap_err()
                .contains("entries")
        );
    }

    #[test]
    fn unavailable_identity_never_plays_a_replacement_at_the_old_path() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let old = Registry::default()
            .reconcile(&[Observation {
                path: "same.wav".into(),
                sha256: "a".repeat(64),
            }])
            .unwrap();
        let replaced = old
            .reconcile(&[Observation {
                path: "same.wav".into(),
                sha256: "b".repeat(64),
            }])
            .unwrap();
        publish(root, &load(root).unwrap(), &replaced).unwrap();
        let library_id = crate::coordination::library_id(root).unwrap();
        let mut document = serde_json::json!({"tracks":["same.wav"],
            "_amp_sync":{"library_id":library_id},
            "_amp_song_refs":[{"song_id":super::super::legacy_id("same.wav"),"relative_path":"same.wav"}]});
        let original = document.clone();
        assert!(
            resolve_document(root, &mut document)
                .unwrap_err()
                .contains("offline")
        );
        assert_eq!(document, original);
        document["_amp_sync"]["library_id"] = "another-library".into();
        assert!(
            resolve_document(root, &mut document)
                .unwrap_err()
                .contains("another library")
        );
        let wrong_hint = Reference {
            owner: None,
            song_id: super::super::legacy_id("same.wav"),
            relative_path: "other.wav".into(),
        };
        assert!(
            replaced
                .index()
                .unwrap()
                .resolve(&wrong_hint)
                .unwrap_err()
                .contains("identity")
        );
    }

    #[test]
    fn legacy_adoption_retains_origin_when_saved_into_another_library() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        for (root, hash) in [(a.path(), "a"), (b.path(), "b")] {
            crate::coordination::library_id(root).unwrap();
            std::fs::write(root.join("same.wav"), hash).unwrap();
            let registry = Registry::default()
                .reconcile(&[Observation {
                    path: "same.wav".into(),
                    sha256: hash.repeat(64),
                }])
                .unwrap();
            publish(root, &load(root).unwrap(), &registry).unwrap();
        }
        let file = a.path().join("legacy.json");
        std::fs::write(
            &file,
            br#"{"version":1,"name":"Legacy","tracks":["same.wav"]}"#,
        )
        .unwrap();
        let list = crate::Playlist::load(&file, a.path()).unwrap();
        assert!(!list.sync.as_ref().unwrap().library_id.is_empty());
        let target = b.path().join("foreign.json");
        assert!(
            list.save_in_library(&target, b.path())
                .unwrap_err()
                .to_string()
                .contains("another library")
        );
        assert!(!target.exists());
    }

    #[test]
    fn malformed_legacy_revision_is_an_error_not_a_panic() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        crate::coordination::library_id(root).unwrap();
        std::fs::write(root.join("a.wav"), b"audio").unwrap();
        let registry = Registry::default()
            .reconcile(&[Observation {
                path: "a.wav".into(),
                sha256: "a".repeat(64),
            }])
            .unwrap();
        publish(root, &load(root).unwrap(), &registry).unwrap();
        let file = root.join("broken.json");
        let bytes = br#"{"version":1,"name":"Broken","tracks":["a.wav"],"_amp_sync":false}"#;
        std::fs::write(&file, bytes).unwrap();
        assert!(
            crate::Playlist::load(&file, root)
                .unwrap_err()
                .to_string()
                .contains("Invalid playlist revision")
        );
        assert_eq!(std::fs::read(file).unwrap(), bytes);
    }

    #[test]
    fn downloader_append_refreshes_open_entries_before_adding_reused_path() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(root.join("same.wav"), b"A").unwrap();
        let first = Registry::default()
            .reconcile(&[Observation {
                path: "same.wav".into(),
                sha256: "a".repeat(64),
            }])
            .unwrap();
        publish(root, &load(root).unwrap(), &first).unwrap();
        let saved = crate::playlist_import::save(
            root,
            crate::playlist_import::Destination::New("Downloads".into()),
            &["same.wav".into()],
        )
        .unwrap();
        let open = crate::Playlist::load(&saved.path, root).unwrap();
        std::fs::rename(root.join("same.wav"), root.join("moved.wav")).unwrap();
        std::fs::write(root.join("same.wav"), b"B").unwrap();
        let second = first
            .reconcile(&[
                Observation {
                    path: "moved.wav".into(),
                    sha256: "a".repeat(64),
                },
                Observation {
                    path: "same.wav".into(),
                    sha256: "b".repeat(64),
                },
            ])
            .unwrap();
        publish(root, &load(root).unwrap(), &second).unwrap();
        crate::playlist_import::save(
            root,
            crate::playlist_import::Destination::Existing {
                path: saved.path.clone(),
                snapshot: Box::new(open),
            },
            &["same.wav".into()],
        )
        .unwrap();
        let final_list = crate::Playlist::load(&saved.path, root).unwrap();
        assert_eq!(
            final_list.tracks,
            vec![PathBuf::from("moved.wav"), PathBuf::from("same.wav")]
        );
        assert_ne!(
            final_list.song_references[0].song_id,
            final_list.song_references[1].song_id
        );
        assert_eq!(
            std::fs::read(root.join(&final_list.tracks[0])).unwrap(),
            b"A"
        );
        assert_eq!(
            std::fs::read(root.join(&final_list.tracks[1])).unwrap(),
            b"B"
        );
    }
}
