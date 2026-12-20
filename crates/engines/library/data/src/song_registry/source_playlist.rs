//! Playlist references cross physical Libraries through explicit owner identities.
//! A visible additional source never becomes preparation owned by the main root.
use super::{Reference, ReferenceOwner as Owner, load, playlist};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

const FIELD: &str = "_amp_song_refs";
struct SourceBinding {
    owner: Owner,
    root: PathBuf,
    hint: PathBuf,
    selected: Option<std::collections::BTreeSet<PathBuf>>,
    binding: super::prepared_song::Binding,
    revision: Option<Vec<u8>>,
}
struct Group {
    root: PathBuf,
    tracks: Vec<PathBuf>,
    rows: Vec<usize>,
    references: Vec<Reference>,
}
fn source_path(path: &Path) -> Result<Option<(String, PathBuf)>, String> {
    let mut parts = path.components();
    if parts
        .next()
        .is_none_or(|part| part.as_os_str() != crate::music_sources::PREFIX)
    {
        return Ok(None);
    }
    let source = parts.next().ok_or("Missing playlist source identity")?;
    if !matches!(source, Component::Normal(_)) {
        return Err("Invalid playlist source identity".into());
    }
    let tail: PathBuf = parts.collect();
    if tail.as_os_str().is_empty()
        || tail
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("Invalid source-relative playlist path".into());
    }
    Ok(Some((source.as_os_str().to_string_lossy().into(), tail)))
}
fn library_id(root: &Path) -> Result<String, String> {
    Ok(super::prepared_song::library_binding(root)?.library_id)
}
/// Returns false for a document with no foreign paths/references. Work remains
/// read-only until a caller explicitly saves its resulting document.
pub(super) fn apply(root: &Path, value: &mut Value, attach: bool) -> Result<bool, String> {
    let tracks: Vec<PathBuf> =
        serde_json::from_value(value["tracks"].clone()).map_err(|e| e.to_string())?;
    let saved: Option<Vec<Reference>> = value
        .get(FIELD)
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|e| e.to_string())?;
    if !tracks
        .iter()
        .any(|path| path.starts_with(crate::music_sources::PREFIX))
        && !saved
            .as_ref()
            .is_some_and(|refs| refs.iter().any(|entry| entry.owner.is_some()))
    {
        return Ok(false);
    }
    let main_snapshot = load(root)?;
    if saved.is_none()
        && main_snapshot.registry().songs.is_empty()
        && !super::prepared_song::uses_registered_preparation(root)?
    {
        // No identity migration is started by opening/saving an ordinary playlist.
        return Ok(true);
    }
    if !attach
        && saved
            .as_ref()
            .is_some_and(|refs| refs.len() != tracks.len())
    {
        return Err("Playlist song references do not match its entries".into());
    }
    let main_binding = super::prepared_song::library_binding(root)?;
    let mut proposed = value.clone();
    if saved.as_ref().is_some_and(|refs| !refs.is_empty()) {
        let origin = value["_amp_sync"]["library_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Playlist references need their originating library identity")?;
        playlist::verify_origin(root, origin)?;
    } else {
        crate::coordination::adopt_legacy(&mut proposed)?;
        playlist::bind_legacy_origin(root, &mut proposed)?;
    }
    let sources = crate::music_sources::list(root)?;
    let source_revision = serde_json::to_value(&sources).map_err(|e| e.to_string())?;
    let mut previous = BTreeMap::<String, Reference>::new();
    if let Some(refs) = &saved {
        for entry in refs {
            if let Some(old) = previous.insert(entry.relative_path.clone(), entry.clone())
                && (old.song_id != entry.song_id || old.owner != entry.owner)
            {
                return Err("Conflicting identities at the same playlist path".into());
            }
        }
    }
    let mut source_bindings = BTreeMap::<String, SourceBinding>::new();
    let mut groups = BTreeMap::<Option<Owner>, Group>::new();
    for (row, path) in tracks.iter().enumerate() {
        let hint = path.to_string_lossy().replace('\\', "/");
        let existing = if attach {
            previous.get(&hint)
        } else {
            saved.as_ref().and_then(|refs| refs.get(row))
        };
        if existing.is_some_and(|entry| entry.relative_path != hint) {
            return Err("Playlist song reference has a different path hint".into());
        }
        let (owner, physical, relative) = match source_path(path)? {
            Some((source_id, relative)) => {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    source_bindings.entry(source_id.clone())
                {
                    let config = sources
                        .iter()
                        .find(|source| source.id == source_id)
                        .ok_or("Playlist source is no longer connected")?;
                    let (physical, resolved_tail) =
                        crate::music_sources::owner(root, path).map_err(|e| e.to_string())?;
                    if resolved_tail != relative {
                        return Err("Playlist source path changed".into());
                    }
                    let binding = super::prepared_song::library_binding(&physical)?;
                    let owner = Owner {
                        library_id: binding.library_id.clone(),
                        source_id: source_id.clone(),
                    };
                    let revision = load(&physical)?.revision;
                    entry.insert(SourceBinding {
                        owner,
                        root: physical,
                        hint: path.clone(),
                        selected: config.selected_files.clone(),
                        binding,
                        revision,
                    });
                }
                let source = &source_bindings[&source_id];
                if source
                    .selected
                    .as_ref()
                    .is_some_and(|selected| !selected.contains(&relative))
                {
                    return Err("Playlist song is outside the selected-file source".into());
                }
                if existing.is_some_and(|entry| entry.owner.as_ref() != Some(&source.owner)) {
                    return Err(
                        "Playlist source identity changed; review its saved reference".into(),
                    );
                }
                (Some(source.owner.clone()), source.root.clone(), relative)
            }
            None => {
                if existing.is_some_and(|entry| entry.owner.is_some()) {
                    return Err("Foreign playlist reference has no source path".into());
                }
                (None, root.to_path_buf(), path.clone())
            }
        };
        let group = groups.entry(owner).or_insert_with(|| Group {
            root: physical,
            tracks: vec![],
            rows: vec![],
            references: vec![],
        });
        group.rows.push(row);
        group.tracks.push(relative.clone());
        if let Some(entry) = existing {
            group.references.push(Reference {
                owner: None,
                song_id: entry.song_id.clone(),
                relative_path: relative.to_string_lossy().replace('\\', "/"),
            });
        }
    }
    let mut result_tracks = tracks.clone();
    let mut result_refs: Vec<Option<Reference>> = vec![None; tracks.len()];
    for (owner, group) in groups {
        let mut subset =
            json!({"tracks":group.tracks,"_amp_sync":{"library_id":library_id(&group.root)?}});
        if saved.is_some() {
            subset[FIELD] = serde_json::to_value(group.references).map_err(|e| e.to_string())?;
        }
        if attach {
            playlist::attach_local(&group.root, &mut subset)?;
        } else {
            playlist::resolve_local(&group.root, &mut subset)?;
        }
        let references: Vec<Reference> = serde_json::from_value(subset[FIELD].clone())
            .map_err(|_| "Playlist source requires its own registered identities")?;
        if references.len() != group.rows.len() {
            return Err("Playlist source returned an incomplete identity projection".into());
        }
        for (row, mut reference) in group.rows.into_iter().zip(references) {
            if let Some(owner) = &owner
                && source_bindings[&owner.source_id]
                    .selected
                    .as_ref()
                    .is_some_and(|selected| !selected.contains(Path::new(&reference.relative_path)))
            {
                return Err(
                    "Playlist song moved outside the selected-file source; review its selection"
                        .into(),
                );
            }
            let relative = match &owner {
                Some(owner) => PathBuf::from(crate::music_sources::PREFIX)
                    .join(&owner.source_id)
                    .join(&reference.relative_path),
                None => PathBuf::from(&reference.relative_path),
            };
            reference.relative_path = relative.to_string_lossy().replace('\\', "/");
            result_tracks[row] = relative;
            reference.owner = owner.clone();
            result_refs[row] = Some(reference);
        }
    }
    if serde_json::to_value(crate::music_sources::list(root)?).map_err(|e| e.to_string())?
        != source_revision
    {
        return Err("Library sources changed; reload the playlist before continuing".into());
    }
    if load(root)?.revision != main_snapshot.revision
        || super::prepared_song::library_binding(root)? != main_binding
    {
        return Err("Main Library identity snapshot changed; reload the playlist".into());
    }
    for source in source_bindings.values() {
        let (current, _) =
            crate::music_sources::owner(root, &source.hint).map_err(|e| e.to_string())?;
        if current != source.root
            || super::prepared_song::library_binding(&current)? != source.binding
            || load(&current)?.revision != source.revision
        {
            return Err("Playlist source identity snapshot changed; reload the playlist".into());
        }
    }
    let references = result_refs
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("Playlist projection is incomplete")?;
    proposed["tracks"] = serde_json::to_value(result_tracks).map_err(|e| e.to_string())?;
    proposed[FIELD] = serde_json::to_value(references).map_err(|e| e.to_string())?;
    *value = proposed;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song_registry::{Observation, publish};
    fn enroll(root: &Path, paths: &[String]) {
        let observed = paths
            .iter()
            .map(|path| Observation {
                path: path.clone(),
                sha256: crate::preparation::fingerprint(&root.join(path)).unwrap(),
            })
            .collect::<Vec<_>>();
        let before = load(root).unwrap();
        let next = before.registry().reconcile(&observed).unwrap();
        publish(root, &before, &next).unwrap();
    }
    fn fixture() -> (tempfile::TempDir, tempfile::TempDir, String) {
        let main = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        for i in 0..10 {
            std::fs::write(
                main.path().join(format!("song-{i}.wav")),
                format!("main audio {i}"),
            )
            .unwrap();
            std::fs::write(
                source.path().join(format!("song-{i}.wav")),
                format!("source audio {i}"),
            )
            .unwrap();
        }
        crate::music_sources::add(main.path(), source.path()).unwrap();
        let id = crate::music_sources::list(main.path()).unwrap()[0]
            .id
            .clone();
        let paths = (0..10).map(|i| format!("song-{i}.wav")).collect::<Vec<_>>();
        enroll(main.path(), &paths);
        enroll(source.path(), &paths);
        (main, source, id)
    }
    #[test]
    fn public_playlist_keeps_physical_owners_order_repeats_and_twenty_external_moves() {
        let (main, source, source_id) = fixture();
        let mut tracks = Vec::new();
        for i in 0..10 {
            tracks.push(format!("song-{i}.wav"));
            tracks.push(format!("__amp_sources/{source_id}/song-{i}.wav"));
        }
        tracks.extend_from_within(0..2);
        let list: crate::Playlist =
            serde_json::from_value(json!({"version":1,"name":"Mixed","tracks":tracks})).unwrap();
        let file = main.path().join("mixed.json");
        list.save_in_library(&file, main.path()).unwrap();
        let saved_bytes = std::fs::read(&file).unwrap();
        let mut list = crate::Playlist::load(&file, main.path()).unwrap();
        assert_eq!(list.tracks.len(), 22);
        assert_eq!(
            list.song_references[0].song_id, list.song_references[1].song_id,
            "Equal leaf-path IDs are disambiguated by their physical Library owner"
        );
        assert!(list.song_references[0].owner.is_none());
        assert_eq!(
            list.song_references[1].owner.as_ref().unwrap().library_id,
            library_id(source.path()).unwrap()
        );
        assert!(
            load(main.path())
                .unwrap()
                .registry()
                .index()
                .unwrap()
                .resolve(&list.song_references[1])
                .is_err()
        );
        for root in [main.path(), source.path()] {
            std::fs::create_dir(root.join("renamed")).unwrap();
            for i in 0..10 {
                std::fs::rename(
                    root.join(format!("song-{i}.wav")),
                    root.join(format!("renamed/new-{i}.wav")),
                )
                .unwrap();
            }
            enroll(
                root,
                &(0..10)
                    .map(|i| format!("renamed/new-{i}.wav"))
                    .collect::<Vec<_>>(),
            );
        }
        // Refresh a retained public struct, not just the raw JSON document.
        list.refresh_locations(main.path()).unwrap();
        assert_eq!(list.tracks[0], Path::new("renamed/new-0.wav"));
        assert_eq!(
            list.tracks[1],
            PathBuf::from("__amp_sources")
                .join(&source_id)
                .join("renamed/new-0.wav")
        );
        assert_eq!(list.tracks[20], list.tracks[0]);
        assert_eq!(list.tracks[21], list.tracks[1]);
        let loaded = crate::Playlist::load(&file, main.path()).unwrap();
        assert_eq!(loaded.tracks, list.tracks);
        assert_eq!(
            std::fs::read(&file).unwrap(),
            saved_bytes,
            "Loading/relinking never rewrites the user's playlist"
        );
        assert_eq!(
            std::fs::read(source.path().join("renamed/new-0.wav")).unwrap(),
            b"source audio 0"
        );
    }
    #[test]
    fn changed_owner_or_missing_registry_rejects_without_substitution_or_partial_projection() {
        let (main, source, source_id) = fixture();
        let mut document = json!({"version":1,"name":"Mixed","tracks":["song-0.wav",format!("__amp_sources/{source_id}/song-0.wav")]});
        assert!(apply(main.path(), &mut document, true).unwrap());
        let mut tampered = document.clone();
        tampered[FIELD][1]["_amp_owner"]["library_id"] = "wrong-library".into();
        let before = tampered.clone();
        assert!(
            apply(main.path(), &mut tampered, false)
                .unwrap_err()
                .contains("identity changed")
        );
        assert_eq!(tampered, before);
        std::fs::remove_file(source.path().join("ampdj/song-registry.json")).unwrap();
        let before = document.clone();
        assert!(apply(main.path(), &mut document, false).is_err());
        assert_eq!(document, before);
        assert_eq!(
            std::fs::read(source.path().join("song-0.wav")).unwrap(),
            b"source audio 0"
        );
    }
    #[test]
    fn editing_mixed_playlist_can_append_new_entries_and_remove_a_source_without_reordering() {
        let (main, _source, source_id) = fixture();
        let mut document = json!({"version":1,"name":"Mixed","tracks":["song-0.wav",format!("__amp_sources/{source_id}/song-0.wav")]});
        assert!(apply(main.path(), &mut document, true).unwrap());
        document["tracks"] = json!(["song-1.wav", "song-0.wav", "song-1.wav"]);
        assert!(apply(main.path(), &mut document, true).unwrap());
        assert_eq!(
            document["tracks"],
            json!(["song-1.wav", "song-0.wav", "song-1.wav"])
        );
        let list: crate::Playlist = serde_json::from_value(document).unwrap();
        assert!(
            list.song_references
                .iter()
                .all(|entry| entry.owner.is_none())
        );
    }
    #[test]
    fn selected_file_source_rejects_siblings_and_projection_outside_its_selection() {
        let main = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        std::fs::write(main.path().join("local.wav"), b"local").unwrap();
        std::fs::write(source.path().join("chosen.wav"), b"chosen").unwrap();
        std::fs::write(source.path().join("sibling.wav"), b"private sibling").unwrap();
        crate::music_sources::add_file(main.path(), &source.path().join("chosen.wav")).unwrap();
        let id = crate::music_sources::list(main.path()).unwrap()[0]
            .id
            .clone();
        enroll(main.path(), &["local.wav".into()]);
        enroll(source.path(), &["chosen.wav".into(), "sibling.wav".into()]);
        let mut sibling = json!({"version":1,"name":"Private","tracks":[format!("__amp_sources/{id}/sibling.wav")]});
        let before = sibling.clone();
        assert!(
            apply(main.path(), &mut sibling, true)
                .unwrap_err()
                .contains("outside the selected-file source")
        );
        assert_eq!(sibling, before);
        let mut chosen = json!({"version":1,"name":"Chosen","tracks":[format!("__amp_sources/{id}/chosen.wav")]});
        assert!(apply(main.path(), &mut chosen, true).unwrap());
        std::fs::rename(
            source.path().join("chosen.wav"),
            source.path().join("moved.wav"),
        )
        .unwrap();
        enroll(source.path(), &["moved.wav".into(), "sibling.wav".into()]);
        let before = chosen.clone();
        assert!(
            apply(main.path(), &mut chosen, false)
                .unwrap_err()
                .contains("moved outside the selected-file source")
        );
        assert_eq!(chosen, before);
    }
    #[test]
    fn mixed_adoption_is_explicit_and_never_starts_a_migration_or_substitutes_paths() {
        let main = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        std::fs::write(main.path().join("local.wav"), b"local").unwrap();
        std::fs::write(source.path().join("foreign.wav"), b"foreign").unwrap();
        crate::music_sources::add(main.path(), source.path()).unwrap();
        let id = crate::music_sources::list(main.path()).unwrap()[0]
            .id
            .clone();
        enroll(source.path(), &["foreign.wav".into()]);
        let mut legacy = json!({"version":1,"name":"Before activation","tracks":["local.wav",format!("__amp_sources/{id}/foreign.wav")]});
        let before = legacy.clone();
        assert!(apply(main.path(), &mut legacy, true).unwrap());
        assert_eq!(
            legacy, before,
            "An unregistered main Library remains path-only until explicit adoption"
        );
        assert!(!main.path().join("ampdj/song-registry.json").exists());
        enroll(main.path(), &["local.wav".into()]);
        std::fs::remove_file(source.path().join("ampdj/song-registry.json")).unwrap();
        assert!(
            apply(main.path(), &mut legacy, true)
                .unwrap_err()
                .contains("requires its own registered identities")
        );
        assert_eq!(
            legacy, before,
            "A registered main Library cannot pretend its foreign source has IDs"
        );
    }
    #[test]
    fn enabled_empty_main_library_still_attaches_foreign_song_identities() {
        let main = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("foreign.wav"), b"foreign").unwrap();
        crate::music_sources::add(main.path(), source.path()).unwrap();
        let id = crate::music_sources::list(main.path()).unwrap()[0]
            .id
            .clone();
        enroll(source.path(), &["foreign.wav".into()]);
        let base = load(main.path()).unwrap();
        publish(main.path(), &base, &super::super::Registry::default()).unwrap();
        let marker_path = main.path().join("ampdj/library.json");
        let mut marker: Value =
            serde_json::from_slice(&std::fs::read(&marker_path).unwrap()).unwrap();
        marker["version"] = 3.into();
        marker["preparation"] = "song-id".into();
        marker["store"] = "json".into();
        std::fs::write(marker_path, serde_json::to_vec(&marker).unwrap()).unwrap();
        let list:crate::Playlist=serde_json::from_value(json!({"version":1,"name":"All foreign","tracks":[format!("__amp_sources/{id}/foreign.wav")]})).unwrap();
        let file = main.path().join("foreign-list.json");
        list.save_in_library(&file, main.path()).unwrap();
        let loaded = crate::Playlist::load(&file, main.path()).unwrap();
        assert_eq!(loaded.song_references.len(), 1);
        assert_eq!(
            loaded.song_references[0].owner.as_ref().unwrap().library_id,
            library_id(source.path()).unwrap()
        );
    }
}
