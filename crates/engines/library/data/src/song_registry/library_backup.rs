//! Complete metadata snapshots for the permanent-ID beta. Audio is never copied
//! into the snapshot or changed by restore. Restore archives current metadata first.
use crate::coordination;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
const MANIFEST: &str = "complete.json";
const PENDING: &str = ".amp-identity-rollback.json";
const LIMIT: u64 = 64 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct File {
    bytes: u64,
    sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    library_id: String,
    root: PathBuf,
    files: BTreeMap<PathBuf, File>,
}
#[derive(Serialize, Deserialize)]
struct Restore {
    version: u32,
    root: PathBuf,
    backup: PathBuf,
    safety: PathBuf,
}
#[derive(Clone, Debug)]
pub struct LibraryBackup {
    pub path: PathBuf,
    pub files: usize,
    pub bytes: u64,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn valid(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !crate::supported(path)
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && (path
            .components()
            .any(|c| c.as_os_str() == "ampdj" || c.as_os_str() == ".ampverse")
            || path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".amp.json")))
}
fn file_digest(path: &Path) -> Result<File, String> {
    let stat = fs::symlink_metadata(path).map_err(err)?;
    if !stat.is_file() || stat.file_type().is_symlink() {
        return Err("Metadata must be a regular file".into());
    }
    let mut file = fs::File::open(path).map_err(err)?;
    let mut hash = Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        bytes += n as u64;
    }
    Ok(File {
        bytes,
        sha256: format!("{:x}", hash.finalize()),
    })
}
fn inventory(root: &Path) -> Result<BTreeMap<PathBuf, File>, String> {
    fn visit(
        root: &Path,
        dir: &Path,
        metadata: bool,
        out: &mut BTreeMap<PathBuf, File>,
    ) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let path = entry.path();
            let ty = entry.file_type().map_err(err)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if ty.is_symlink() {
                if metadata {
                    return Err("Metadata directory contains a symbolic link".into());
                }
                continue;
            }
            if ty.is_dir() {
                if name.starts_with(".amp-work-") {
                    continue;
                }
                visit(
                    root,
                    &path,
                    metadata || name == "ampdj" || name == ".ampverse",
                    out,
                )?;
            } else if ty.is_file()
                && !crate::supported(&path)
                && (metadata || name.ends_with(".amp.json"))
                && !name.ends_with(".lock")
                && !name.ends_with(".tmp")
            {
                if out.len() >= 200_000 {
                    return Err("Library metadata snapshot exceeds its file budget".into());
                }
                out.insert(
                    path.strip_prefix(root).map_err(err)?.into(),
                    file_digest(&path)?,
                );
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    visit(root, root, false, &mut out)?;
    Ok(out)
}
fn copy_file(src: &Path, dst: &Path, expected: &File) -> Result<(), String> {
    fs::create_dir_all(dst.parent().ok_or("Missing metadata parent")?).map_err(err)?;
    // Both source and destination were inventoried/validated by the owner.
    let temp = dst.with_file_name(format!(".amp-backup-{}.tmp", coordination::token()));
    let result = (|| {
        let mut input = fs::File::open(src).map_err(err)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(err)?;
        let mut buffer = vec![0; 1024 * 1024];
        loop {
            let n = input.read(&mut buffer).map_err(err)?;
            if n == 0 {
                break;
            }
            output.write_all(&buffer[..n]).map_err(err)?;
        }
        output.sync_all().map_err(err)?;
        drop(output);
        if file_digest(&temp)? != *expected {
            return Err("Metadata changed while copied; snapshot not complete".into());
        }
        fs::rename(&temp, dst).map_err(err)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
fn read_manifest(backup: &Path, root: &Path) -> Result<Manifest, String> {
    let file = backup.join(MANIFEST);
    let stat = fs::symlink_metadata(&file).map_err(err)?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > LIMIT {
        return Err("Invalid library backup manifest".into());
    }
    let manifest: Manifest = serde_json::from_slice(&fs::read(file).map_err(err)?).map_err(err)?;
    if manifest.version != 1
        || manifest.root != root
        || manifest.files.len() > 200_000
        || !manifest.files.contains_key(Path::new("ampdj/library.json"))
        || manifest.files.keys().any(|p| !valid(p))
    {
        return Err("Backup does not belong to this library".into());
    }
    for (path, digest) in &manifest.files {
        if file_digest(&backup.join("data").join(path))? != *digest {
            return Err(format!(
                "Library backup verification failed: {}",
                path.display()
            ));
        }
    }
    Ok(manifest)
}
pub(super) fn create_locked(
    root: &Path,
    parent: &Path,
    mut progress: impl FnMut(usize, usize) -> Result<(), String>,
) -> Result<LibraryBackup, String> {
    fs::create_dir_all(parent).map_err(err)?;
    let parent = parent.canonicalize().map_err(err)?;
    if parent.starts_with(root) {
        return Err("Library backups must be outside the music folder".into());
    }
    let path = parent.join(format!("library-{}", coordination::token()));
    fs::create_dir(&path).map_err(err)?;
    let files = inventory(root)?;
    let library_id = coordination::library_id(root)?;
    let mut bytes = 0;
    for (i, (relative, digest)) in files.iter().enumerate() {
        progress(i, files.len())?;
        copy_file(
            &root.join(relative),
            &path.join("data").join(relative),
            digest,
        )?;
        bytes += digest.bytes;
    }
    if inventory(root)? != files {
        return Err("Library metadata changed during backup; retry when idle".into());
    }
    progress(files.len(), files.len())?;
    let manifest = Manifest {
        version: 1,
        library_id,
        root: root.into(),
        files,
    };
    let encoded = serde_json::to_vec_pretty(&manifest).map_err(err)?;
    if encoded.len() as u64 > LIMIT {
        return Err("Library backup manifest exceeds its byte budget".into());
    }
    coordination::atomic_identity_bytes(&path.join(MANIFEST), &encoded)?;
    read_manifest(&path, root)?;
    Ok(LibraryBackup {
        path,
        files: manifest.files.len(),
        bytes,
    })
}
/// Worker-only, cancellable full AMP metadata backup; no audio writes.
pub fn backup_library(
    root: &Path,
    parent: &Path,
    progress: impl FnMut(usize, usize) -> Result<(), String>,
) -> Result<LibraryBackup, String> {
    let root = root.canonicalize().map_err(err)?;
    recover_rollback(&root)?;
    super::recover_activation(&root)?;
    coordination::library_id(&root)?;
    let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    let _catalog = coordination::Lock::acquire(&root.join("ampdj/catalog-publication"))?;
    create_locked(&root, parent, progress)
}
fn safe_target(root: &Path, relative: &Path) -> Result<(), String> {
    if !valid(relative) {
        return Err("Backup target is not library metadata".into());
    }
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(stat) => {
                #[cfg(windows)]
                let link = {
                    use std::os::windows::fs::MetadataExt;
                    stat.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let link = stat.file_type().is_symlink();
                if link || !current.canonicalize().map_err(err)?.starts_with(root) {
                    return Err("Rollback target leaves the library through a link".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(err(e)),
        }
    }
    Ok(())
}
fn apply_restore(root: &Path, backup: &Path) -> Result<(), String> {
    let manifest = read_manifest(backup, root)?;
    // Verify the complete backup before fencing or replacing any current document.
    for path in manifest.files.keys() {
        safe_target(root, path)?;
    }
    let current = inventory(root)?;
    for path in current.keys() {
        safe_target(root, path)?;
    }
    let marker = root.join("ampdj/library.json");
    let fence =
        serde_json::json!({"version":4,"id":manifest.library_id,"preparation":"identity-rollback"});
    coordination::atomic_identity_bytes(&marker, &serde_json::to_vec(&fence).map_err(err)?)?;
    for (path, digest) in &manifest.files {
        if path == Path::new("ampdj/library.json") {
            continue;
        }
        copy_file(&backup.join("data").join(path), &root.join(path), digest)?;
    }
    for path in current.keys().filter(|p| !manifest.files.contains_key(*p)) {
        fs::remove_file(root.join(path)).map_err(err)?;
    }
    // Permanent lock files and their directories stay in place across rollback.
    // The restored format marker selects path authority; inactive ID locks do
    // not grant permission to read/write ID preparation.
    let digest = manifest
        .files
        .get(Path::new("ampdj/library.json"))
        .ok_or("Backup identity missing")?;
    copy_file(&backup.join("data/ampdj/library.json"), &marker, digest)?;
    fs::remove_file(root.join(PENDING)).map_err(err)?;
    crate::library_commits::committed(&marker);
    Ok(())
}
/// Restore the pre-ID snapshot. A verified snapshot of all current metadata is
/// retained first, so changes made during the beta remain recoverable.
pub fn rollback_library(root: &Path, backup: &Path) -> Result<LibraryBackup, String> {
    let root = root.canonicalize().map_err(err)?;
    let backup = backup.canonicalize().map_err(err)?;
    let saved = read_manifest(&backup, &root)?;
    super::recover_activation(&root)?;
    if coordination::library_id(&root)? != saved.library_id {
        return Err("Rollback backup belongs to a different library identity".into());
    }
    let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    let _catalog = coordination::Lock::acquire(&root.join("ampdj/catalog-publication"))?;
    let safety = create_locked(
        &root,
        backup.parent().ok_or("Backup parent missing")?,
        |_, _| Ok(()),
    )?;
    let pending = Restore {
        version: 1,
        root: root.clone(),
        backup: backup.clone(),
        safety: safety.path.clone(),
    };
    coordination::atomic_identity_bytes(
        &root.join(PENDING),
        &serde_json::to_vec(&pending).map_err(err)?,
    )?;
    apply_restore(&root, &backup)?;
    Ok(safety)
}
/// Reopen completes an interrupted rollback before normal identity recovery.
pub(crate) fn recover_rollback(root: &Path) -> Result<(), String> {
    let path = root.join(PENDING);
    if !path.exists() {
        return Ok(());
    }
    let stat = fs::symlink_metadata(&path).map_err(err)?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > LIMIT {
        return Err("Invalid pending library rollback".into());
    }
    let pending: Restore = serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)?;
    let root = root.canonicalize().map_err(err)?;
    if pending.version != 1 || pending.root != root {
        return Err("Pending rollback belongs to another library".into());
    }
    read_manifest(&pending.safety, &root)?;
    let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    let _catalog = coordination::Lock::acquire(&root.join("ampdj/catalog-publication"))?;
    apply_restore(&root, &pending.backup)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("music");
        let backups = temp.path().join("backups");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("song.wav"), b"original audio").unwrap();
        crate::preparation::save(
            &root,
            Path::new("song.wav"),
            &crate::Preparation {
                cue_in: 1.,
                manual_override: true,
                ..Default::default()
            },
        )
        .unwrap();
        fs::create_dir(root.join("ampdj/playlists")).unwrap();
        fs::write(
            root.join("ampdj/playlists/test.json"),
            br#"{"version":1,"name":"Test","tracks":["song.wav"]}"#,
        )
        .unwrap();
        (temp, root, backups)
    }
    fn activate(root: &Path) {
        let plan = super::super::prepare_scan(root, |_| Ok(()))
            .unwrap()
            .into_preparation_migration("test-device")
            .unwrap();
        let stage = plan.stage(|_| Ok(())).unwrap();
        stage.activate(&plan, |_| Ok(())).unwrap();
    }
    #[test]
    fn rollback_restores_full_metadata_and_archives_later_cues_without_audio_writes() {
        let (_temp, root, parent) = fixture();
        let original = inventory(&root).unwrap();
        let backup = backup_library(&root, &parent, |_, _| Ok(())).unwrap();
        activate(&root);
        let (mut prep, revision) =
            crate::preparation::load_with_revision(&root.join("song.wav")).unwrap();
        prep.cue_in = 9.;
        crate::preparation::save_if_unchanged(
            &root,
            Path::new("song.wav"),
            &prep,
            revision.as_deref(),
        )
        .unwrap();
        fs::write(root.join("new.mp3"), b"new audio stays").unwrap();
        let safety = rollback_library(&root, &backup.path).unwrap();
        assert!(safety.path.join(MANIFEST).exists());
        assert_eq!(inventory(&root).unwrap(), original);
        assert_eq!(
            crate::preparation::load(&root.join("song.wav"))
                .unwrap()
                .cue_in,
            1.
        );
        assert_eq!(fs::read(root.join("song.wav")).unwrap(), b"original audio");
        assert_eq!(fs::read(root.join("new.mp3")).unwrap(), b"new audio stays");
        let saved = read_manifest(&safety.path, &root.canonicalize().unwrap()).unwrap();
        assert!(
            saved
                .files
                .keys()
                .any(|p| p.starts_with("ampdj/tracks/song-id"))
        );
        assert!(root.join("ampdj/tracks/song-id").exists());
    }
    #[test]
    fn corrupt_backup_cannot_replace_current_metadata() {
        let (_temp, root, parent) = fixture();
        let backup = backup_library(&root, &parent, |_, _| Ok(())).unwrap();
        let before = inventory(&root).unwrap();
        fs::write(backup.path.join("data/ampdj/library.json"), b"bad").unwrap();
        assert!(rollback_library(&root, &backup.path).is_err());
        assert_eq!(inventory(&root).unwrap(), before);
        assert!(!root.join(PENDING).exists());
    }
    #[test]
    fn canceled_backup_is_not_marked_complete() {
        let (_temp, root, parent) = fixture();
        let before = inventory(&root).unwrap();
        assert!(backup_library(&root, &parent, |_, _| Err("cancel".into())).is_err());
        assert_eq!(inventory(&root).unwrap(), before);
        for entry in fs::read_dir(parent).unwrap() {
            assert!(!entry.unwrap().path().join(MANIFEST).exists());
        }
    }
    #[test]
    fn reopen_completes_interrupted_rollback_before_preparation_read() {
        let (_temp, root, parent) = fixture();
        let backup = backup_library(&root, &parent, |_, _| Ok(())).unwrap();
        activate(&root);
        let safety = backup_library(&root, &parent, |_, _| Ok(())).unwrap();
        let root = root.canonicalize().unwrap();
        let pending = Restore {
            version: 1,
            root: root.clone(),
            backup: backup.path,
            safety: safety.path,
        };
        fs::write(root.join(PENDING), serde_json::to_vec(&pending).unwrap()).unwrap();
        fs::write(
            root.join("ampdj/library.json"),
            br#"{"version":4,"preparation":"identity-rollback"}"#,
        )
        .unwrap();
        assert_eq!(crate::scan(&root).unwrap().tracks[0].preparation.cue_in, 1.);
        assert!(!root.join(PENDING).exists());
    }
    #[test]
    fn manifest_cannot_target_music_files() {
        assert!(!valid(Path::new("song.mp3")));
        assert!(!valid(Path::new("../ampdj/library.json")));
        assert!(valid(Path::new("ampdj/tracks/song.wav.json")));
    }
    #[test]
    fn trial_backup_precedes_initialization_and_reenable_preserves_edited_path_cues() {
        for catalog in [false, true] {
            let (_temp, root, parent) = fixture();
            if catalog {
                crate::catalog_db::compact(&root).unwrap();
            }
            let plan = super::super::prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("test-device")
                .unwrap();
            let stage = plan.stage(|_| Ok(())).unwrap();
            let saved = stage
                .activate_with_backup(&plan, &parent, |_| Ok(()), |_, _| Ok(()))
                .unwrap();
            let manifest = read_manifest(&saved.path, &root.canonicalize().unwrap()).unwrap();
            assert!(
                !manifest
                    .files
                    .keys()
                    .any(|p| p.starts_with("ampdj/tracks/song-id"))
            );
            rollback_library(&root, &saved.path).unwrap();
            let (mut prep, revision) =
                crate::preparation::load_with_revision(&root.join("song.wav")).unwrap();
            prep.cue_in = 4.;
            crate::preparation::save_if_unchanged(
                &root,
                Path::new("song.wav"),
                &prep,
                revision.as_deref(),
            )
            .unwrap();
            let plan = super::super::prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("test-device")
                .unwrap();
            let stage = plan.stage(|_| Ok(())).unwrap();
            stage
                .activate_with_backup(&plan, &parent, |_| Ok(()), |_, _| Ok(()))
                .unwrap();
            assert_eq!(crate::scan(&root).unwrap().tracks[0].preparation.cue_in, 4.);
        }
    }
    #[cfg(unix)]
    #[test]
    fn linked_sidecar_parent_is_rejected_before_restore() {
        let (temp, root, parent) = fixture();
        fs::create_dir(root.join("artist")).unwrap();
        fs::write(root.join("artist/song.wav.amp.json"), b"cue metadata").unwrap();
        let saved = backup_library(&root, &parent, |_, _| Ok(())).unwrap();
        fs::remove_file(root.join("artist/song.wav.amp.json")).unwrap();
        fs::remove_dir(root.join("artist")).unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("artist")).unwrap();
        let before = fs::read(root.join("ampdj/library.json")).unwrap();
        assert!(rollback_library(&root, &saved.path).is_err());
        assert!(!outside.join("song.wav.amp.json").exists());
        assert_eq!(fs::read(root.join("ampdj/library.json")).unwrap(), before);
    }
    #[test]
    fn audio_inside_a_metadata_folder_is_never_backed_up_or_replaced() {
        let (_temp, root, parent) = fixture();
        let audio = root.join("ampdj/misplaced.mp3");
        fs::write(&audio, b"original audio").unwrap();
        let saved = backup_library(&root, &parent, |_, _| Ok(())).unwrap();
        let manifest = read_manifest(&saved.path, &root.canonicalize().unwrap()).unwrap();
        assert!(
            !manifest
                .files
                .contains_key(Path::new("ampdj/misplaced.mp3"))
        );
        fs::write(&audio, b"new audio stays").unwrap();
        rollback_library(&root, &saved.path).unwrap();
        assert_eq!(fs::read(audio).unwrap(), b"new audio stays");
        assert!(!valid(Path::new("ampdj/misplaced.mp3")));
    }
}
