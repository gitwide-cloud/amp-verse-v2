//! ID-addressed preparation and gated format-3 routing. Production adoption
//! must seed records and fence old clients before selecting this route.
use super::{Reference, load, registered_id};
use crate::{Preparation, coordination, preparation};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Read/edit snapshot tied to one library, registered identity and exact record
/// revision. Call on a worker: source-content verification reads the audio file.
pub struct PreparedSong {
    root: PathBuf,
    binding: Binding,
    reference: Reference,
    preparation: Preparation,
    revision: Vec<u8>,
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub(super) library_id: String,
    pub(super) catalog: bool,
    pub(super) by_id: bool,
}
impl PreparedSong {
    pub fn preparation(&self) -> &Preparation {
        &self.preparation
    }
    pub fn reference(&self) -> &Reference {
        &self.reference
    }

    /// Explicit guarded edit. A moved file follows its ID; a replacement or
    /// stale preparation revision fails without changing either audio or cues.
    pub fn save(&self, proposed: &Preparation) -> Result<Self, String> {
        proposed.validate()?;
        if registered_id(proposed) != Some(self.reference.song_id.as_str()) {
            return Err("A preparation edit cannot change its song identity".into());
        }
        let source = verified_source(&self.root, &self.reference)?;
        if proposed.source_sha256.as_deref() != Some(source.sha256.as_str()) {
            return Err("Preparation source differs from the registered song".into());
        }
        let _migration = coordination::Lock::acquire(&self.root.join("ampdj/catalog-migration"))?;
        let binding = library_binding(&self.root)?;
        if binding.library_id != self.binding.library_id {
            return Err("Library identity changed; reload the song before saving".into());
        }
        if binding.catalog != self.binding.catalog || binding.by_id != self.binding.by_id {
            return Err("Preparation storage changed; reload before saving".into());
        }
        source.verify_stat()?;
        let target = document(&self.root, &source.reference.song_id)?;
        validate_directories(&self.root)?;
        coordination::directory(&self.root.join("ampdj/tracks"))?;
        coordination::directory(&self.root.join("ampdj/tracks/song-id"))?;
        let _document = coordination::Lock::acquire(&target)?;
        let current = read_record(&self.root, &target, self.binding.catalog)?;
        if current != self.revision {
            return Err("Song preparation changed; reload before saving your edit".into());
        }
        let before = decode(
            &current,
            &source.reference.song_id,
            &self.binding.library_id,
            &source.sha256,
        )?;
        let base = serde_json::to_value(before).map_err(|e| e.to_string())?;
        let proposal = serde_json::to_value(proposed).map_err(|e| e.to_string())?;
        let merged = coordination::merge(
            &base,
            &base,
            &proposal,
            &coordination::device_id()?,
            &self.binding.library_id,
        )?;
        let checked: Preparation =
            serde_json::from_value(merged.clone()).map_err(|e| e.to_string())?;
        checked.validate()?;
        coordination::atomic_write_under_migration_lock(&target, &merged)?;
        // Read the authority's actual representation: the catalog may normalize JSON.
        let revision = read_record(&self.root, &target, self.binding.catalog)?;
        Ok(Self {
            root: self.root.clone(),
            binding: self.binding.clone(),
            reference: source.reference,
            preparation: checked,
            revision,
        })
    }
}

/// The ID record is the sole authority. Missing or corrupt records are errors;
/// no filename-derived cue record or empty preparation is substituted.
pub fn load_preparation(root: &Path, reference: &Reference) -> Result<PreparedSong, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    crate::storage::register(&root);
    let source = verified_source(&root, reference)?;
    let _migration = coordination::Lock::acquire(&root.join("ampdj/catalog-migration"))?;
    source.verify_stat()?;
    let binding = library_binding(&root)?;
    let target = document(&root, &source.reference.song_id)?;
    validate_directories(&root)?;
    let revision = read_record(&root, &target, binding.catalog)?;
    let preparation = decode(
        &revision,
        &source.reference.song_id,
        &binding.library_id,
        &source.sha256,
    )?;
    Ok(PreparedSong {
        root,
        binding,
        reference: source.reference,
        preparation,
        revision,
    })
}

/// Surviving permanent-identity metadata must never be silently enrolled as a
/// fresh filename-based library if its identity marker is missing.
pub(crate) fn has_registered_data(root: &Path) -> Result<bool, String> {
    for relative in ["ampdj/song-registry.json", "ampdj/tracks/song-id"] {
        match std::fs::symlink_metadata(root.join(relative)) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(false)
}
/// Only the future format-3 activation can select this route. No fallback to
/// filename records is allowed once the shared identity marker declares it.
pub(crate) fn uses_registered_preparation(root: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(root.join("ampdj/library.json")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if has_registered_data(root)? {
                Err("Registered library identity is missing; restore its marker before use".into())
            } else {
                Ok(false)
            }
        }
        Err(error) => Err(error.to_string()),
        Ok(_) => {
            let bytes =
                std::fs::read(root.join("ampdj/library.json")).map_err(|e| e.to_string())?;
            let declares_id = serde_json::from_slice::<Value>(&bytes).is_ok_and(|value| {
                value["version"]
                    .as_u64()
                    .is_some_and(|version| version >= 3)
            });
            if !declares_id && !has_registered_data(root)? {
                // Unadopted audio exports keep their existing read-only behavior
                // even when a metadata write failed. Saves still validate the
                // library marker. An ID declaration/evidence always fails closed.
                return Ok(false);
            }
            library_binding(root).map(|binding| binding.by_id)
        }
    }
}
pub(crate) struct ActiveTarget {
    audio: PathBuf,
    pub(crate) document: PathBuf,
    root: PathBuf,
    binding: Binding,
    id: String,
    sha256: String,
}
impl ActiveTarget {
    pub(crate) fn read(&self) -> Result<Vec<u8>, String> {
        if preparation::fingerprint(&self.audio)? != self.sha256 {
            return Err("Audio no longer matches registered preparation; rescan before use".into());
        }
        validate_directories(&self.root)?;
        let bytes = read_record(&self.root, &self.document, self.binding.catalog)?;
        decode(&bytes, &self.id, &self.binding.library_id, &self.sha256)?;
        Ok(bytes)
    }
    pub(crate) fn validate(&self, preparation: &Preparation) -> Result<(), String> {
        decode(
            &serde_json::to_vec(preparation).map_err(|e| e.to_string())?,
            &self.id,
            &self.binding.library_id,
            &self.sha256,
        )
        .map(|_| ())
    }
}
pub(crate) fn active_target(audio: &Path) -> Result<Option<ActiveTarget>, String> {
    let root = crate::storage::root_for(audio);
    if !uses_registered_preparation(&root)? {
        return Ok(None);
    }
    let relative = audio
        .strip_prefix(&root)
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("Non-UTF8 song location needs review")?
        .replace('\\', "/");
    let registry = load(&root)?;
    let id = registry
        .registry()
        .id_at(&relative)
        .ok_or("Song location is not registered; rescan before use")?;
    let index = registry.registry().index()?;
    let song = index.song(id).ok_or("Unknown registered song")?;
    Ok(Some(ActiveTarget {
        audio: audio.to_path_buf(),
        document: document(&root, id)?,
        binding: library_binding(&root)?,
        id: id.into(),
        sha256: song.sha256.clone(),
        root,
    }))
}

struct Source {
    audio: PathBuf,
    length: u64,
    modified: std::time::SystemTime,
    reference: Reference,
    sha256: String,
}
impl Source {
    fn verify_stat(&self) -> Result<(), String> {
        let stat = std::fs::metadata(&self.audio).map_err(|e| e.to_string())?;
        if stat.len() != self.length || stat.modified().map_err(|e| e.to_string())? != self.modified
        {
            return Err("Audio changed during preparation lookup".into());
        }
        Ok(())
    }
}
fn verified_source(root: &Path, reference: &Reference) -> Result<Source, String> {
    let registry = load(root)?;
    let index = registry.registry().index()?;
    let relative = index
        .resolve(reference)?
        .ok_or("Registered song is offline")?;
    let id = index
        .canonical_id(&reference.song_id)
        .ok_or("Unknown registered song")?;
    let song = index.song(id).ok_or("Unknown registered song")?;
    let audio = crate::resolve(root, Path::new(relative)).map_err(|e| e.to_string())?;
    let stat = std::fs::metadata(&audio).map_err(|e| e.to_string())?;
    let source = Source {
        length: stat.len(),
        modified: stat.modified().map_err(|e| e.to_string())?,
        audio,
        reference: Reference {
            owner: None,
            song_id: id.into(),
            relative_path: relative.into(),
        },
        sha256: song.sha256.clone(),
    };
    if preparation::fingerprint(&source.audio)? != source.sha256 {
        return Err(
            "Audio no longer matches its registered identity; rescan before editing".into(),
        );
    }
    source.verify_stat()?;
    Ok(source)
}
pub(super) fn library_binding(root: &Path) -> Result<Binding, String> {
    let marker = root.join("ampdj/library.json");
    let stat = std::fs::symlink_metadata(&marker).map_err(|e| e.to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() {
        return Err("Saved library identity must be a regular record".into());
    }
    let value: Value = serde_json::from_slice(&std::fs::read(marker).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if !matches!(value["version"].as_u64(), Some(1..=3)) {
        return Err("Unsupported library format for ID preparation".into());
    }
    let catalog = match std::fs::symlink_metadata(crate::catalog_db::path(root)) {
        Ok(stat) if stat.file_type().is_symlink() || !stat.is_file() => {
            return Err("Preparation catalog must be a regular file".into());
        }
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.to_string()),
    };
    if value["version"] == 2 && (value["store"] != "catalog.ampdb" || !catalog) {
        return Err("Declared preparation catalog is unavailable".into());
    }
    let by_id = value["version"] == 3;
    if by_id
        && (value["preparation"] != "song-id"
            || match value["store"].as_str() {
                Some("json") => catalog,
                Some("catalog.ampdb") => !catalog,
                _ => true,
            })
    {
        return Err("Declared ID preparation storage is unavailable or incompatible".into());
    }
    let library_id = value["id"]
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .map(str::to_owned)
        .ok_or("Saved library identity is invalid")?;
    Ok(Binding {
        library_id,
        catalog,
        by_id,
    })
}
pub(super) fn document(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !super::id(id) {
        return Err("Invalid registered song identity".into());
    }
    Ok(root.join("ampdj/tracks/song-id").join(format!("{id}.json")))
}
pub(super) fn validate_directories(root: &Path) -> Result<(), String> {
    let mut path = root.to_path_buf();
    for part in ["ampdj", "tracks", "song-id"] {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(stat) if stat.file_type().is_symlink() || !stat.is_dir() => {
                return Err("ID preparation folders must be real directories".into());
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => (),
        }
    }
    Ok(())
}
pub(super) fn read_record(root: &Path, target: &Path, catalog: bool) -> Result<Vec<u8>, String> {
    if !target.starts_with(root.join("ampdj/tracks/song-id")) {
        return Err("Invalid ID preparation location".into());
    }
    if catalog {
        return crate::catalog_db::read(target)?
            .ok_or_else(|| "Missing ID preparation in the catalog; review migration".into());
    }
    let stat =
        std::fs::symlink_metadata(target).map_err(|e| format!("Missing ID preparation: {e}"))?;
    if !stat.is_file() || stat.file_type().is_symlink() {
        return Err("ID preparation must be a regular record".into());
    }
    std::fs::read(target).map_err(|e| e.to_string())
}
pub(super) fn decode(
    bytes: &[u8],
    id: &str,
    library: &str,
    sha256: &str,
) -> Result<Preparation, String> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    coordination::checked_revision(&value)
        .map_err(|e| format!("Invalid ID preparation revision: {e}"))?;
    let mut prepared: Preparation = serde_json::from_value(value).map_err(|e| e.to_string())?;
    prepared.validate()?;
    if registered_id(&prepared) != Some(id) {
        return Err("ID preparation belongs to a different song".into());
    }
    if prepared.source_sha256.as_deref() != Some(sha256) {
        return Err("ID preparation has different source content".into());
    }
    let origin = prepared
        .extensions
        .get("_amp_sync")
        .and_then(|v| v["library_id"].as_str());
    if origin != Some(library) {
        return Err("ID preparation belongs to another library".into());
    }
    preparation::assign_numbers(&mut prepared);
    crate::cue_policy::repair_legacy_entry(&mut prepared);
    prepared.validate()?;
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song_registry::{Observation, Registry, publish};

    fn seed(root: &Path, reference: &Reference, sha: &str, prep: &Preparation) {
        let mut copy = prep.clone();
        copy.source_sha256 = Some(sha.into());
        copy.extensions.insert(
            super::super::ID_FIELD.into(),
            serde_json::json!(reference.song_id),
        );
        copy.extensions.insert(
            "_amp_sync".into(),
            serde_json::to_value(coordination::Revision {
                revision: 1,
                library_id: coordination::library_id(root).unwrap(),
                device_id: "migration-fixture".into(),
                ..Default::default()
            })
            .unwrap(),
        );
        let target = document(root, &reference.song_id).unwrap();
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, serde_json::to_vec(&copy).unwrap()).unwrap();
    }
    fn fixture() -> (tempfile::TempDir, Reference) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        coordination::library_id(&root).unwrap();
        std::fs::write(root.join("a.wav"), b"audio").unwrap();
        let sha = preparation::fingerprint(&root.join("a.wav")).unwrap();
        let registry = Registry::default()
            .reconcile(&[Observation {
                path: "a.wav".into(),
                sha256: sha.clone(),
            }])
            .unwrap();
        publish(&root, &load(&root).unwrap(), &registry).unwrap();
        let reference = Reference::from_current(&registry, "a.wav").unwrap();
        seed(
            &root,
            &reference,
            &sha,
            &Preparation {
                cue_in: 3.,
                manual_override: true,
                ..Default::default()
            },
        );
        (temp, reference)
    }

    #[test]
    fn twenty_moves_and_guarded_cue_edits_use_stable_id_records() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        coordination::library_id(&root).unwrap();
        let observations: Vec<_> = (0..20)
            .map(|i| {
                let path = format!("old-{i}.wav");
                std::fs::write(root.join(&path), [i as u8]).unwrap();
                Observation {
                    sha256: preparation::fingerprint(&root.join(&path)).unwrap(),
                    path,
                }
            })
            .collect();
        let first = Registry::default().reconcile(&observations).unwrap();
        publish(&root, &load(&root).unwrap(), &first).unwrap();
        let mut originals = Vec::new();
        let mut references = Vec::new();
        for (i, observation) in observations.iter().enumerate() {
            let reference = Reference::from_current(&first, &observation.path).unwrap();
            let mut prep = Preparation {
                cue_in: i as f64,
                manual_override: true,
                manual_cues: vec![preparation::Cue {
                    id: format!("cue-{i}"),
                    label: "Mine".into(),
                    seconds: i as f64,
                    kind: "hot".into(),
                    number: Some(1),
                    extensions: Default::default(),
                }],
                ..Default::default()
            };
            prep.extensions.insert(
                "regions".into(),
                serde_json::json!([{"name":"Walkup","start":i,"end":i+8}]),
            );
            let legacy = preparation::portable(&root.join(&observation.path));
            std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
            let bytes = serde_json::to_vec(&prep).unwrap();
            std::fs::write(&legacy, &bytes).unwrap();
            originals.push((legacy, bytes));
            seed(&root, &reference, &observation.sha256, &prep);
            references.push(reference);
        }
        std::fs::create_dir(root.join("moved")).unwrap();
        let open: Vec<_> = references
            .iter()
            .map(|reference| load_preparation(&root, reference).unwrap())
            .collect();
        let moved: Vec<_> = observations
            .iter()
            .map(|old| {
                let path = format!("moved/new-{}", old.path);
                std::fs::rename(root.join(&old.path), root.join(&path)).unwrap();
                Observation {
                    path,
                    sha256: old.sha256.clone(),
                }
            })
            .collect();
        let next = first.reconcile(&moved).unwrap();
        publish(&root, &load(&root).unwrap(), &next).unwrap();
        for (i, reference) in references.iter().enumerate() {
            let loaded = load_preparation(&root, reference).unwrap();
            assert_eq!(loaded.reference().relative_path, moved[i].path);
            assert_eq!(loaded.preparation().cue_in, i as f64);
            let mut edited = loaded.preparation().clone();
            edited.cue_in += 0.25;
            let saved = open[i].save(&edited).unwrap();
            assert_eq!(saved.reference().song_id, reference.song_id);
            assert_eq!(saved.reference().relative_path, moved[i].path);
            assert_eq!(saved.preparation().cue_in, i as f64 + 0.25);
            assert_eq!(saved.preparation().manual_cues, edited.manual_cues);
            assert_eq!(
                saved.preparation().extensions["regions"],
                edited.extensions["regions"]
            );
            assert_eq!(std::fs::read(root.join(&moved[i].path)).unwrap(), [i as u8]);
        }
        for (file, bytes) in originals {
            assert_eq!(std::fs::read(file).unwrap(), bytes);
        }
        assert_eq!(load(&root).unwrap().registry().songs.len(), 20);
    }

    #[test]
    fn copies_share_cues_and_stale_edits_do_not_overwrite() {
        let (temp, reference) = fixture();
        let root = temp.path().canonicalize().unwrap();
        std::fs::copy(root.join("a.wav"), root.join("copy.wav")).unwrap();
        let base = load(&root).unwrap();
        let sha = base
            .registry()
            .songs
            .values()
            .next()
            .unwrap()
            .sha256
            .clone();
        let next = base
            .registry()
            .reconcile(&["a.wav", "copy.wav"].map(|path| Observation {
                path: path.into(),
                sha256: sha.clone(),
            }))
            .unwrap();
        publish(&root, &base, &next).unwrap();
        let a = load_preparation(&root, &reference).unwrap();
        let copy = Reference::from_current(&next, "copy.wav").unwrap();
        let stale = load_preparation(&root, &copy).unwrap();
        let mut edit = a.preparation().clone();
        edit.cue_in = 8.;
        a.save(&edit).unwrap();
        edit.cue_in = 10.;
        assert!(stale.save(&edit).err().unwrap().contains("changed"));
        assert_eq!(
            load_preparation(&root, &copy).unwrap().preparation().cue_in,
            8.
        );
        assert_eq!(std::fs::read(root.join("a.wav")).unwrap(), b"audio");
        assert_eq!(std::fs::read(root.join("copy.wav")).unwrap(), b"audio");
    }

    #[test]
    fn missing_corrupt_or_replaced_sources_never_substitute_legacy_cues() {
        let (temp, reference) = fixture();
        let root = temp.path().canonicalize().unwrap();
        let target = document(&root, &reference.song_id).unwrap();
        let legacy = preparation::portable(&root.join("a.wav"));
        let original = serde_json::to_vec(&Preparation {
            cue_in: 77.,
            ..Default::default()
        })
        .unwrap();
        std::fs::write(&legacy, &original).unwrap();
        std::fs::remove_file(&target).unwrap();
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("Missing ID preparation")
        );
        std::fs::write(&target, b"broken").unwrap();
        assert!(load_preparation(&root, &reference).is_err());
        std::fs::write(root.join("a.wav"), b"replacement").unwrap();
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("registered identity")
        );
        assert_eq!(std::fs::read(&legacy).unwrap(), original);
        assert_eq!(std::fs::read(&target).unwrap(), b"broken");
    }

    #[test]
    fn catalog_is_the_authority_and_backend_changes_invalidate_old_snapshots() {
        let (temp, reference) = fixture();
        let root = temp.path().canonicalize().unwrap();
        let old = load_preparation(&root, &reference).unwrap();
        crate::catalog_db::compact(&root).unwrap();
        let mut edit = old.preparation().clone();
        edit.cue_in = 9.;
        assert!(old.save(&edit).err().unwrap().contains("storage changed"));
        let current = load_preparation(&root, &reference).unwrap();
        let saved = current.save(&edit).unwrap();
        assert_eq!(saved.preparation().cue_in, 9.);
        let target = document(&root, &reference.song_id).unwrap();
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, b"stale physical record").unwrap();
        assert_eq!(
            load_preparation(&root, &reference)
                .unwrap()
                .preparation()
                .cue_in,
            9.
        );
        let opened = load_preparation(&root, &reference).unwrap();
        let catalog = crate::catalog_db::path(&root);
        let retained = root.join("ampdj/offline-catalog.ampdb");
        std::fs::rename(&catalog, &retained).unwrap();
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("catalog is unavailable")
        );
        assert!(
            opened
                .save(&edit)
                .err()
                .unwrap()
                .contains("catalog is unavailable")
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"stale physical record");
        assert!(!catalog.exists());
        assert!(retained.is_file());
    }

    #[test]
    fn missing_catalog_record_never_reads_a_physical_duplicate() {
        let (temp, reference) = fixture();
        let root = temp.path().canonicalize().unwrap();
        let db = rusqlite::Connection::open(crate::catalog_db::path(&root)).unwrap();
        db.execute_batch("CREATE TABLE records(key TEXT PRIMARY KEY, document TEXT NOT NULL); PRAGMA user_version=1;").unwrap();
        drop(db);
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("Missing ID preparation in the catalog")
        );
        assert!(document(&root, &reference.song_id).unwrap().is_file());
    }

    #[test]
    fn unavailable_declared_catalog_does_not_select_file_storage() {
        let (temp, reference) = fixture();
        let root = temp.path().canonicalize().unwrap();
        let identity = root.join("ampdj/library.json");
        let mut value: Value = serde_json::from_slice(&std::fs::read(&identity).unwrap()).unwrap();
        value["version"] = 2.into();
        value["store"] = "catalog.ampdb".into();
        std::fs::write(&identity, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("catalog is unavailable")
        );
        assert!(document(&root, &reference.song_id).unwrap().is_file());
        value["version"] = 999.into();
        std::fs::write(&identity, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("Unsupported library format")
        );
    }

    #[test]
    fn identity_content_and_library_markers_cannot_be_removed_or_rebound() {
        let (temp, reference) = fixture();
        let root = temp.path().canonicalize().unwrap();
        let loaded = load_preparation(&root, &reference).unwrap();
        let target = document(&root, &reference.song_id).unwrap();
        let original = std::fs::read(&target).unwrap();
        let mut edit = loaded.preparation().clone();
        edit.extensions.remove(super::super::ID_FIELD);
        assert!(loaded.save(&edit).err().unwrap().contains("identity"));
        edit = loaded.preparation().clone();
        edit.source_sha256 = None;
        assert!(loaded.save(&edit).err().unwrap().contains("source differs"));
        assert_eq!(std::fs::read(&target).unwrap(), original);
        let mut foreign: Value = serde_json::from_slice(&original).unwrap();
        foreign["_amp_sync"]["library_id"] = coordination::token().into();
        std::fs::write(&target, serde_json::to_vec(&foreign).unwrap()).unwrap();
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("another library")
        );
    }

    #[test]
    #[cfg(unix)]
    fn library_identity_symlink_is_not_followed() {
        let (temp, reference) = fixture();
        let root = temp.path().canonicalize().unwrap();
        let marker = root.join("ampdj/library.json");
        let original = root.join("identity-copy.json");
        std::fs::rename(&marker, &original).unwrap();
        std::os::unix::fs::symlink(&original, &marker).unwrap();
        assert!(
            load_preparation(&root, &reference)
                .err()
                .unwrap()
                .contains("regular record")
        );
    }
}
