//! Content-based location refresh for an already adopted single-root library.
//! Runs before metadata lookup so external moves do not lose ID preparation.
use super::{Observation, load, prepared_song};
use crate::{coordination, preparation};
use std::path::{Path, PathBuf};

fn validate_owners(root: &Path, audio: &[PathBuf]) -> Result<(), String> {
    let mut ownership = super::scan_plan::Ownership::default();
    for path in audio {
        ownership.require(root, path)?;
    }
    Ok(())
}
pub(crate) fn refresh(root: &Path) -> Result<(), String> {
    if !super::uses_registered_preparation(root)? {
        return Ok(());
    }
    if !crate::music_sources::list(root)?.is_empty() {
        return Err("Registered additional sources require ownership migration".into());
    }
    let base = load(root)?;
    let inputs = crate::scan_single(root, false).map_err(|e| e.to_string())?;
    let mut observations = Vec::with_capacity(inputs.tracks.len());
    let mut observed_audio = Vec::with_capacity(inputs.tracks.len());
    let mut ownership = super::scan_plan::Ownership::default();
    for track in &inputs.tracks {
        let audio = crate::resolve(root, &track.path).map_err(|e| e.to_string())?;
        ownership.require(root, &audio)?;
        observed_audio.push(audio.clone());
        observations.push(Observation {
            path: track
                .path
                .to_str()
                .ok_or("Non-UTF8 song path needs review")?
                .replace('\\', "/"),
            sha256: preparation::fingerprint(&audio)?,
        });
    }
    let next = base.registry().reconcile(&observations)?;
    let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    let binding = prepared_song::library_binding(root)?;
    if !binding.by_id {
        return Err("Library authority changed during rescan".into());
    }
    prepared_song::validate_directories(root)?;
    // Fresh content receives preparation before its ledger entry is visible.
    // A reused filename must not inherit a former song's path-based cues.
    let mut records = Vec::new();
    let mut record_ownership = super::scan_plan::Ownership::default();
    for (id, song) in next
        .songs
        .iter()
        .filter(|(id, _)| !base.registry().songs.contains_key(*id))
    {
        let mut proposed = None;
        for path in &song.present {
            let audio = crate::resolve(root, Path::new(path)).map_err(|e| e.to_string())?;
            record_ownership.require(root, &audio)?;
            let prepared = if let Some(raw) = preparation::unregistered_record(&audio)? {
                let prep: crate::Preparation =
                    serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
                prep.validate()?;
                let reused = base
                    .registry()
                    .songs
                    .values()
                    .any(|old| old.paths.contains(path));
                if prep
                    .source_sha256
                    .as_ref()
                    .is_some_and(|hash| hash != &song.sha256)
                    || (reused && prep.source_sha256.as_deref() != Some(song.sha256.as_str()))
                {
                    return Err(
                        "Reused path has another song's preparation; review enrollment".into(),
                    );
                }
                prep
            } else {
                crate::Preparation::default()
            };
            let record =
                super::PreparationRecord::initial(id, &binding.library_id, &song.sha256, prepared)?;
            if proposed
                .as_ref()
                .is_some_and(|old: &super::PreparationRecord| old.value() != record.value())
            {
                return Err(
                    "New exact copies have conflicting preparation; review enrollment".into(),
                );
            }
            proposed = Some(record);
        }
        records.push(proposed.ok_or("New registered song has no verified source")?);
    }
    validate_owners(root, &observed_audio)?;
    if !records.is_empty() {
        if binding.catalog {
            crate::catalog_db::initialize_locked(
                root,
                records.into_iter().map(Ok),
                || Ok(()),
                |_| Ok(()),
            )?;
        } else {
            for record in records {
                let target = prepared_song::document(root, record.song_id())?;
                if target.exists() {
                    let raw = prepared_song::read_record(root, &target, false)?;
                    let existing: serde_json::Value =
                        serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
                    if existing != *record.value() {
                        return Err(
                            "An inactive ID preparation needs review before enrollment".into()
                        );
                    }
                } else {
                    coordination::directory(target.parent().ok_or("Missing ID parent")?)?;
                    coordination::atomic_write_under_migration_lock(&target, record.value())?;
                }
            }
        }
    }
    // Offline identities retain preparation too; absence is never a fresh default.
    for (id, song) in &next.songs {
        let target = prepared_song::document(root, id)?;
        let bytes = prepared_song::read_record(root, &target, binding.catalog)?;
        prepared_song::decode(&bytes, id, &binding.library_id, &song.sha256)?;
    }
    let mut final_audio = Vec::with_capacity(observations.len());
    let mut final_ownership = super::scan_plan::Ownership::default();
    for observation in &observations {
        let audio =
            crate::resolve(root, Path::new(&observation.path)).map_err(|e| e.to_string())?;
        final_ownership.require(root, &audio)?;
        final_audio.push(audio.clone());
        if preparation::fingerprint(&audio)? != observation.sha256 {
            return Err("Audio changed during registered rescan".into());
        }
    }
    let current = crate::scan_single(root, false).map_err(|e| e.to_string())?;
    if current
        .tracks
        .iter()
        .map(|track| &track.path)
        .collect::<std::collections::BTreeSet<_>>()
        != inputs.tracks.iter().map(|track| &track.path).collect()
    {
        return Err("Library contents changed during registered rescan".into());
    }
    let file = super::document(root);
    let _registry = coordination::Lock::acquire(&file)?;
    if super::bytes(&file)? != base.revision {
        return Err("Registry changed during rescan".into());
    }
    validate_owners(root, &final_audio)?;
    base.registry().validate_successor(&next)?;
    if next != *base.registry() {
        coordination::atomic_write_under_migration_lock(&file, &next)?;
    }
    Ok(())
}
