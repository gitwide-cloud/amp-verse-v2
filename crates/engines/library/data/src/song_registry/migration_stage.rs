//! Durable, inactive migration staging. No catalog, ledger or legacy record is
//! published here. A fresh verified plan is required even when resuming a stage.
use super::PreparationMigration;
use crate::coordination;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub struct StagingProgress {
    pub completed: usize,
    pub total: usize,
}

/// An immutable on-disk candidate, not an activated library. Retain the plan and
/// recheck it before any future publication; a ready marker is not authorization.
pub struct StagedMigration {
    directory: PathBuf,
    manifest: Manifest,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    library_id: String,
    catalog: bool,
    registry_sha256: String,
    records: BTreeMap<String, RecordSpec>,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RecordSpec {
    sha256: String,
    max_bytes: usize,
}
fn digest(value: &impl Serialize) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&serde_json::to_value(value).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?
        )
    ))
}
fn serialized_size(value: &impl Serialize) -> Result<usize, String> {
    serde_json::to_vec_pretty(value)
        .map(|bytes| bytes.len())
        .map_err(|e| e.to_string())
}
fn read(path: &Path, limit: usize) -> Result<Option<Value>, String> {
    match fs::symlink_metadata(path) {
        Ok(stat) if !stat.is_file() || stat.file_type().is_symlink() => {
            Err("Migration staging records must be regular files".into())
        }
        Ok(stat) => {
            if stat.len() > limit as u64 {
                return Err("Migration staging record exceeds expected size".into());
            }
            let mut bytes = Vec::new();
            fs::File::open(path)
                .map_err(|e| e.to_string())?
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > limit {
                return Err("Migration staging record grew beyond expected size".into());
            }
            serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| format!("Invalid migration staging record: {e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
fn retain_or_write(path: &Path, value: &impl Serialize) -> Result<(), String> {
    if let Some(existing) = read(path, serialized_size(value)?)? {
        if digest(&existing)? != digest(value)? {
            return Err("Migration staging record differs; existing candidate retained".into());
        }
        return Ok(());
    }
    coordination::atomic_write(path, value)
}
impl PreparationMigration {
    fn staging_manifest(&self) -> Result<Manifest, String> {
        let mut records = BTreeMap::new();
        for record in self.records() {
            let record = record?;
            records.insert(
                record.song_id().into(),
                RecordSpec {
                    sha256: digest(record.value())?,
                    max_bytes: serialized_size(record.value())?,
                },
            );
        }
        Ok(Manifest {
            version: 1,
            library_id: self.binding.library_id.clone(),
            catalog: self.binding.catalog,
            registry_sha256: digest(self.registry())?,
            records,
        })
    }
    /// Write an inactive candidate on a worker. Cancellation/error retains valid
    /// partial records; repeating with the same plan resumes without replacing
    /// them. A different plan uses a different directory. Never sweep candidates.
    pub fn stage(
        &self,
        mut progress: impl FnMut(StagingProgress) -> Result<(), String>,
    ) -> Result<StagedMigration, String> {
        self.verify()?;
        let manifest = self.staging_manifest()?;
        let metadata =
            fs::symlink_metadata(self.root().join("ampdj")).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err("Migration metadata folder must be a real directory".into());
        }
        let parent = self.root().join("ampdj/identity-staging");
        coordination::directory(&parent)?;
        let _stage = coordination::Lock::acquire(&parent.join("publication"))?;
        let directory = parent.join(digest(&manifest)?);
        coordination::directory(&directory)?;
        let staged = StagedMigration {
            directory,
            manifest,
        };
        retain_or_write(&staged.directory.join("manifest.json"), &staged.manifest)?;
        retain_or_write(&staged.directory.join("registry.json"), self.registry())?;
        let total = staged.manifest.records.len();
        progress(StagingProgress {
            completed: 0,
            total,
        })?;
        for (index, record) in self.records().enumerate() {
            let record = record?;
            retain_or_write(
                &staged.directory.join(format!("{}.json", record.song_id())),
                record.value(),
            )?;
            progress(StagingProgress {
                completed: index + 1,
                total,
            })?;
        }
        // Existing writers use this same root lock. Source/preparation evidence
        // is checked again after I/O, before declaring the candidate complete.
        let _migration = coordination::Lock::acquire(&self.root().join("ampdj/catalog-migration"))?;
        staged.verify_contents(self, || {
            progress(StagingProgress {
                completed: total,
                total,
            })
        })?;
        retain_or_write(
            &staged.directory.join("ready.json"),
            &serde_json::json!({
                "version":1,"manifest_sha256":digest(&staged.manifest)?
            }),
        )?;
        Ok(staged)
    }
}
impl StagedMigration {
    /// Initialize unused canonical records in an existing catalog. This neither
    /// adopts the registry nor changes the library format. Identical seeded
    /// records are retained; conflicting data requires review. Call on a worker.
    pub fn initialize_catalog(
        &self,
        plan: &PreparationMigration,
        progress: impl FnMut(StagingProgress) -> Result<(), String>,
    ) -> Result<usize, String> {
        self.initialize_catalog_mode(plan, progress, false)
    }
    pub(super) fn initialize_catalog_under_lock(
        &self,
        plan: &PreparationMigration,
        progress: impl FnMut(StagingProgress) -> Result<(), String>,
    ) -> Result<usize, String> {
        self.initialize_catalog_mode(plan, progress, true)
    }
    fn initialize_catalog_mode(
        &self,
        plan: &PreparationMigration,
        progress: impl FnMut(StagingProgress) -> Result<(), String>,
        locked: bool,
    ) -> Result<usize, String> {
        if !plan.binding.catalog {
            return Err("This initialization step requires an existing catalog".into());
        }
        let callback = std::cell::RefCell::new(progress);
        let completed = std::cell::Cell::new(0);
        let notify = |count| {
            let mut callback = callback
                .try_borrow_mut()
                .map_err(|_| "Initialization progress callback is already active".to_string())?;
            (*callback)(StagingProgress {
                completed: count,
                total: plan.record_count(),
            })
        };
        if locked {
            crate::catalog_db::initialize_locked(
                plan.root(),
                plan.records(),
                || self.verify_with_progress(plan, || notify(completed.get())),
                |count| {
                    completed.set(count);
                    notify(count)
                },
            )
        } else {
            crate::catalog_db::initialize(
                plan.root(),
                plan.records(),
                || self.verify_with_progress(plan, || notify(completed.get())),
                |count| {
                    completed.set(count);
                    notify(count)
                },
            )
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn record_count(&self) -> usize {
        self.manifest.records.len()
    }

    /// Revalidate against a live plan, not just the ready marker. No writes.
    pub fn verify(&self, plan: &PreparationMigration) -> Result<(), String> {
        self.verify_with_progress(plan, || Ok(()))
    }
    pub(super) fn verify_with_progress(
        &self,
        plan: &PreparationMigration,
        advanced: impl FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.verify_contents(plan, advanced)?;
        let ready = read(
            &self.directory.join("ready.json"),
            serialized_size(&self.ready()?)?,
        )?
        .ok_or("Migration candidate is incomplete")?;
        if ready != self.ready()? {
            return Err("Migration ready marker changed".into());
        }
        Ok(())
    }
    fn ready(&self) -> Result<Value, String> {
        Ok(serde_json::json!({"version":1,"manifest_sha256":digest(&self.manifest)?}))
    }
    fn verify_contents(
        &self,
        plan: &PreparationMigration,
        mut advanced: impl FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        plan.verify()?;
        plan.verify_source_content(&mut advanced)?;
        if self.manifest != plan.staging_manifest()?
            || self.directory
                != plan
                    .root()
                    .join("ampdj/identity-staging")
                    .join(digest(&self.manifest)?)
        {
            return Err("Migration candidate belongs to another plan".into());
        }
        for directory in [
            plan.root().join("ampdj"),
            plan.root().join("ampdj/identity-staging"),
            self.directory.clone(),
        ] {
            let stat = fs::symlink_metadata(directory).map_err(|e| e.to_string())?;
            if stat.file_type().is_symlink() || !stat.is_dir() {
                return Err("Migration staging folders must be real directories".into());
            }
        }
        let manifest = read(
            &self.directory.join("manifest.json"),
            serialized_size(&self.manifest)?,
        )?
        .ok_or("Missing migration manifest")?;
        if serde_json::from_value::<Manifest>(manifest).map_err(|e| e.to_string())? != self.manifest
        {
            return Err("Migration manifest changed".into());
        }
        let registry = read(
            &self.directory.join("registry.json"),
            serialized_size(plan.registry())?,
        )?
        .ok_or("Missing staged registry")?;
        if digest(&registry)? != self.manifest.registry_sha256 {
            return Err("Staged registry changed".into());
        }
        for (id, spec) in &self.manifest.records {
            let value = read(&self.directory.join(format!("{id}.json")), spec.max_bytes)?
                .ok_or("Missing staged preparation")?;
            if digest(&value)? != spec.sha256 {
                return Err("Staged preparation changed".into());
            }
        }
        // Verify any existing ready marker too; a corrupt prior attempt cannot
        // be silently blessed. Absence is expected until stage() finishes.
        if let Some(ready) = read(
            &self.directory.join("ready.json"),
            serialized_size(&self.ready()?)?,
        )? && ready != self.ready()?
        {
            return Err("Migration ready marker changed".into());
        }
        advanced()?;
        // Hash callbacks and additional-source writers can edit preparation
        // during the long content pass. Recheck immediately before readiness.
        plan.verify()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song_registry::prepare_scan;
    fn fixture() -> (
        tempfile::TempDir,
        PreparationMigration,
        Vec<(PathBuf, Vec<u8>)>,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        coordination::library_id(&root).unwrap();
        let mut originals = Vec::new();
        for i in 0..20 {
            let audio = root.join(format!("song-{i}.wav"));
            fs::write(&audio, [i]).unwrap();
            let document = crate::preparation::portable(&audio);
            fs::create_dir_all(document.parent().unwrap()).unwrap();
            let data = serde_json::to_vec(&crate::Preparation {
                cue_in: i as f64,
                manual_override: true,
                ..Default::default()
            })
            .unwrap();
            fs::write(&document, &data).unwrap();
            originals.push((audio, vec![i]));
            originals.push((document, data));
        }
        let plan = prepare_scan(&root, |_| Ok(()))
            .unwrap()
            .into_preparation_migration("test-device")
            .unwrap();
        (temp, plan, originals)
    }
    fn unchanged(plan: &PreparationMigration, originals: &[(PathBuf, Vec<u8>)]) {
        for (path, bytes) in originals {
            assert_eq!(fs::read(path).unwrap(), *bytes);
        }
        assert!(!plan.root().join("ampdj/song-registry.json").exists());
        assert!(!plan.root().join("ampdj/tracks/song-id").exists());
    }
    #[test]
    fn cancellation_at_every_record_resumes_after_replanning_without_activation() {
        for cancel_at in 0..=20 {
            let (_temp, plan, originals) = fixture();
            let result = plan.stage(|p| {
                if p.completed == cancel_at {
                    Err("cancelled".into())
                } else {
                    Ok(())
                }
            });
            assert!(result.err().unwrap().contains("cancelled"));
            let parent = plan.root().join("ampdj/identity-staging");
            let directory = fs::read_dir(&parent)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.is_dir())
                .unwrap();
            assert!(!directory.join("ready.json").exists());
            let retained: Vec<_> = fs::read_dir(&directory)
                .unwrap()
                .map(|e| {
                    let path = e.unwrap().path();
                    let bytes = fs::read(&path).unwrap();
                    (path, bytes)
                })
                .collect();
            // Drop the process-owned plan and reconstruct from live evidence.
            let root = plan.root().to_path_buf();
            drop(plan);
            let rebuilt = prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("test-device")
                .unwrap();
            let staged = rebuilt
                .stage(|p| {
                    assert_eq!(p.total, 20);
                    Ok(())
                })
                .unwrap();
            assert_eq!(staged.directory(), directory);
            assert_eq!(staged.record_count(), 20);
            staged.verify(&rebuilt).unwrap();
            for (path, bytes) in retained {
                assert_eq!(fs::read(path).unwrap(), bytes);
            }
            unchanged(&rebuilt, &originals);
        }
    }
    #[test]
    fn altered_stage_or_source_cannot_be_blessed_by_retry() {
        for change in [
            "record",
            "registry",
            "manifest",
            "ready",
            "source",
            "missing-ready",
        ] {
            let (_temp, plan, originals) = fixture();
            let staged = plan.stage(|_| Ok(())).unwrap();
            match change {
                "record" => {
                    let id = plan.registry().songs.keys().next().unwrap();
                    fs::write(staged.directory().join(format!("{id}.json")), b"{}").unwrap();
                }
                "registry" => fs::write(staged.directory().join("registry.json"), b"{}").unwrap(),
                "manifest" => fs::write(staged.directory().join("manifest.json"), b"{}").unwrap(),
                "ready" => fs::write(staged.directory().join("ready.json"), b"{}").unwrap(),
                "source" => fs::write(&originals[1].0, b"{}").unwrap(),
                "missing-ready" => fs::remove_file(staged.directory().join("ready.json")).unwrap(),
                _ => unreachable!(),
            }
            assert!(staged.verify(&plan).is_err(), "{change}");
            if change != "missing-ready" {
                assert!(plan.stage(|_| Ok(())).is_err(), "{change}");
            }
            if change != "source" {
                unchanged(&plan, &originals);
            }
        }
    }
    #[test]
    fn equal_length_audio_replacement_with_preserved_timestamp_is_rejected() {
        let (_temp, plan, originals) = fixture();
        let staged = plan.stage(|_| Ok(())).unwrap();
        let path = &originals[0].0;
        let modified = fs::metadata(path).unwrap().modified().unwrap();
        fs::write(path, [255]).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), modified);
        assert!(
            staged
                .verify(&plan)
                .unwrap_err()
                .contains("Audio content changed")
        );
        assert!(
            plan.stage(|_| Ok(()))
                .err()
                .unwrap()
                .contains("Audio content changed")
        );
    }
    #[test]
    fn oversized_candidate_is_rejected_before_json_allocation() {
        let (_temp, plan, _originals) = fixture();
        let staged = plan.stage(|_| Ok(())).unwrap();
        let id = plan.registry().songs.keys().next().unwrap();
        let file = fs::OpenOptions::new()
            .write(true)
            .open(staged.directory().join(format!("{id}.json")))
            .unwrap();
        file.set_len(64 * 1024 * 1024).unwrap();
        assert!(staged.verify(&plan).unwrap_err().contains("expected size"));
        assert!(
            plan.stage(|_| Ok(()))
                .err()
                .unwrap()
                .contains("expected size")
        );
    }
    #[test]
    fn cancellation_is_checked_inside_final_audio_rehash() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        coordination::library_id(&root).unwrap();
        fs::write(root.join("long.wav"), vec![7; 3 * 1024 * 1024]).unwrap();
        let plan = prepare_scan(&root, |_| Ok(()))
            .unwrap()
            .into_preparation_migration("test-device")
            .unwrap();
        let mut calls = 0;
        let result = plan.stage(|_| {
            calls += 1;
            if calls == 4 {
                Err("cancel rehash".into())
            } else {
                Ok(())
            }
        });
        assert!(result.err().unwrap().contains("cancel rehash"));
        let directory = fs::read_dir(root.join("ampdj/identity-staging"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.is_dir())
            .unwrap();
        assert!(!directory.join("ready.json").exists());
    }

    #[test]
    fn preparation_edit_during_final_rehash_keeps_candidate_incomplete() {
        let (_temp, plan, originals) = fixture();
        let mut calls = 0;
        let result = plan.stage(|p| {
            calls += 1;
            // Initial progress +20 staged records, then final audio rehash.
            if calls == 22 {
                assert_eq!(p.completed, p.total);
                let mut changed: Value = serde_json::from_slice(&originals[1].1).unwrap();
                changed["cue_in"] = 9.99.into();
                fs::write(&originals[1].0, serde_json::to_vec(&changed).unwrap()).unwrap();
            }
            Ok(())
        });
        let error = result.err().unwrap();
        assert!(error.contains("preparation changed"), "{error}");
        let directory = fs::read_dir(plan.root().join("ampdj/identity-staging"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.is_dir())
            .unwrap();
        assert!(!directory.join("ready.json").exists());
        assert!(!plan.root().join("ampdj/song-registry.json").exists());
    }

    #[test]
    fn source_edit_during_staging_keeps_candidate_incomplete() {
        let (_temp, plan, originals) = fixture();
        let result = plan.stage(|p| {
            if p.completed == p.total {
                fs::write(&originals[1].0, b"{}").unwrap();
            }
            Ok(())
        });
        assert!(result.is_err());
        let parent = plan.root().join("ampdj/identity-staging");
        let directory = fs::read_dir(parent)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.is_dir())
            .unwrap();
        assert!(!directory.join("ready.json").exists());
        assert!(!plan.root().join("ampdj/song-registry.json").exists());
    }
}
