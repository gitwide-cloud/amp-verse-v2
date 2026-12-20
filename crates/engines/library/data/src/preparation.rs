//! Portable, versioned preparation beside the original audio file.
use crate::{Preparation, resolve, sidecar};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Cue {
    pub id: String,
    pub label: String,
    pub seconds: f64,
    pub kind: String,
    #[serde(default)]
    pub number: Option<u16>,
    #[serde(default, flatten)]
    pub extensions: std::collections::BTreeMap<String, serde_json::Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AnalysisInfo {
    pub engine: String,
    pub duration: f64,
    pub tempo_confidence: f64,
    pub key_confidence: f64,
    pub reviewed: bool,
}
/// Give legacy manual hot cues stable unused numbers without changing their IDs or positions.
pub fn assign_numbers(p: &mut Preparation) {
    let mut used: std::collections::HashSet<_> = p
        .manual_cues
        .iter()
        .chain(&p.cues)
        .filter_map(|c| c.number)
        .collect();
    for cue in &mut p.manual_cues {
        if cue.number.is_none()
            && let Some(number) = (1..=128).find(|n| !used.contains(n))
        {
            cue.number = Some(number);
            used.insert(number);
        }
    }
}
pub fn validate(p: &Preparation) -> Result<(), String> {
    if let Some(value) = p.extensions.get(crate::loudness::MIX_FIELD) {
        let measured: crate::loudness::MixLoudness = serde_json::from_value(value.clone())
            .map_err(|_| "Invalid main-section loudness measurement".to_string())?;
        if !measured.valid() {
            return Err("Invalid main-section loudness measurement".into());
        }
    }
    if p.schema_version.is_some_and(|v| v != 1) {
        return Err("Unsupported preparation schema".into());
    }
    if let Some(v) = p.extensions.get("energy")
        && !v
            .as_f64()
            .is_some_and(|v| v.is_finite() && (0. ..=1.).contains(&v))
    {
        return Err("Energy must be between 0 and 1".into());
    }
    if let Some(v) = p.extensions.get("rating")
        && !v.as_u64().is_some_and(|v| v <= 5)
    {
        return Err("Rating must be 0 to 5".into());
    }
    if let Some(v) = p.extensions.get("playback_rate")
        && !v
            .as_f64()
            .is_some_and(|v| v.is_finite() && (0.84..=1.16).contains(&v))
    {
        return Err("Playback rate must be between 0.84 and 1.16".into());
    }
    let mut numbers = std::collections::HashSet::new();
    for cue in p.manual_cues.iter().chain(&p.cues) {
        if let Some(n) = cue.number
            && (n == 0 || n > 128 || !numbers.insert(n))
        {
            return Err("Saved hot-cue numbers must be unique and between 1 and 128".into());
        }
    }
    let mut ids = std::collections::HashSet::new();
    for cue in p.cues.iter().chain(&p.manual_cues) {
        if cue.id.is_empty() || !ids.insert(&cue.id) || !cue.seconds.is_finite() || cue.seconds < 0.
        {
            return Err("Cue IDs must be unique and positions nonnegative".into());
        }
    }
    if let Some(a) = &p.analysis {
        if !a.duration.is_finite()
            || a.duration <= 0.
            || ![a.tempo_confidence, a.key_confidence]
                .iter()
                .all(|x| x.is_finite() && (0. ..=1.).contains(x))
        {
            return Err("Invalid analysis measurements".into());
        }
        if p.cue_out.is_some_and(|v| v > a.duration + 0.1)
            || p.cues
                .iter()
                .chain(&p.manual_cues)
                .any(|c| c.seconds > a.duration + 0.1)
        {
            return Err("Cue exceeds audio duration".into());
        }
    }
    if p.source_sha256
        .as_ref()
        .is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("Invalid source fingerprint".into());
    }
    Ok(())
}
pub fn fingerprint(path: &Path) -> Result<String, String> {
    let mut input = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
/// Read a legacy portable cue file only when it belongs to this root and
/// its saved fingerprint still identifies the relocated audio.
pub fn verified_previous(root: &Path, old: &Path, current: &Path) -> Option<Preparation> {
    if old
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
        || crate::song_registry::uses_registered_preparation(root).ok()?
    {
        return None;
    }
    let old_audio = root.join(old);
    if old_audio.try_exists().ok()? || crate::storage::root_for(&old_audio) != root {
        return None;
    }
    let file = portable(&old_audio);
    let bytes = if let Some(bytes) = crate::catalog_db::read(&file).ok()? {
        bytes
    } else {
        let file = file.canonicalize().ok()?;
        if !file.starts_with(root.join("ampdj/tracks"))
            || file.metadata().ok()?.len() > 4 * 1024 * 1024
        {
            return None;
        }
        fs::read(file).ok()?
    };
    let mut prior: Preparation = serde_json::from_slice(&bytes).ok()?;
    assign_numbers(&mut prior);
    prior.validate().ok()?;
    let expected = prior.source_sha256.as_deref()?;
    let path = resolve(root, current).ok()?;
    if !path.starts_with(root)
        || crate::storage::root_for(&path) != root
        || fingerprint(&path).ok()? != expected
    {
        return None;
    }
    Some(prior)
}

/// Preferred portable store. Legacy adjacent sidecars remain readable.
pub fn portable(path: &Path) -> std::path::PathBuf {
    let root = crate::storage::root_for(path);
    let relative = path.strip_prefix(&root).unwrap_or(path);
    let mut name = relative.as_os_str().to_os_string();
    name.push(".json");
    root.join("ampdj/tracks").join(name)
}
/// Shared preparation/lease address. Legacy callers can still explicitly
/// inspect `portable`, but writes and claims must use this guarded selector.
pub fn document(audio: &Path) -> Result<std::path::PathBuf, String> {
    Ok(crate::song_registry::active_target(audio)?
        .map(|target| target.document)
        .unwrap_or_else(|| portable(audio)))
}
fn legacy(path: &Path) -> std::path::PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".json");
    path.parent()
        .unwrap_or(Path::new("."))
        .join(".ampverse/tracks")
        .join(name)
}
fn record(path: &Path) -> std::io::Result<Vec<u8>> {
    if let Some(target) =
        crate::song_registry::active_target(path).map_err(std::io::Error::other)?
    {
        return target.read().map_err(std::io::Error::other);
    }
    if let Some(bytes) = crate::catalog_db::read(&portable(path)).map_err(std::io::Error::other)? {
        return Ok(bytes);
    }
    let mut error = None;
    for candidate in [portable(path), legacy(path), sidecar(path)] {
        match fs::read(candidate) {
            Ok(bytes) => return Ok(bytes),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.kind() == std::io::ErrorKind::NotADirectory =>
            {
                error = Some(e)
            }
            Err(e) => return Err(e),
        }
    }
    Err(error.unwrap())
}
/// Initial enrollment only: inspect retained path metadata without selecting it
/// as authority for any already registered song. No file is written here.
pub(crate) fn unregistered_record(path: &Path) -> Result<Option<Vec<u8>>, String> {
    if let Some(bytes) = crate::catalog_db::read(&portable(path))? {
        return Ok(Some(bytes));
    }
    for candidate in [portable(path), legacy(path), sidecar(path)] {
        match fs::symlink_metadata(&candidate) {
            Ok(stat) if !stat.is_file() || stat.file_type().is_symlink() => {
                return Err("New song metadata must be a regular record".into());
            }
            Ok(_) => return fs::read(candidate).map(Some).map_err(|e| e.to_string()),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(None)
}
pub fn revision(path: &Path) -> Option<Vec<u8>> {
    record(path).ok()
}
pub fn load(path: &Path) -> Result<Preparation, String> {
    load_with_revision(path).map(|(p, _)| p)
}
pub fn load_with_revision(path: &Path) -> Result<(Preparation, Option<Vec<u8>>), String> {
    match record(path) {
        Ok(bytes) => {
            let mut p: Preparation = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            assign_numbers(&mut p);
            crate::cue_policy::repair_legacy_entry(&mut p);
            p.validate()?;
            Ok((p, Some(bytes)))
        }
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                || e.kind() == std::io::ErrorKind::NotADirectory =>
        {
            Ok((Preparation::default(), None))
        }
        Err(e) => Err(e.to_string()),
    }
}
pub fn save(root: &Path, relative: &Path, p: &Preparation) -> Result<(), String> {
    save_record(root, relative, p, None, None, Publication::Normal, None)
}
pub fn save_if_unchanged(
    root: &Path,
    relative: &Path,
    p: &Preparation,
    expected: Option<&[u8]>,
) -> Result<(), String> {
    save_record(
        root,
        relative,
        p,
        Some(expected),
        None,
        Publication::Normal,
        None,
    )
}
/// Grid phase, tempo and anchors are one correction. Check them together under
/// the publication lock; unrelated cue/tag edits still use the normal merge.
pub fn save_grid_if_unchanged(
    root: &Path,
    relative: &Path,
    p: &Preparation,
    expected: Option<&[u8]>,
) -> Result<(), String> {
    save_record(
        root,
        relative,
        p,
        Some(expected),
        None,
        Publication::Grid,
        None,
    )
}
/// Explicit approval from an editor or reviewed offline proposal. Grid edits
/// archive active event timing and use the grouped grid revision guard.
/// Returns the approved proposal; reload to adopt any merged concurrent fields.
pub fn save_approved_metadata_if_unchanged(
    root: &Path,
    relative: &Path,
    draft: &Preparation,
    expected: Option<&[u8]>,
) -> Result<Preparation, String> {
    let original = match expected {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|e| e.to_string())?,
        None => Preparation::default(),
    };
    let (approved, grid_changed) = crate::grid_review::metadata_approval(&original, draft)?;
    if grid_changed {
        save_grid_if_unchanged(root, relative, &approved, expected)?;
    } else {
        save_if_unchanged(root, relative, &approved, expected)?;
    }
    Ok(approved)
}
pub fn publish_claimed(
    root: &Path,
    relative: &Path,
    p: &Preparation,
    expected: Option<&[u8]>,
    lease: &crate::coordination::Lease,
) -> Result<(), String> {
    save_record(
        root,
        relative,
        p,
        Some(expected),
        Some(lease),
        Publication::Normal,
        None,
    )
}
/// Publish an optional analyzer result as a proposal, including on unreviewed songs.
/// The active preparation must remain unchanged until a separate review action.
pub fn publish_proposal_claimed(
    root: &Path,
    relative: &Path,
    p: &Preparation,
    expected: Option<&[u8]>,
    lease: &crate::coordination::Lease,
) -> Result<(), String> {
    publish_optional(root, relative, p, expected, lease, None)
}
/// Cancellation is checked before work and again inside the final commit guard.
pub fn publish_proposal_claimed_cancellable(
    root: &Path,
    relative: &Path,
    p: &Preparation,
    expected: Option<&[u8]>,
    lease: &crate::coordination::Lease,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    publish_optional(root, relative, p, expected, lease, Some(cancel))
}
fn check_cancel(cancel: Option<&std::sync::atomic::AtomicBool>) -> Result<(), String> {
    if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
        return Err("Optional analysis cancelled; result not published".into());
    }
    Ok(())
}
fn publish_optional(
    root: &Path,
    relative: &Path,
    p: &Preparation,
    expected: Option<&[u8]>,
    lease: &crate::coordination::Lease,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    check_cancel(cancel)?;
    if p.source_sha256.is_none() {
        return Err("An optional analysis proposal requires a source fingerprint".into());
    }
    if lease.primary_analysis() {
        return Err("Optional proposals require a distinct analysis job identity".into());
    }
    save_record(
        root,
        relative,
        p,
        Some(expected),
        Some(lease),
        Publication::Proposal,
        cancel,
    )
}
// Test-only event injection exercises late cancellation through the real writer.
#[cfg(test)]
std::thread_local! {
    static OPTIONAL_COMMIT_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
#[path = "preparation/proposal_tests.rs"]
mod proposal_tests;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Publication {
    Normal,
    Grid,
    Proposal,
}
fn save_record(
    root: &Path,
    relative: &Path,
    p: &Preparation,
    expected: Option<Option<&[u8]>>,
    lease: Option<&crate::coordination::Lease>,
    publication: Publication,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    let (owner, path) = crate::music_sources::owner(root, relative).map_err(|e| e.to_string())?;
    if owner != root.canonicalize().map_err(|e| e.to_string())? {
        return save_record(&owner, &path, p, expected, lease, publication, cancel);
    }
    crate::storage::enroll(root)?;
    let _migration = crate::coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    p.validate()?;
    let audio = resolve(root, relative).map_err(|e| e.to_string())?;
    if let Some(expected) = &p.source_sha256
        && fingerprint(&audio)? != *expected
    {
        return Err("Audio changed since preparation; analyze it again".into());
    }
    crate::storage::register(&root.canonicalize().map_err(|e| e.to_string())?);
    let target = document(&audio)?;
    let metadata_folder = root.join("ampdj");
    if fs::symlink_metadata(&metadata_folder).is_ok_and(|m| m.file_type().is_symlink())
        || fs::symlink_metadata(target.parent().unwrap()).is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err("Portable metadata folders must not be symlinks".into());
    }
    fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
    if !target
        .parent()
        .unwrap()
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(root.canonicalize().map_err(|e| e.to_string())?)
    {
        return Err("Portable metadata must stay inside its library".into());
    }

    let device = if let Some(lease) = lease {
        lease.device.clone()
    } else {
        crate::coordination::device_id()?
    };
    let library = crate::coordination::library_id(root)?;
    let _lock = crate::coordination::Lock::acquire(&target)?;
    if let Some(lease) = lease {
        lease.verify_record_locked(&target, &library)?;
    }
    let (current, current_bytes) = load_with_revision(&audio)?;
    if publication == Publication::Proposal && current_bytes.as_deref() != expected.flatten() {
        return Err(
            "Preparation changed while optional analysis ran; reload before proposing".into(),
        );
    }
    let current_json = serde_json::to_value(&current).map_err(|e| e.to_string())?;
    let mut proposed = serde_json::to_value(p).map_err(|e| e.to_string())?;
    if expected.is_none()
        && current_bytes.is_some()
        && proposed.get("_amp_sync").is_none()
        && proposed != current_json
    {
        return Err(
            "Legacy metadata needs a read snapshot before editing; reload and use a guarded save"
                .into(),
        );
    }
    let mut base = if let Some(expected) = expected {
        let mut base: Preparation = if let Some(bytes) = expected {
            serde_json::from_slice(bytes).map_err(|e| e.to_string())?
        } else {
            Preparation::default()
        };
        assign_numbers(&mut base);
        serde_json::to_value(base).map_err(|e| e.to_string())?
    } else {
        if crate::coordination::revision(&proposed).revision
            != crate::coordination::revision(&current_json).revision
        {
            return Err("Metadata revision changed; reload before saving".into());
        }
        current_json.clone()
    };
    // Stage protected automatic deltas against CURRENT values: an energy-only
    // worker must not accidentally propose undoing a cue edited on another PC.
    let automatic_fields = [
        "_amp_sync",
        "source_sha256",
        "schema_version",
        "analysis_origin",
        "analysis_source_stat",
        "analysis_engine_checked",
        "analysis_recommendation",
        "analysis_proposals",
        "waveform",
        "waveform_overview",
    ];
    let keys: std::collections::BTreeSet<_> = base
        .as_object()
        .unwrap()
        .keys()
        .chain(proposed.as_object().unwrap().keys())
        .cloned()
        .collect();
    let changes_protected = keys
        .iter()
        .any(|key| !automatic_fields.contains(&key.as_str()) && proposed.get(key) != base.get(key));
    if let Some(lease) = lease
        && (publication == Publication::Proposal
            || ((current.manual_override
                || crate::beat_timeline::protected(&current)
                || !current.manual_cues.is_empty()
                || current.analysis.as_ref().is_some_and(|a| a.reviewed)
                || current
                    .extensions
                    .get("grid_reviewed")
                    .and_then(|v| v.as_bool())
                    == Some(true))
                && changes_protected))
    {
        let original = proposed.clone();
        let mut candidate = current_json.clone();
        for key in &keys {
            if original.get(key) != base.get(key) {
                if let Some(value) = original.get(key) {
                    candidate
                        .as_object_mut()
                        .unwrap()
                        .insert(key.clone(), value.clone());
                } else {
                    candidate.as_object_mut().unwrap().remove(key);
                }
            }
        }
        // The decoder returns a fresh suggestion inside locked preparation.
        // Stage that computed result rather than reconstructing a suggestion
        // from the approved top-level values that the decoder deliberately kept.
        if lease.primary_analysis()
            && original.get("analysis_recommendation") != base.get("analysis_recommendation")
            && let Some(suggestion) = original.get("analysis_recommendation")
        {
            let suggestion: Preparation =
                serde_json::from_value(suggestion.clone()).map_err(|e| e.to_string())?;
            suggestion.validate()?;
            candidate = serde_json::to_value(suggestion).map_err(|e| e.to_string())?;
            for key in automatic_fields.iter().filter(|&&key| {
                !matches!(
                    key,
                    "_amp_sync" | "analysis_recommendation" | "analysis_proposals"
                )
            }) {
                if let Some(value) = original.get(*key) {
                    candidate
                        .as_object_mut()
                        .unwrap()
                        .insert((*key).into(), value.clone());
                }
            }
        }
        for key in ["_amp_sync", "analysis_recommendation", "analysis_proposals"] {
            candidate.as_object_mut().unwrap().remove(key);
        }
        proposed = current_json.clone();
        // Nonconflicting derived assets/provenance may coexist with an approved cue.
        for key in automatic_fields.iter().filter(|&&k| {
            !matches!(
                k,
                "_amp_sync" | "analysis_recommendation" | "analysis_proposals"
            )
        }) {
            if publication != Publication::Proposal
                && original.get(*key) != base.get(*key)
                && (current_json.get(*key) == base.get(*key)
                    || current_json.get(*key) == original.get(*key))
                && let Some(value) = original.get(*key)
            {
                proposed
                    .as_object_mut()
                    .unwrap()
                    .insert((*key).into(), value.clone());
            }
        }

        let mut proposals = current_json
            .get("analysis_proposals")
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default();
        let (key, record) = lease.proposal_record(&candidate);
        proposals.insert(key, record);
        proposed.as_object_mut().unwrap().insert(
            "analysis_proposals".into(),
            serde_json::Value::Object(proposals),
        );
        if lease.primary_analysis() || current_json.get("analysis_recommendation").is_none() {
            proposed
                .as_object_mut()
                .unwrap()
                .insert("analysis_recommendation".into(), candidate);
        }
        base = current_json.clone();
    }
    if publication == Publication::Grid
        && crate::grid_review::GRID_FIELDS
            .iter()
            .any(|key| base.get(*key) != current_json.get(*key))
    {
        return Err(
            "Beat grid changed on another device; reload before approving this correction".into(),
        );
    }
    let merged = crate::coordination::merge(&base, &current_json, &proposed, &device, &library)?;
    let checked: Preparation = serde_json::from_value(merged).map_err(|e| e.to_string())?;
    checked.validate()?;
    if let Some(target) = crate::song_registry::active_target(&audio)? {
        target.validate(&checked)?;
    }
    // Refuse a metadata symlink instead of overwriting an unrelated file.
    if fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Metadata sidecar must be a regular file".into());
    }
    let mut temp = target.as_os_str().to_os_string();
    temp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    let temp = std::path::PathBuf::from(temp);
    let verify_before_commit = || {
        check_cancel(cancel)?;
        if publication == Publication::Proposal
            && p.source_sha256
                .as_ref()
                .is_none_or(|expected| fingerprint(&audio).as_ref() != Ok(expected))
        {
            return Err("Audio changed before optional proposal publication".into());
        }
        #[cfg(test)]
        if publication == Publication::Proposal {
            OPTIONAL_COMMIT_HOOK.with(|hook| {
                if let Some(callback) = hook.borrow_mut().take() {
                    callback();
                }
            });
        }
        check_cancel(cancel)?;
        if let Some(lease) = lease {
            lease.verify_record_locked(&target, &library)?;
        }
        Ok(())
    };
    let result = (|| {
        if crate::catalog_db::write_guarded(
            &target,
            &serde_json::to_vec(&checked).map_err(|e| e.to_string())?,
            verify_before_commit,
        )? {
            if let Some(lease) = lease {
                lease.finish_locked()?;
            }
            return Ok(());
        }
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        f.write_all(&serde_json::to_vec_pretty(&checked).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        verify_before_commit()?;
        fs::rename(&temp, &target).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        fs::File::open(target.parent().unwrap())
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        if let Some(lease) = lease {
            lease.finish_locked()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_and_extensions_round_trip() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("song.wav"), b"fixture").unwrap();
        let mut p:Preparation=serde_json::from_str(r#"{"cue_in":2.0,"cue_out":5.0,"bpm":120,"beat_offset":0.0,"stems":[],"future_data":{"a":1}}"#).unwrap();
        p.schema_version = Some(1);
        p.source_sha256 = Some(fingerprint(&d.path().join("song.wav")).unwrap());
        p.manual_cues.push(Cue {
            id: "local-1".into(),
            label: "Mix".into(),
            seconds: 3.,
            kind: "hotcue".into(),
            ..Default::default()
        });
        p.extensions
            .insert("energy".into(), serde_json::json!(0.65));
        p.extensions.insert("rating".into(), serde_json::json!(4));
        p.extensions
            .insert("playback_rate".into(), serde_json::json!(1.02));
        p.extensions
            .insert("title".into(), serde_json::json!("Reviewed title"));
        assign_numbers(&mut p);
        save(d.path(), Path::new("song.wav"), &p).unwrap();
        let mut loaded = load(&d.path().join("song.wav")).unwrap();
        let sync = loaded.extensions.remove("_amp_sync").unwrap();
        assert_eq!(loaded, p);
        p.extensions.insert("_amp_sync".into(), sync);
        assert_eq!(
            crate::scan(d.path()).unwrap().tracks[0].title,
            "Reviewed title"
        );
        save(d.path(), Path::new("song.wav"), &p).unwrap();
        fs::write(d.path().join("song.wav"), b"changed").unwrap();
        assert!(save(d.path(), Path::new("song.wav"), &p).is_err());
    }
    #[test]
    fn library_values_reject_out_of_range_data() {
        for (field, value) in [
            ("energy", serde_json::json!(1.5)),
            ("rating", serde_json::json!(6)),
            ("playback_rate", serde_json::json!(2.)),
        ] {
            let mut p = Preparation::default();
            p.extensions.insert(field.into(), value);
            assert!(p.validate().is_err());
        }
    }
    #[test]
    fn stale_background_writes_cannot_replace_newer_approved_metadata() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("song.wav"), b"fixture").unwrap();
        let first = Preparation::default();
        save(d.path(), Path::new("song.wav"), &first).unwrap();
        let before = revision(&d.path().join("song.wav")).unwrap();
        let mut corrected = load(&d.path().join("song.wav")).unwrap();
        corrected.cue_in = 2.;
        corrected.manual_override = true;
        save(d.path(), Path::new("song.wav"), &corrected).unwrap();
        let mut obsolete = first.clone();
        obsolete.cue_in = 1.;
        assert!(
            save_if_unchanged(d.path(), Path::new("song.wav"), &obsolete, Some(&before)).is_err()
        );
        assert_eq!(load(&d.path().join("song.wav")).unwrap().cue_in, 2.);
    }
    #[test]
    fn hotcue_numbers_and_future_fields_survive_roundtrip() {
        let mut p:Preparation=serde_json::from_value(serde_json::json!({"cue_in":0.,"cue_out":null,"bpm":null,"beat_offset":null,"manual_cues":[{"id":"first","label":"One","seconds":1.,"kind":"hotcue","number":2,"color":"red"},{"id":"second","label":"Two","seconds":2.,"kind":"hotcue"}]})).unwrap();
        assign_numbers(&mut p);
        assert_eq!(p.manual_cues[0].number, Some(2));
        assert_eq!(p.manual_cues[1].number, Some(1));
        assert_eq!(p.manual_cues[0].extensions["color"], "red");
        p.validate().unwrap();
        let p: Preparation = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p.manual_cues[0].extensions["color"], "red");
    }
    #[test]
    fn legacy_entry_runtime_repair_keeps_raw_revision_sidecar_and_source_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("original.wav");
        let source_bytes = b"original audio fixture must remain unchanged";
        fs::write(&audio, source_bytes).unwrap();
        let mut saved = Preparation {
            cue_in: 132.0202687,
            cue_out: Some(146.8362812),
            analysis: Some(AnalysisInfo {
                engine: "legacy-analysis-fixture".into(),
                duration: 149.699229,
                tempo_confidence: 0.,
                key_confidence: 0.,
                reviewed: false,
            }),
            ..Default::default()
        };
        saved.cues = vec![
            Cue {
                id: "auto-in".into(),
                kind: "boundary".into(),
                seconds: 1.686,
                ..Default::default()
            },
            Cue {
                id: "auto-mix-in".into(),
                kind: "mix-in".into(),
                seconds: saved.cue_in,
                ..Default::default()
            },
            Cue {
                id: "late-drop".into(),
                kind: "drop".into(),
                seconds: 132.,
                ..Default::default()
            },
        ];
        saved
            .extensions
            .insert("future_data".into(), serde_json::json!({"retain":true}));
        let mut raw = serde_json::to_vec_pretty(&saved).unwrap();
        raw.push(b'\n');
        let metadata = sidecar(&audio);
        fs::write(&metadata, &raw).unwrap();

        let (runtime, revision) = load_with_revision(&audio).unwrap();
        assert_eq!(
            runtime.cue_in, 1.686,
            "runtime must use the safe early boundary"
        );
        assert_eq!(runtime.cues[1].seconds, 1.686);
        assert_eq!(
            runtime.cues[2], saved.cues[2],
            "late drop remains optional guidance"
        );
        assert_eq!(runtime.cue_out, saved.cue_out);
        assert_eq!(runtime.analysis, saved.analysis);
        assert_eq!(
            runtime.extensions["future_data"],
            saved.extensions["future_data"]
        );
        assert_eq!(
            revision.as_deref(),
            Some(raw.as_slice()),
            "optimistic revision must be the original serialized bytes"
        );
        assert_ne!(serde_json::to_vec(&runtime).unwrap(), raw);
        assert_eq!(
            fs::read(&metadata).unwrap(),
            raw,
            "loading must not migrate the sidecar"
        );
        assert_eq!(
            fs::read(&audio).unwrap(),
            source_bytes,
            "loading must not rewrite original audio"
        );
        let (again, again_revision) = load_with_revision(&audio).unwrap();
        assert_eq!(again, runtime);
        assert_eq!(again_revision, revision);
    }
    #[test]
    fn canonical_store_overrides_legacy_without_editing_it() {
        let d = tempfile::tempdir().unwrap();
        let audio = d.path().join("song.wav");
        fs::write(&audio, b"fixture").unwrap();
        let old = Preparation {
            bpm: Some(120.),
            ..Default::default()
        };
        let legacy = serde_json::to_vec(&old).unwrap();
        fs::write(sidecar(&audio), &legacy).unwrap();
        assert_eq!(load(&audio).unwrap().bpm, Some(120.));
        let new = Preparation {
            bpm: Some(121.),
            ..Default::default()
        };
        let before = revision(&audio);
        save_if_unchanged(d.path(), Path::new("song.wav"), &new, before.as_deref()).unwrap();
        assert_eq!(load(&audio).unwrap().bpm, Some(121.));
        assert_eq!(fs::read(sidecar(&audio)).unwrap(), legacy);
        assert_eq!(crate::scan(d.path()).unwrap().tracks.len(), 1);
    }
    #[test]
    fn saved_spectral_measurements_round_trip_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.wav");
        fs::write(&audio, b"unchanged source").unwrap();
        let mut prepared = Preparation::default();
        prepared.extensions.insert(
            "section_activity".into(),
            serde_json::json!({
                "mid_weight": [0.9999999975788693, 0.9999999974301035],
                "spectral_flux": [0.00009602439788158921],
            }),
        );
        save(dir.path(), Path::new("song.wav"), &prepared).unwrap();
        let mut loaded = load(&audio).unwrap();
        loaded.extensions.remove("_amp_sync");
        assert_eq!(loaded, prepared);
        assert_eq!(fs::read(audio).unwrap(), b"unchanged source");
    }
    #[test]
    fn bad_cues_and_versions_rejected() {
        let mut p = Preparation {
            schema_version: Some(2),
            ..Default::default()
        };
        assert!(p.validate().is_err());
        p.schema_version = Some(1);
        p.manual_cues.push(Cue {
            id: "a".into(),
            label: "x".into(),
            seconds: f64::NAN,
            kind: "hotcue".into(),
            ..Default::default()
        });
        assert!(p.validate().is_err());
    }
}
