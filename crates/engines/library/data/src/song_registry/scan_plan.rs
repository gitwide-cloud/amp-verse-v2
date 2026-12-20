//! Background bootstrap planning. Reports progress and supports explicit cancellation;
//! no registry, audio, preparation or playlist is written by this stage.
use super::{Observation, Projection, Registry, Snapshot, load, project};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Directory ownership cached only for one verification pass. Each transaction
/// checkpoint creates a fresh pass so newly identified nested roots are visible.
#[derive(Default)]
pub(super) struct Ownership(std::collections::BTreeMap<PathBuf, PathBuf>);
impl Ownership {
    pub(super) fn root_for(&mut self, audio: &Path) -> &Path {
        self.0
            .entry(audio.parent().unwrap_or(audio).to_path_buf())
            .or_insert_with(|| crate::storage::root_for(audio))
            .as_path()
    }
    pub(super) fn require(&mut self, root: &Path, audio: &Path) -> Result<(), String> {
        if self.root_for(audio) != root {
            return Err(
                "Nested or foreign preparation ownership requires explicit migration".into(),
            );
        }
        Ok(())
    }
}
pub struct ScanProgress {
    pub completed: usize,
    pub total: usize,
    pub path: Option<PathBuf>,
    /// Byte progress within the current source, allowing cancellation during a
    /// long audiobook rather than only after the whole file has been hashed.
    pub file_bytes_completed: u64,
    pub file_bytes_total: u64,
}

fn fingerprint(
    audio: &Path,
    length: u64,
    mut advanced: impl FnMut(u64) -> Result<(), String>,
) -> Result<String, String> {
    let mut file = std::fs::File::open(audio).map_err(|e| e.to_string())?;
    let mut buffer = vec![0; 1024 * 1024];
    let mut hash = Sha256::new();
    let mut completed = 0;
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        completed += count as u64;
        if completed > length {
            return Err("Song grew while identity was measured".into());
        }
        hash.update(&buffer[..count]);
        if completed < length {
            advanced(completed)?;
        }
    }
    if completed != length {
        return Err("Song shrank while identity was measured".into());
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub struct ScanPlan {
    pub(super) root: PathBuf,
    pub(super) base: Snapshot,
    pub(super) registry: Registry,
    pub(super) projection: Projection,
    sources: Vec<SourceEvidence>,
}
struct SourceEvidence {
    relative: PathBuf,
    absolute: PathBuf,
    owner_root: PathBuf,
    length: u64,
    modified: std::time::SystemTime,
}
impl ScanPlan {
    pub(super) fn validate_single_owner(&self) -> Result<(), String> {
        let mut ownership = Ownership::default();
        for source in &self.sources {
            if source.owner_root != self.root {
                return Err("Nested or foreign preparation ownership requires explicit migration before activation".into());
            }
            if ownership.root_for(&source.absolute) != source.owner_root {
                return Err(
                    "Song ownership changed after identity planning; review the library again"
                        .into(),
                );
            }
        }
        Ok(())
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn registry(&self) -> &Registry {
        &self.registry
    }
    pub fn projection(&self) -> &Projection {
        &self.projection
    }
    /// Recheck the audio evidence and every preparation revision before eventual
    /// adoption. A cue edit made after planning must never be replaced by the
    /// projected snapshot. This remains read-only and does not publish the plan.
    /// The eventual publisher must hold the shared metadata publication lock
    /// from this final check through adoption; checking now is not a lock.
    pub fn verify_for_adoption(&self) -> Result<(), String> {
        if load(&self.root)?.revision != self.base.revision {
            return Err(
                "Song registry changed after identity planning; rescan before adoption".into(),
            );
        }
        self.verify_sources()?;
        let links: std::collections::BTreeMap<_, _> = self
            .projection
            .preparation_links
            .iter()
            .map(|link| (link.current_path.as_path(), link))
            .collect();
        for track in &self.projection.library.tracks {
            let current = crate::music_sources::audio_path(&self.root, &track.path);
            let (_, revision) = crate::preparation::load_with_revision(&current)?;
            match links.get(track.path.as_path()) {
                Some(link) if link.current_path == link.previous_path => {
                    if revision.as_deref() != Some(link.revision.as_slice()) {
                        return Err(format!(
                            "Song preparation changed after identity planning: {}",
                            track.path.display()
                        ));
                    }
                }
                Some(link) => {
                    let previous =
                        crate::music_sources::audio_path(&self.root, &link.previous_path);
                    let (_, original) = crate::preparation::load_with_revision(&previous)?;
                    if revision.is_some() || original.as_deref() != Some(link.revision.as_slice()) {
                        return Err(format!(
                            "Moved song preparation changed after identity planning: {}",
                            track.path.display()
                        ));
                    }
                }
                None if revision.is_some() => {
                    return Err(format!(
                        "New preparation appeared after identity planning: {}",
                        track.path.display()
                    ));
                }
                None => (),
            }
        }
        Ok(())
    }
    /// Worker-only preflight, also required immediately before eventual adoption.
    /// Reject a changed/replaced source; never silently rehash or substitute it.
    /// Worker-only content verification; cancellation is checked within 1 MiB
    /// reads, not just between songs. Stat equality alone is not content proof.
    pub(super) fn verify_content(
        &self,
        mut advanced: impl FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.verify_sources()?;
        let index = self.registry.index()?;
        for source in &self.sources {
            advanced()?;
            let relative = source
                .relative
                .to_str()
                .ok_or("Non-UTF8 source needs review")?
                .replace('\\', "/");
            let id = self
                .registry
                .id_at(&relative)
                .ok_or("Unregistered migration source")?;
            let expected = &index.song(id).ok_or("Unknown migration source")?.sha256;
            if fingerprint(&source.absolute, source.length, |_| advanced())? != *expected {
                return Err("Audio content changed after identity planning".into());
            }
        }
        self.verify_sources()
    }

    pub fn verify_sources(&self) -> Result<(), String> {
        let mut ownership = Ownership::default();
        for source in &self.sources {
            let current =
                crate::resolve(&self.root, &source.relative).map_err(|e| e.to_string())?;
            if ownership.root_for(&current) != source.owner_root {
                return Err(
                    "Song ownership changed after identity planning; review the library again"
                        .into(),
                );
            }
            let stat = std::fs::symlink_metadata(&current).map_err(|e| e.to_string())?;
            if current != source.absolute
                || !stat.is_file()
                || stat.file_type().is_symlink()
                || stat.len() != source.length
                || stat.modified().map_err(|e| e.to_string())? != source.modified
            {
                return Err(format!(
                    "Song changed after identity planning: {}",
                    source.relative.display()
                ));
            }
        }
        Ok(())
    }
}

/// Worker-thread entry point. The callback may return an error to cancel. Initial
/// enrollment reads every audio file; no hashing or callbacks belong in UI paint.
/// This is a plan, not atomic adoption: consumers must still qualify publication,
/// preparation-location lookup and all reference readers before enabling it.
pub fn prepare_scan(
    root: &Path,
    mut progress: impl FnMut(ScanProgress) -> Result<(), String>,
) -> Result<ScanPlan, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let base = load(&root)?;
    let library = crate::scan(&root).map_err(|e| e.to_string())?;
    // Core enumeration may omit an offline additional source. Do not mistake that
    // partial result for a complete identity snapshot.
    let sources = crate::music_sources::list(&root)?;
    let group = library
        .tree
        .folders
        .iter()
        .find(|folder| folder.name == crate::music_sources::PREFIX);
    for source in sources {
        if !group.is_some_and(|group| group.folders.iter().any(|folder| folder.name == source.id)) {
            return Err(format!(
                "Cannot plan identities while source is offline: {}",
                source.root.display()
            ));
        }
    }
    let total = library.tracks.len();
    progress(ScanProgress {
        completed: 0,
        total,
        path: None,
        file_bytes_completed: 0,
        file_bytes_total: 0,
    })?;
    let mut observed = Vec::with_capacity(total);
    let mut sources = Vec::with_capacity(total);
    let mut ownership = Ownership::default();
    for (i, track) in library.tracks.iter().enumerate() {
        let audio = crate::resolve(&root, &track.path).map_err(|e| e.to_string())?;
        let before = std::fs::metadata(&audio).map_err(|e| e.to_string())?;
        let modified = before.modified().map_err(|e| e.to_string())?;
        let sha256 = fingerprint(&audio, before.len(), |bytes| {
            progress(ScanProgress {
                completed: i,
                total,
                path: Some(track.path.clone()),
                file_bytes_completed: bytes,
                file_bytes_total: before.len(),
            })
        })?;
        let after = std::fs::metadata(&audio).map_err(|e| e.to_string())?;
        if before.len() != after.len() || modified != after.modified().map_err(|e| e.to_string())? {
            return Err(format!(
                "Song changed while identity was measured: {}",
                track.path.display()
            ));
        }
        observed.push(Observation {
            path: track
                .path
                .to_str()
                .ok_or("Non-UTF8 song path needs review")?
                .replace('\\', "/"),
            sha256,
        });
        sources.push(SourceEvidence {
            relative: track.path.clone(),
            owner_root: ownership.root_for(&audio).to_path_buf(),
            absolute: audio,
            length: before.len(),
            modified,
        });
        progress(ScanProgress {
            completed: i + 1,
            total,
            path: Some(track.path.clone()),
            file_bytes_completed: before.len(),
            file_bytes_total: before.len(),
        })?;
    }
    let registry = base.registry().reconcile(&observed)?;
    let projection = project(&root, &registry, &library)?;
    let plan = ScanPlan {
        root,
        base,
        registry,
        projection,
        sources,
    };
    plan.verify_for_adoption()?;
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_file_hashing_is_cancellable_before_the_file_finishes() {
        let temp = tempfile::tempdir().unwrap();
        let bytes = vec![42; 3 * 1024 * 1024];
        std::fs::write(temp.path().join("long.wav"), &bytes).unwrap();
        let mut partial = None;
        let result = prepare_scan(temp.path(), |event| {
            if event.completed == 0 && event.file_bytes_completed > 0 {
                partial = Some((event.file_bytes_completed, event.file_bytes_total));
                return Err("Cancelled during source read".into());
            }
            Ok(())
        });
        assert_eq!(result.err().unwrap(), "Cancelled during source read");
        let (read, total) = partial.unwrap();
        assert!(read > 0 && read < total);
        assert_eq!(total, bytes.len() as u64);
        assert!(!temp.path().join("ampdj/song-registry.json").exists());
        assert_eq!(std::fs::read(temp.path().join("long.wav")).unwrap(), bytes);
        let plan = prepare_scan(temp.path(), |_| Ok(())).unwrap();
        assert_eq!(
            plan.registry.songs.values().next().unwrap().sha256,
            crate::preparation::fingerprint(&temp.path().join("long.wav")).unwrap()
        );
    }

    fn write_preparation(root: &Path, path: &str, cue: f64) -> Vec<u8> {
        let target = crate::preparation::portable(&root.join(path));
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let bytes = serde_json::to_vec(&crate::Preparation {
            cue_in: cue,
            manual_override: true,
            ..Default::default()
        })
        .unwrap();
        std::fs::write(target, &bytes).unwrap();
        bytes
    }

    #[test]
    fn cue_edits_after_planning_invalidate_adoption_without_writes() {
        for had_preparation in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            crate::storage::register(&root);
            std::fs::write(root.join("a.wav"), b"audio").unwrap();
            if had_preparation {
                write_preparation(&root, "a.wav", 1.);
            }
            let plan = prepare_scan(&root, |_| Ok(())).unwrap();
            plan.verify_for_adoption().unwrap();
            let changed = write_preparation(&root, "a.wav", 7.);
            assert!(
                plan.verify_for_adoption()
                    .unwrap_err()
                    .contains("preparation")
            );
            assert_eq!(
                std::fs::read(crate::preparation::portable(&root.join("a.wav"))).unwrap(),
                changed
            );
            assert!(!root.join("ampdj/song-registry.json").exists());
            assert_eq!(std::fs::read(root.join("a.wav")).unwrap(), b"audio");
        }
    }

    #[test]
    fn moved_cue_sources_and_new_destination_preparation_are_rechecked() {
        for edit_previous in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            crate::storage::register(&root);
            std::fs::write(root.join("old.wav"), b"audio").unwrap();
            let registry = Registry::default()
                .reconcile(&[Observation {
                    path: "old.wav".into(),
                    sha256: crate::preparation::fingerprint(&root.join("old.wav")).unwrap(),
                }])
                .unwrap();
            super::super::publish(&root, &load(&root).unwrap(), &registry).unwrap();
            write_preparation(&root, "old.wav", 1.);
            std::fs::rename(root.join("old.wav"), root.join("new.wav")).unwrap();
            let plan = prepare_scan(&root, |_| Ok(())).unwrap();
            assert_eq!(plan.projection.library.tracks[0].preparation.cue_in, 1.);
            let ledger = std::fs::read(root.join("ampdj/song-registry.json")).unwrap();
            let changed_path = if edit_previous { "old.wav" } else { "new.wav" };
            let changed = write_preparation(&root, changed_path, 9.);
            assert!(
                plan.verify_for_adoption()
                    .unwrap_err()
                    .contains("Moved song preparation changed")
            );
            assert_eq!(
                std::fs::read(crate::preparation::portable(&root.join(changed_path))).unwrap(),
                changed
            );
            assert_eq!(
                std::fs::read(root.join("ampdj/song-registry.json")).unwrap(),
                ledger
            );
        }
    }

    #[test]
    fn real_scan_plans_hashes_and_ids_without_publishing_or_changing_audio() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("a.wav"), b"fixture audio").unwrap();
        let mut progress = Vec::new();
        let planned = prepare_scan(temp.path(), |event| {
            progress.push((event.completed, event.total));
            Ok(())
        })
        .unwrap();
        assert_eq!(progress, vec![(0, 1), (1, 1)]);
        assert_eq!(planned.registry.songs.len(), 1);
        assert_eq!(
            crate::show::song_id(&planned.projection.library.tracks[0]),
            super::super::legacy_id("a.wav")
        );
        assert!(planned.base.registry().songs.is_empty());
        assert!(!temp.path().join("ampdj/song-registry.json").exists());
        assert_eq!(
            std::fs::read(temp.path().join("a.wav")).unwrap(),
            b"fixture audio"
        );
    }

    #[test]
    fn cancellation_never_publishes_a_partial_ledger() {
        let temp = tempfile::tempdir().unwrap();
        for path in ["a.wav", "b.wav"] {
            std::fs::write(temp.path().join(path), path.as_bytes()).unwrap();
        }
        let result = prepare_scan(temp.path(), |event| {
            if event.completed == 1 {
                Err("Cancelled by owner".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(result.err().unwrap(), "Cancelled by owner");
        assert!(!temp.path().join("ampdj").exists());
        for path in ["a.wav", "b.wav"] {
            assert_eq!(
                std::fs::read(temp.path().join(path)).unwrap(),
                path.as_bytes()
            );
        }
    }

    #[test]
    fn changed_sources_are_rejected_instead_of_using_stale_identity_evidence() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("a.wav");
        std::fs::write(&file, b"original").unwrap();
        let planned = prepare_scan(temp.path(), |_| Ok(())).unwrap();
        std::fs::write(&file, b"replacement with a different length").unwrap();
        assert!(planned.verify_sources().is_err());
        assert!(!temp.path().join("ampdj").exists());
        let result = prepare_scan(temp.path(), |event| {
            if event.completed == 1 {
                std::fs::write(&file, b"changed during progress callback").unwrap();
            }
            Ok(())
        });
        assert!(
            result
                .err()
                .unwrap()
                .contains("changed after identity planning")
        );
        assert!(!temp.path().join("ampdj").exists());
    }
}
