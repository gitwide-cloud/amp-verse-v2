//! Recoverable metadata-only authority switch. Preparation is initialized first;
//! only the final format-3 marker commits activation. Format4 fences incomplete
//! transactions from ordinary readers/writers. Original preparation is retained.
use super::{PreparationMigration, Registry, StagedMigration, StagingProgress, prepared_song};
use crate::coordination;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
const MAX_JOURNAL_BYTES: u64 = 128 * 1024 * 1024;
#[derive(Debug, PartialEq, Eq)]
pub enum ActivationRecovery {
    None,
    RolledBack,
    Committed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Journal,
    Fence,
    Registry,
    Commit,
    Finished,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u32,
    token: String,
    library_id: String,
    original_marker: String,
    original_registry: Option<String>,
    next_registry: String,
    next_marker: String,
    status: Status,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Prepared,
    Committed,
    RolledBack,
}
fn journal_file(root: &Path) -> PathBuf {
    root.join("ampdj/identity-activation.json")
}
fn marker_file(root: &Path) -> PathBuf {
    root.join("ampdj/library.json")
}
fn registry_file(root: &Path) -> PathBuf {
    root.join("ampdj/song-registry.json")
}
fn read_optional(path: &Path, limit: u64) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Ok(stat) if !stat.is_file() || stat.file_type().is_symlink() => {
            Err("Identity transaction records must be regular files".into())
        }
        Ok(stat) => {
            if stat.len() > limit {
                return Err("Identity transaction record exceeds its byte budget".into());
            }
            let mut bytes = Vec::new();
            fs::File::open(path)
                .map_err(|e| e.to_string())?
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() as u64 > limit {
                return Err("Identity transaction record grew beyond its byte budget".into());
            }
            String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| e.to_string())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
fn parse(value: &str) -> Result<Value, String> {
    serde_json::from_str(value).map_err(|e| e.to_string())
}
fn fence(journal: &Journal) -> Result<String, String> {
    let mut marker = parse(&journal.original_marker)?;
    marker["version"] = 4.into();
    marker["preparation"] = "identity-migration".into();
    marker["identity_activation"] = journal.token.clone().into();
    let bound = serde_json::to_vec(&(
        journal.version,
        &journal.token,
        &journal.library_id,
        &journal.original_marker,
        &journal.original_registry,
        &journal.next_registry,
        &journal.next_marker,
    ))
    .map_err(|e| e.to_string())?;
    marker["identity_activation_sha256"] = format!("{:x}", Sha256::digest(bound)).into();
    serde_json::to_string(&marker).map_err(|e| e.to_string())
}
fn write_journal(root: &Path, journal: &Journal) -> Result<(), String> {
    let bytes = serde_json::to_vec(journal).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_JOURNAL_BYTES {
        return Err("Identity transaction journal exceeds its byte budget".into());
    }
    coordination::atomic_identity_bytes(&journal_file(root), &bytes)
}
fn validate_journal(journal: &Journal) -> Result<(), String> {
    if journal.version != 1
        || uuid::Uuid::parse_str(&journal.token).is_err()
        || uuid::Uuid::parse_str(&journal.library_id).is_err()
    {
        return Err("Invalid identity activation journal".into());
    }
    let original = parse(&journal.original_marker)?;
    let next = parse(&journal.next_marker)?;
    if !matches!(original["version"].as_u64(), Some(1 | 2))
        || original["id"] != journal.library_id
        || next["id"] != journal.library_id
        || next["version"] != 3
        || next["preparation"] != "song-id"
        || next["identity_activation"] != journal.token
        || !matches!(next["store"].as_str(), Some("json" | "catalog.ampdb"))
    {
        return Err("Activation journal changes library ownership or format incorrectly".into());
    }
    let next_registry: Registry =
        serde_json::from_str(&journal.next_registry).map_err(|e| e.to_string())?;
    next_registry.validate()?;
    if let Some(original) = &journal.original_registry {
        let previous: Registry = serde_json::from_str(original).map_err(|e| e.to_string())?;
        previous.validate()?;
        previous.validate_successor(&next_registry)?;
    }
    Ok(())
}
fn finish_journal(root: &Path, journal: &Journal) -> Result<(), String> {
    if journal.status == Status::Prepared {
        return Err("Cannot archive an incomplete activation".into());
    }
    write_journal(root, journal)?;
    let history = root.join("ampdj/identity-activation-history");
    coordination::directory(&history)?;
    let target = history.join(format!("{}.json", journal.token));
    let value = serde_json::to_value(journal).map_err(|e| e.to_string())?;
    if let Some(existing) = read_optional(&target, MAX_JOURNAL_BYTES)? {
        if parse(&existing)? != value {
            return Err("Existing activation history differs; review cleanup".into());
        }
    } else {
        coordination::atomic_identity_bytes(
            &target,
            &serde_json::to_vec(journal).map_err(|e| e.to_string())?,
        )?;
    }
    let pending = read_optional(&journal_file(root), MAX_JOURNAL_BYTES)?
        .ok_or("Pending activation journal disappeared")?;
    if parse(&pending)? != value {
        return Err("Pending activation journal changed; review cleanup".into());
    }
    fs::remove_file(journal_file(root)).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    fs::File::open(root.join("ampdj"))
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}
/// Caller holds root metadata, registry and marker locks. Recovery never changes
/// preparation: an incomplete switch restores exact old registry/marker bytes.
fn recover_locked(root: &Path, journal: &mut Journal) -> Result<ActivationRecovery, String> {
    validate_journal(journal)?;
    let marker = read_optional(&marker_file(root), MAX_JOURNAL_BYTES)?
        .ok_or("Activation identity marker is missing; review recovery")?;
    let current = parse(&marker)?;
    if current["version"] == 3
        && current["id"] == journal.library_id
        && current["identity_activation"] == journal.token
    {
        // Commit already happened. Never roll back newer user cue edits or later
        // registered songs because the process died before marking the journal.
        let registry = super::load(root)?;
        let expected: Registry =
            serde_json::from_str(&journal.next_registry).map_err(|e| e.to_string())?;
        expected
            .validate_successor(registry.registry())
            .map_err(|error| {
                format!("Committed activation lost identity evidence; review recovery: {error}")
            })?;
        prepared_song::library_binding(root)?;
        journal.status = Status::Committed;
        finish_journal(root, journal)?;
        crate::library_commits::committed(&registry_file(root));
        return Ok(ActivationRecovery::Committed);
    }
    if journal.status == Status::RolledBack {
        let registry = read_optional(&registry_file(root), MAX_JOURNAL_BYTES)?;
        if marker != journal.original_marker || registry != journal.original_registry {
            return Err(
                "Rolled-back journal does not match restored metadata; review recovery".into(),
            );
        }
        finish_journal(root, journal)?;
        return Ok(ActivationRecovery::RolledBack);
    }
    let expected_fence = parse(&fence(journal)?)?;
    let original = parse(&journal.original_marker)?;
    if current != expected_fence && current != original {
        return Err("Unexpected library identity state; recovery requires review".into());
    }
    if journal.status == Status::Committed {
        return Err("Committed activation marker was replaced; recovery requires review".into());
    }
    let registry = read_optional(&registry_file(root), MAX_JOURNAL_BYTES)?;
    if registry != journal.original_registry
        && registry.as_deref() != Some(journal.next_registry.as_str())
    {
        return Err("Registry changed outside the activation; recovery requires review".into());
    }
    if current == original && registry != journal.original_registry {
        return Err(
            "Registry changed before the activation fence; recovery requires review".into(),
        );
    }
    match &journal.original_registry {
        Some(bytes) => coordination::atomic_identity_bytes(&registry_file(root), bytes.as_bytes())?,
        None => {
            if registry.is_some() {
                fs::remove_file(registry_file(root)).map_err(|e| e.to_string())?;
            }
        }
    }
    coordination::atomic_identity_bytes(&marker_file(root), journal.original_marker.as_bytes())?;
    journal.status = Status::RolledBack;
    finish_journal(root, journal)?;
    crate::library_commits::committed(&registry_file(root));
    Ok(ActivationRecovery::RolledBack)
}
/// Complete a committed journal or roll an interrupted switch back to its exact
/// previous metadata authority. Does not start playback or retry activation.
pub fn recover_activation(root: &Path) -> Result<ActivationRecovery, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    match fs::symlink_metadata(journal_file(&root)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ActivationRecovery::None);
        }
        Err(error) => return Err(error.to_string()),
        Ok(_) => (),
    }
    coordination::directory(&root.join("ampdj"))?;
    let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    let Some(raw) = read_optional(&journal_file(&root), MAX_JOURNAL_BYTES)? else {
        return Ok(ActivationRecovery::None);
    };
    let mut journal: Journal = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let _registry = coordination::Lock::acquire(&registry_file(&root))?;
    let _marker = coordination::Lock::acquire(&marker_file(&root))?;
    recover_locked(&root, &mut journal)
}
/// Validate the current activation scope before expensive audio hashing.
/// Additional physical roots retain their own preparation authority.
pub fn validate_activation_scope(root: &Path) -> Result<(), String> {
    if !crate::music_sources::list(root)?.is_empty() {
        return Err(
            "Additional-source ownership must be migrated explicitly before activation".into(),
        );
    }
    Ok(())
}
fn validate_plan_scope(plan: &PreparationMigration) -> Result<(), String> {
    validate_activation_scope(plan.root())?;
    plan.validate_single_owner()
}
fn check_inputs(plan: &PreparationMigration) -> Result<(), String> {
    let current = crate::scan_job_inputs(plan.root()).map_err(|e| e.to_string())?;
    let paths: std::collections::BTreeSet<_> = current
        .tracks
        .iter()
        .map(|track| track.path.to_string_lossy().replace('\\', "/"))
        .collect();
    let expected: std::collections::BTreeSet<_> = plan
        .registry()
        .songs
        .values()
        .flat_map(|song| song.present.iter().cloned())
        .collect();
    if paths != expected {
        return Err("Music files changed after review; scan again before activation".into());
    }
    Ok(())
}
fn check_initialized(plan: &PreparationMigration) -> Result<(), String> {
    for record in plan.records() {
        let record = record?;
        let target = prepared_song::document(plan.root(), record.song_id())?;
        let bytes = prepared_song::read_record(plan.root(), &target, plan.binding.catalog)?;
        if serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string())? != *record.value() {
            return Err("Initialized ID preparation changed; review activation again".into());
        }
    }
    Ok(())
}
fn initialize_json_locked(
    plan: &PreparationMigration,
    mut progress: impl FnMut(StagingProgress) -> Result<(), String>,
) -> Result<(), String> {
    coordination::directory(&plan.root().join("ampdj/tracks"))?;
    coordination::directory(&plan.root().join("ampdj/tracks/song-id"))?;
    for (i, record) in plan.records().enumerate() {
        let record = record?;
        let target = prepared_song::document(plan.root(), record.song_id())?;
        if let Some(raw) = read_optional(&target, MAX_JOURNAL_BYTES)? {
            if parse(&raw)? != *record.value() {
                return Err("Existing ID preparation differs; review activation".into());
            }
        } else {
            coordination::atomic_write_under_migration_lock(&target, record.value())?;
        }
        progress(StagingProgress {
            completed: i + 1,
            total: plan.record_count(),
        })?;
    }
    Ok(())
}
impl StagedMigration {
    /// Explicit reviewed activation of one physical music root. Additional
    /// sources must not be silently enrolled through another owner's metadata.
    /// After final verification the short authority switch is non-cancellable.
    pub fn activate(
        &self,
        plan: &PreparationMigration,
        progress: impl FnMut(StagingProgress) -> Result<(), String>,
    ) -> Result<(), String> {
        self.activate_checked(plan, progress, |_| Ok(()))
    }
    /// Full backup is taken before preparation initialization or authority
    /// changes, under the same root migration lock held through the commit.
    pub fn activate_with_backup(
        &self,
        plan: &PreparationMigration,
        parent: &Path,
        progress: impl FnMut(StagingProgress) -> Result<(), String>,
        mut backup_progress: impl FnMut(usize, usize) -> Result<(), String>,
    ) -> Result<super::LibraryBackup, String> {
        let mut saved = None;
        self.activate_transaction(plan,progress,|_|Ok(()),||{
            let _catalog=coordination::Lock::acquire(&plan.root().join("ampdj/catalog-publication"))?;
            let backup=super::library_backup::create_locked(plan.root(),parent,&mut backup_progress)?;
            let pointer=serde_json::json!({"version":1,"library_id":plan.binding.library_id,"backup":backup.path});
            coordination::atomic_identity_bytes(&plan.root().join("ampdj/permanent-id-beta.json"),&serde_json::to_vec(&pointer).map_err(|e|e.to_string())?)?;
            saved=Some(backup);Ok(())
        })?;
        saved.ok_or_else(|| "Activation completed without its required backup receipt".into())
    }
    fn activate_checked(
        &self,
        plan: &PreparationMigration,
        progress: impl FnMut(StagingProgress) -> Result<(), String>,
        checkpoint: impl FnMut(Step) -> Result<(), String>,
    ) -> Result<(), String> {
        self.activate_transaction(plan, progress, checkpoint, || Ok(()))
    }
    fn activate_transaction(
        &self,
        plan: &PreparationMigration,
        mut progress: impl FnMut(StagingProgress) -> Result<(), String>,
        mut checkpoint: impl FnMut(Step) -> Result<(), String>,
        mut before_commit: impl FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let root = plan.root();
        validate_plan_scope(plan)?;
        recover_activation(root)?;
        let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
        self.verify_with_progress(plan, || {
            progress(StagingProgress {
                completed: 0,
                total: plan.record_count(),
            })
        })?;
        // Bind the full pre-initialization backup while every current writer is
        // excluded. No lock is released between this snapshot and the commit.
        before_commit()?;
        if plan.binding.catalog {
            self.initialize_catalog_under_lock(plan, &mut progress)?;
        } else {
            initialize_json_locked(plan, &mut progress)?;
        }
        let _registry = coordination::Lock::acquire(&registry_file(root))?;
        let _marker = coordination::Lock::acquire(&marker_file(root))?;
        let original_marker = read_optional(&marker_file(root), MAX_JOURNAL_BYTES)?
            .ok_or("Library identity is missing")?;
        let original_registry = read_optional(&registry_file(root), MAX_JOURNAL_BYTES)?;
        self.verify_with_progress(plan, || {
            progress(StagingProgress {
                completed: plan.record_count(),
                total: plan.record_count(),
            })
        })?;
        check_initialized(plan)?;
        validate_plan_scope(plan)?;
        check_inputs(plan)?;
        let token = coordination::token();
        let mut next_marker = parse(&original_marker)?;
        next_marker["version"] = 3.into();
        next_marker["preparation"] = "song-id".into();
        next_marker["store"] = if plan.binding.catalog {
            "catalog.ampdb"
        } else {
            "json"
        }
        .into();
        next_marker["identity_activation"] = token.clone().into();
        let mut journal = Journal {
            version: 1,
            token,
            library_id: plan.binding.library_id.clone(),
            original_marker,
            original_registry,
            next_registry: serde_json::to_string(plan.registry()).map_err(|e| e.to_string())?,
            next_marker: serde_json::to_string(&next_marker).map_err(|e| e.to_string())?,
            status: Status::Prepared,
        };
        validate_journal(&journal)?;
        write_journal(root, &journal)?;
        let operation = (|| {
            checkpoint(Step::Journal)?;
            coordination::atomic_identity_bytes(&marker_file(root), fence(&journal)?.as_bytes())?;
            checkpoint(Step::Fence)?;
            coordination::atomic_identity_bytes(
                &registry_file(root),
                journal.next_registry.as_bytes(),
            )?;
            checkpoint(Step::Registry)?;
            validate_plan_scope(plan)?;
            coordination::atomic_identity_bytes(
                &marker_file(root),
                journal.next_marker.as_bytes(),
            )?;
            checkpoint(Step::Commit)?;
            journal.status = Status::Committed;
            finish_journal(root, &journal)?;
            crate::library_commits::committed(&registry_file(root));
            checkpoint(Step::Finished)
        })();
        if let Err(error) = operation {
            let recovered = recover_locked(root, &mut journal).map_err(|recovery| {
                let committed = read_optional(&marker_file(root), MAX_JOURNAL_BYTES)
                    .ok()
                    .flatten()
                    .and_then(|raw| parse(&raw).ok())
                    .is_some_and(|marker| {
                        marker["version"] == 3 && marker["identity_activation"] == journal.token
                    });
                if committed {
                    format!("Activation committed; journal cleanup needs retry: {recovery}")
                } else {
                    format!("{error}; automatic activation recovery failed: {recovery}")
                }
            })?;
            if recovered == ActivationRecovery::Committed {
                return Ok(());
            }
            return Err(error);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;
