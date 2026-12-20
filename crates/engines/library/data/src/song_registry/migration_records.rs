//! Read-only conversion plan. Stream one ID record at a time; do not duplicate
//! every waveform in memory or publish any record while checking the plan.
use super::{ID_FIELD, Registry, ScanPlan, prepared_song, registered_id};
use crate::{Preparation, coordination};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub struct PreparationMigration {
    source: ScanPlan,
    pub(super) binding: prepared_song::Binding,
    actor: String,
    groups: BTreeMap<String, Group>,
    links: BTreeMap<PathBuf, usize>,
    authorities: BTreeMap<PathBuf, prepared_song::Binding>,
    absent: Vec<PathBuf>,
}
struct Group {
    sha256: String,
    tracks: Vec<usize>,
    offline: Vec<OfflineInput>,
}
struct OfflineInput {
    preparation: Preparation,
    path: PathBuf,
    revision: Vec<u8>,
}
pub struct PreparationRecord {
    song_id: String,
    value: Value,
}
impl PreparationRecord {
    pub(super) fn initial(
        id: &str,
        library: &str,
        sha256: &str,
        mut prepared: Preparation,
    ) -> Result<Self, String> {
        if let Some(existing) = prepared
            .extensions
            .get("_amp_sync")
            .and_then(|v| v["library_id"].as_str())
            && existing != library
        {
            return Err(
                "New song preparation belongs to another library; review before enrollment".into(),
            );
        }
        if registered_id(&prepared).is_some_and(|saved| saved != id) {
            return Err("New content carries another permanent song ID; review enrollment".into());
        }
        prepared.source_sha256 = Some(sha256.into());
        prepared.extensions.insert(ID_FIELD.into(), id.into());
        prepared.extensions.remove("_amp_sync");
        prepared.validate()?;
        let value = coordination::merge(
            &serde_json::json!({}),
            &serde_json::json!({}),
            &serde_json::to_value(prepared).map_err(|e| e.to_string())?,
            &coordination::device_id()?,
            library,
        )?;
        Ok(Self {
            song_id: id.into(),
            value,
        })
    }
    pub fn song_id(&self) -> &str {
        &self.song_id
    }
    pub fn value(&self) -> &Value {
        &self.value
    }
}
impl ScanPlan {
    /// Build a reviewable record plan, with no writes. The actor is the device ID
    /// supplied by the existing coordinator. Conflicting copy preparations are
    /// reported before returning a plan, never resolved by picking one copy.
    pub fn into_preparation_migration(self, actor: &str) -> Result<PreparationMigration, String> {
        if actor.trim().is_empty() || actor.chars().any(char::is_control) {
            return Err("Migration requires a valid device identity".into());
        }
        self.verify_for_adoption()?;
        let binding = prepared_song::library_binding(&self.root)?;
        if binding.by_id {
            return Err("Library already uses ID preparation".into());
        }
        let mut groups: BTreeMap<String, Group> = self
            .registry
            .songs
            .iter()
            .map(|(id, song)| {
                (
                    id.clone(),
                    Group {
                        sha256: song.sha256.clone(),
                        tracks: Vec::new(),
                        offline: Vec::new(),
                    },
                )
            })
            .collect();
        let index = self.registry.index()?;
        for (i, track) in self.projection.library.tracks.iter().enumerate() {
            let id = registered_id(&track.preparation)
                .ok_or("Migration track lacks its permanent identity")?;
            let song = index.song(id).ok_or("Unknown migration identity")?;
            let path = track
                .path
                .to_str()
                .ok_or("Non-UTF8 migration path needs review")?
                .replace('\\', "/");
            if index.canonical_id(id) != Some(id) || !song.present.contains(&path) {
                return Err("Migration track is not bound to the verified scan".into());
            }
            groups
                .get_mut(id)
                .ok_or("Unknown migration group")?
                .tracks
                .push(i);
        }
        let online_origins: std::collections::BTreeSet<_> = self
            .projection
            .preparation_links
            .iter()
            .map(|link| link.previous_path.to_string_lossy().replace('\\', "/"))
            .collect();
        let mut absent = Vec::new();
        for (id, group) in &mut groups {
            let song = index.song(id).ok_or("Unknown offline migration identity")?;
            for path in &song.paths {
                if online_origins.contains(path) {
                    continue;
                }
                let audio = crate::music_sources::audio_path(&self.root, Path::new(path));
                let (mut prepared, revision) = crate::preparation::load_with_revision(&audio)?;
                let Some(revision) = revision else {
                    absent.push(PathBuf::from(path));
                    continue;
                };
                super::projection::verify_preparation_owner(&index, &prepared, id, song, path)?;
                prepared
                    .extensions
                    .insert(ID_FIELD.into(), id.clone().into());
                group.offline.push(OfflineInput {
                    preparation: prepared,
                    path: path.into(),
                    revision,
                });
            }
            if group.offline.is_empty() && group.tracks.is_empty() {
                return Err(format!(
                    "Missing song has no retained preparation; review before migration: {id}"
                ));
            }
        }
        let links = self
            .projection
            .preparation_links
            .iter()
            .enumerate()
            .map(|(i, link)| (link.current_path.clone(), i))
            .collect();
        let mut migration = PreparationMigration {
            source: self,
            binding,
            actor: actor.into(),
            groups,
            links,
            authorities: BTreeMap::new(),
            absent,
        };
        migration.authorities = migration.current_authorities()?;
        migration.verify()?;
        Ok(migration)
    }
}
impl PreparationMigration {
    pub(super) fn validate_single_owner(&self) -> Result<(), String> {
        self.source.validate_single_owner()?;
        // Historical preparation remains an input even when its audio is offline.
        // Recheck its live physical owner before publishing parent ID records.
        if self
            .input_owners()
            .any(|owner| owner.as_path() != self.root())
        {
            return Err(
                "Nested or foreign preparation ownership requires explicit migration before activation"
                    .into(),
            );
        }
        Ok(())
    }
    pub fn root(&self) -> &Path {
        self.source.root()
    }
    pub fn registry(&self) -> &Registry {
        self.source.registry()
    }
    pub fn record_count(&self) -> usize {
        self.groups.len()
    }

    /// Recheck under the eventual publisher's shared metadata lock. This method
    /// does not acquire that lock or activate migration. This verifies every
    /// generated record as well as the source evidence, without retaining all JSON.
    pub fn verify(&self) -> Result<(), String> {
        self.source.verify_for_adoption()?;
        let current = prepared_song::library_binding(self.root())?;
        if current.library_id != self.binding.library_id || current.catalog != self.binding.catalog
        {
            return Err(
                "Library identity or preparation storage changed during migration planning".into(),
            );
        }
        for input in self.groups.values().flat_map(|group| &group.offline) {
            let audio = crate::music_sources::audio_path(self.root(), &input.path);
            let (_, current) = crate::preparation::load_with_revision(&audio)?;
            if current.as_deref() != Some(input.revision.as_slice()) {
                return Err(
                    "Retained preparation for a missing song changed; review migration again"
                        .into(),
                );
            }
        }
        for path in &self.absent {
            let audio = crate::music_sources::audio_path(self.root(), path);
            if crate::preparation::load_with_revision(&audio)?.1.is_some() {
                return Err(
                    "Preparation appeared at a historical path; review migration again".into(),
                );
            }
        }
        self.verify_input_authorities()?;
        for record in self.records() {
            record?;
        }
        Ok(())
    }

    pub(super) fn verify_source_content(
        &self,
        advanced: impl FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.source.verify_content(advanced)
    }

    fn verify_input_authorities(&self) -> Result<(), String> {
        let authorities = self.current_authorities()?;
        if authorities != self.authorities {
            return Err("Preparation source authority changed; review migration again".into());
        }
        for (path, expected) in self.input_revisions() {
            let audio = crate::music_sources::audio_path(self.root(), path);
            let owner = crate::storage::root_for(&audio);
            let authority = authorities
                .get(&owner)
                .ok_or("Unknown preparation authority")?;
            if authority.catalog {
                let document = crate::preparation::portable(&audio);
                let actual = crate::catalog_db::read(&document)?
                    .ok_or("Preparation is absent from its declared catalog; review migration")?;
                if actual.as_slice() != expected {
                    return Err(
                        "Preparation differs from the declared catalog revision; review migration"
                            .into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn input_revisions(&self) -> impl Iterator<Item = (&Path, &[u8])> + '_ {
        let online = self
            .source
            .projection
            .preparation_links
            .iter()
            .map(|link| (link.previous_path.as_path(), link.revision.as_slice()));
        let offline = self
            .groups
            .values()
            .flat_map(|group| &group.offline)
            .map(|input| (input.path.as_path(), input.revision.as_slice()));
        online.chain(offline)
    }

    fn input_owners(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.input_revisions().map(|(path, _)| {
            let audio = crate::music_sources::audio_path(self.root(), path);
            crate::storage::root_for(&audio)
        })
    }

    fn current_authorities(&self) -> Result<BTreeMap<PathBuf, prepared_song::Binding>, String> {
        let mut authorities = BTreeMap::new();
        for owner in self.input_owners() {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                authorities.entry(owner.clone())
            {
                entry.insert(prepared_song::library_binding(&owner)?);
            }
        }
        Ok(authorities)
    }

    pub fn records(&self) -> impl Iterator<Item = Result<PreparationRecord, String>> + '_ {
        self.groups.iter().map(|(id, group)| self.record(id, group))
    }

    fn record(&self, id: &str, group: &Group) -> Result<PreparationRecord, String> {
        let mut payload = None;
        let mut previous_revision = 0;
        let mut origins = BTreeMap::new();
        let online = group.tracks.iter().map(|&i| {
            let track = &self.source.projection.library.tracks[i];
            let origin = self.links.get(&track.path).map(|&index| {
                let link = &self.source.projection.preparation_links[index];
                (link.previous_path.as_path(), link.revision.as_slice())
            });
            (&track.preparation, origin)
        });
        let offline = group.offline.iter().map(|input| {
            (
                &input.preparation,
                Some((input.path.as_path(), input.revision.as_slice())),
            )
        });
        for (prepared, origin) in online.chain(offline) {
            let mut value = serde_json::to_value(prepared).map_err(|e| e.to_string())?;
            let revision = coordination::checked_revision(&value)?;
            previous_revision = previous_revision.max(revision.revision);
            if prepared
                .source_sha256
                .as_ref()
                .is_some_and(|hash| hash != &group.sha256)
            {
                return Err("Migration preparation differs from verified audio".into());
            }
            let object = value.as_object_mut().ok_or("Expected preparation object")?;
            object.remove("_amp_sync");
            // File-stat cache entries describe a location, not the shared song.
            // Original records remain untouched and are pinned below for review.
            object.remove("analysis_source_stat");
            object.remove("_amp_identity_migration");
            object.insert("source_sha256".into(), group.sha256.clone().into());
            object.insert(ID_FIELD.into(), id.into());
            if payload.as_ref().is_some_and(|existing| existing != &value) {
                return Err(format!(
                    "Copies have conflicting preparation; review song {id}"
                ));
            }
            payload = Some(value);
            if let Some((previous_path, bytes)) = origin {
                let path = previous_path
                    .to_str()
                    .ok_or("Non-UTF8 preparation source needs review")?
                    .replace('\\', "/");
                origins.insert(
                    path.clone(),
                    serde_json::json!({"path":path,
                    "revision_sha256":format!("{:x}",Sha256::digest(bytes)),
                    "sync":revision}),
                );
            }
        }
        let mut value = payload.ok_or("Migration song has no verified tracks")?;
        value["_amp_identity_migration"] =
            serde_json::json!({"version":1,"origins":origins.into_values().collect::<Vec<_>>()});
        let revision = previous_revision
            .checked_add(1)
            .ok_or("Preparation revision overflow during migration")?;
        let fields = value
            .as_object()
            .ok_or("Expected preparation object")?
            .keys()
            .map(|key| (key.clone(), revision))
            .collect();
        value["_amp_sync"] = serde_json::to_value(coordination::Revision {
            revision,
            library_id: self.binding.library_id.clone(),
            device_id: self.actor.clone(),
            fields,
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
        let prepared: Preparation =
            serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        prepared.validate()?;
        Ok(PreparationRecord {
            song_id: id.into(),
            value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song_registry::{Reference, load_preparation, prepare_scan};

    fn prep(root: &Path, path: &str, cue: f64, revision: u64) -> Vec<u8> {
        let mut prepared = Preparation {
            cue_in: cue,
            manual_override: true,
            ..Default::default()
        };
        prepared.extensions.insert(
            "regions".into(),
            serde_json::json!([{"name":"Intro","start":cue,"end":cue+8.}]),
        );
        prepared.extensions.insert(
            "analysis_source_stat".into(),
            serde_json::json!({"path":path}),
        );
        prepared.extensions.insert(
            "_amp_sync".into(),
            serde_json::to_value(coordination::Revision {
                revision,
                library_id: coordination::library_id(root).unwrap(),
                device_id: "old-device".into(),
                ..Default::default()
            })
            .unwrap(),
        );
        let target = crate::preparation::portable(&root.join(path));
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let bytes = serde_json::to_vec(&prepared).unwrap();
        std::fs::write(target, &bytes).unwrap();
        bytes
    }
    fn root() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        coordination::library_id(temp.path()).unwrap();
        temp
    }

    #[test]
    fn records_stream_into_the_id_reader_without_rewriting_original_preparation() {
        let temp = root();
        let root = temp.path().canonicalize().unwrap();
        let mut originals = Vec::new();
        for i in 0..20 {
            let path = format!("song-{i}.wav");
            std::fs::write(root.join(&path), [i as u8]).unwrap();
            originals.push((path.clone(), prep(&root, &path, i as f64, 7)));
        }
        let migration = prepare_scan(&root, |_| Ok(()))
            .unwrap()
            .into_preparation_migration("migration-device")
            .unwrap();
        assert_eq!(migration.record_count(), 20);
        let records: Vec<_> = migration.records().collect::<Result<_, _>>().unwrap();
        assert!(!root.join("ampdj/song-registry.json").exists());
        assert!(!root.join("ampdj/tracks/song-id").exists());
        for record in &records {
            assert_eq!(record.value()["_amp_sync"]["revision"], 8);
            assert!(record.value().get("analysis_source_stat").is_none());
            assert_eq!(
                record.value()["_amp_identity_migration"]["origins"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
        }
        migration.verify().unwrap();
        // Fixture-only publication: production activation/compatibility fencing
        // is a separate step, not performed by this read-only plan.
        for record in &records {
            let target = prepared_song::document(&root, record.song_id()).unwrap();
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            coordination::atomic_write(&target, record.value()).unwrap();
        }
        super::super::publish(
            &root,
            &super::super::load(&root).unwrap(),
            migration.registry(),
        )
        .unwrap();
        for (path, bytes) in originals {
            let reference = Reference::from_current(migration.registry(), &path).unwrap();
            let loaded = load_preparation(&root, &reference).unwrap();
            let original: Preparation = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(loaded.preparation().cue_in, original.cue_in);
            assert_eq!(
                loaded.preparation().extensions["regions"],
                original.extensions["regions"]
            );
            assert_eq!(
                std::fs::read(crate::preparation::portable(&root.join(path))).unwrap(),
                bytes
            );
        }
    }

    #[test]
    fn identical_copy_values_merge_origins_but_conflicting_cues_require_review() {
        for conflict in [false, true] {
            let temp = root();
            let root = temp.path().canonicalize().unwrap();
            for path in ["a.wav", "b.wav"] {
                std::fs::write(root.join(path), b"same audio").unwrap();
            }
            let a = prep(&root, "a.wav", 3., 2);
            let b = prep(&root, "b.wav", if conflict { 9. } else { 3. }, 9);
            let migration = prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("migration-device");
            if conflict {
                assert!(migration.err().unwrap().contains("conflicting preparation"));
            } else {
                let migration = migration.unwrap();
                assert_eq!(migration.record_count(), 1);
                let record = migration.records().next().unwrap();
                let record = record.unwrap();
                assert_eq!(record.value()["_amp_sync"]["revision"], 10);
                assert_eq!(
                    record.value()["_amp_identity_migration"]["origins"]
                        .as_array()
                        .unwrap()
                        .len(),
                    2
                );
            }
            for (path, bytes) in [("a.wav", a), ("b.wav", b)] {
                assert_eq!(
                    std::fs::read(crate::preparation::portable(&root.join(path))).unwrap(),
                    bytes
                );
            }
            assert!(!root.join("ampdj/tracks/song-id").exists());
        }
    }

    #[test]
    fn changed_registry_or_library_binding_invalidates_the_migration_plan() {
        let temp = root();
        let root = temp.path().canonicalize().unwrap();
        std::fs::write(root.join("a.wav"), b"audio").unwrap();
        let migration = prepare_scan(&root, |_| Ok(()))
            .unwrap()
            .into_preparation_migration("migration-device")
            .unwrap();
        let marker = root.join("ampdj/library.json");
        let original = std::fs::read(&marker).unwrap();
        let mut changed: Value = serde_json::from_slice(&original).unwrap();
        changed["id"] = coordination::token().into();
        std::fs::write(&marker, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(migration.verify().unwrap_err().contains("Library identity"));
        std::fs::write(&marker, original).unwrap();
        super::super::publish(
            &root,
            &super::super::load(&root).unwrap(),
            migration.registry(),
        )
        .unwrap();
        assert!(migration.verify().unwrap_err().contains("registry changed"));
    }

    #[test]
    fn invalid_revision_or_overflow_is_not_silently_reset_by_migration() {
        for revision in [
            Value::Bool(false),
            serde_json::to_value(coordination::Revision {
                revision: u64::MAX,
                ..Default::default()
            })
            .unwrap(),
        ] {
            let temp = root();
            let root = temp.path().canonicalize().unwrap();
            std::fs::write(root.join("a.wav"), b"audio").unwrap();
            prep(&root, "a.wav", 3., 1);
            let target = crate::preparation::portable(&root.join("a.wav"));
            let mut value: Value =
                serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
            value["_amp_sync"] = revision;
            let bytes = serde_json::to_vec(&value).unwrap();
            std::fs::write(&target, &bytes).unwrap();
            let migration = prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("migration-device");
            assert!(migration.is_err());
            assert_eq!(std::fs::read(target).unwrap(), bytes);
            assert!(!root.join("ampdj/tracks/song-id").exists());
        }
    }

    #[test]
    fn missing_song_preparation_is_retained_and_never_guessed_when_absent() {
        for has_preparation in [true, false] {
            let temp = root();
            let root = temp.path().canonicalize().unwrap();
            std::fs::write(root.join("a.wav"), b"audio").unwrap();
            let registry = Registry::default()
                .reconcile(&[super::super::Observation {
                    path: "a.wav".into(),
                    sha256: crate::preparation::fingerprint(&root.join("a.wav")).unwrap(),
                }])
                .unwrap();
            super::super::publish(&root, &super::super::load(&root).unwrap(), &registry).unwrap();
            if has_preparation {
                prep(&root, "a.wav", 7., 4);
            }
            std::fs::remove_file(root.join("a.wav")).unwrap();
            let result = prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("migration-device");
            if has_preparation {
                let migration = result.unwrap();
                assert_eq!(migration.record_count(), 1);
                let record = migration.records().next().unwrap().unwrap();
                assert_eq!(record.value()["cue_in"], 7.);
                assert!(
                    migration
                        .registry()
                        .songs
                        .values()
                        .next()
                        .unwrap()
                        .present
                        .is_empty()
                );
                prep(&root, "a.wav", 9., 5);
                assert!(
                    migration
                        .verify()
                        .unwrap_err()
                        .contains("missing song changed")
                );
            } else {
                assert!(result.err().unwrap().contains("no retained preparation"));
            }
            assert!(!root.join("ampdj/tracks/song-id").exists());
            assert!(!root.join("a.wav").exists());
        }
    }

    #[test]
    fn missing_duplicate_conflicts_and_new_historical_cues_require_review() {
        for online in [true, false] {
            let temp = root();
            let root = temp.path().canonicalize().unwrap();
            for path in ["a.wav", "b.wav"] {
                std::fs::write(root.join(path), b"same audio").unwrap();
            }
            let scan = prepare_scan(&root, |_| Ok(())).unwrap();
            super::super::publish(&root, &super::super::load(&root).unwrap(), scan.registry())
                .unwrap();
            prep(&root, "a.wav", 3., 2);
            std::fs::remove_file(root.join("b.wav")).unwrap();
            if !online {
                std::fs::remove_file(root.join("a.wav")).unwrap();
            }
            let migration = prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("device")
                .unwrap();
            prep(&root, "b.wav", 9., 3);
            assert!(migration.verify().unwrap_err().contains("historical path"));
            let result = prepare_scan(&root, |_| Ok(()))
                .unwrap()
                .into_preparation_migration("device");
            assert!(result.err().unwrap().contains("conflicting preparation"));
            assert!(!root.join("ampdj/tracks/song-id").exists());
        }
    }

    #[test]
    fn legacy_file_cannot_replace_an_absent_authoritative_catalog_record() {
        let temp = root();
        let root = temp.path().canonicalize().unwrap();
        std::fs::write(root.join("a.wav"), b"audio").unwrap();
        let bytes = prep(&root, "a.wav", 7., 4);
        let db = rusqlite::Connection::open(crate::catalog_db::path(&root)).unwrap();
        db.execute_batch("CREATE TABLE records(key TEXT PRIMARY KEY, document TEXT NOT NULL); PRAGMA user_version=1;").unwrap();
        drop(db);
        let result = prepare_scan(&root, |_| Ok(()))
            .unwrap()
            .into_preparation_migration("migration-device");
        assert!(result.err().unwrap().contains("declared catalog"));
        assert_eq!(
            std::fs::read(crate::preparation::portable(&root.join("a.wav"))).unwrap(),
            bytes
        );
        assert!(!root.join("ampdj/tracks/song-id").exists());
        assert!(!root.join("ampdj/song-registry.json").exists());
    }
}
