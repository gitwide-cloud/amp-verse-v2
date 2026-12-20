//! Permanent identity ledger. Planning is pure; publication never touches audio or preparation.
//! Callers supply verified file SHA256s, not names or repeat-avoidance identities.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};
mod registered_rescan;
pub(crate) use registered_rescan::refresh as refresh_registered_locations;
mod library_backup;
pub(crate) use library_backup::recover_rollback;
pub use library_backup::{LibraryBackup, backup_library, rollback_library};
mod projection;
pub use projection::{PreparationLink, Projection, project};
mod activation;
pub use activation::{ActivationRecovery, recover_activation, validate_activation_scope};
mod migration_records;
mod migration_stage;
pub use migration_stage::{StagedMigration, StagingProgress};
mod playlist;
mod prepared_song;
#[cfg(test)]
mod routing_tests;
mod source_playlist;
pub use migration_records::{PreparationMigration, PreparationRecord};
pub(crate) use prepared_song::{active_target, has_registered_data, uses_registered_preparation};
mod scan_plan;
pub(crate) use playlist::{
    attach_document as attach_playlist_document, resolve_document as resolve_playlist_document,
};
pub use prepared_song::{PreparedSong, load_preparation};
pub use scan_plan::{ScanPlan, ScanProgress, prepare_scan};
pub const ID_FIELD: &str = "amp_song_id";

pub fn registered_id(preparation: &crate::Preparation) -> Option<&str> {
    preparation
        .extensions
        .get(ID_FIELD)
        .and_then(serde_json::Value::as_str)
        .filter(|value| id(value))
}

pub(crate) fn validate_preparation(preparation: &crate::Preparation) -> Result<(), String> {
    if preparation.extensions.contains_key(ID_FIELD) && registered_id(preparation).is_none() {
        return Err("Invalid registered song ID".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Song {
    pub sha256: String,
    /// Every observed location, including locations now missing or offline.
    pub paths: BTreeSet<String>,
    /// Locations present in the last complete snapshot. Not an availability promise.
    pub present: BTreeSet<String>,
    /// IDs used before this ledger existed, including byte-identical copies.
    pub aliases: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Registry {
    pub version: u32,
    pub songs: BTreeMap<String, Song>,
}

/// One validated lookup view per snapshot, shared by batch consumers rather than
/// searching the whole catalog again for every playlist row.
pub struct Index<'a> {
    ids: BTreeMap<&'a str, (&'a str, &'a Song)>,
}
impl<'a> Index<'a> {
    pub fn song(&self, reference: &str) -> Option<&'a Song> {
        self.ids.get(reference).map(|(_, song)| *song)
    }
    pub fn canonical_id(&self, reference: &str) -> Option<&'a str> {
        self.ids.get(reference).map(|(id, _)| *id)
    }
    pub fn resolve(&self, reference: &Reference) -> Result<Option<&'a str>, String> {
        if reference.owner.is_some() {
            return Err("A foreign song reference needs its owning Library".into());
        }
        if !id(&reference.song_id) || !path(&reference.relative_path) {
            return Err("Invalid permanent song reference".into());
        }
        let song = self
            .song(&reference.song_id)
            .ok_or("Unknown permanent song ID")?;
        if !song.paths.contains(&reference.relative_path) {
            return Err("Song reference path does not belong to its identity".into());
        }
        Ok(song
            .present
            .get(&reference.relative_path)
            .or_else(|| song.present.first())
            .map(String::as_str))
    }
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            version: 1,
            songs: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Observation {
    pub path: String,
    pub sha256: String,
}

/// Reference within a library-scoped playlist, sync envelope or log. The path is a hint;
/// the registered ID owns the reference even when that path is later reused.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReferenceOwner {
    pub library_id: String,
    pub source_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Reference {
    #[serde(
        default,
        rename = "_amp_owner",
        skip_serializing_if = "Option::is_none"
    )]
    pub owner: Option<ReferenceOwner>,
    pub song_id: String,
    pub relative_path: String,
}
impl Reference {
    pub fn from_current(registry: &Registry, current_path: &str) -> Result<Self, String> {
        let song_id = registry
            .id_at(current_path)
            .ok_or("Song is not registered at this path")?;
        Ok(Self {
            owner: None,
            song_id: song_id.into(),
            relative_path: current_path.into(),
        })
    }

    /// None means known but offline; an unknown ID is an error. Neither starts playback.
    pub fn resolve<'a>(&self, registry: &'a Registry) -> Result<Option<&'a str>, String> {
        registry.index()?.resolve(self)
    }
}

/// Compatibility ID, adopted at first registration rather than invalidating saved references.
pub fn legacy_id(path: &str) -> String {
    format!(
        "song_{:x}",
        Sha256::digest(path.replace('\\', "/").as_bytes())
    )
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn id(value: &str) -> bool {
    value.strip_prefix("song_").is_some_and(hash)
}
fn path(value: &str) -> bool {
    !value.is_empty()
        && !value.contains(['\\', ':', '\0'])
        && !value.chars().any(char::is_control)
        && !value
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
        && !Path::new(value).is_absolute()
        && Path::new(value)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

impl Registry {
    pub fn index(&self) -> Result<Index<'_>, String> {
        self.validate()?;
        let ids = self
            .songs
            .iter()
            .flat_map(|(key, song)| {
                song.aliases
                    .iter()
                    .chain(std::iter::once(key))
                    .map(move |alias| (alias.as_str(), (key.as_str(), song)))
            })
            .collect();
        Ok(Index { ids })
    }

    pub(crate) fn validate_successor(&self, next: &Registry) -> Result<(), String> {
        next.validate()?;
        for (id, previous) in &self.songs {
            let retained = next
                .songs
                .get(id)
                .ok_or("Song registry cannot discard existing identities")?;
            if previous.sha256 != retained.sha256
                || !previous.paths.is_subset(&retained.paths)
                || !previous.aliases.is_subset(&retained.aliases)
            {
                return Err("Song registry cannot discard existing content or aliases".into());
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported song registry version".into());
        }
        let mut hashes = BTreeSet::new();
        let mut aliases = BTreeMap::new();
        let mut present = BTreeSet::new();
        for (key, song) in &self.songs {
            if !id(key)
                || !hash(&song.sha256)
                || !hashes.insert(&song.sha256)
                || song.paths.is_empty()
                || !song.paths.iter().all(|p| path(p))
                || !song.present.is_subset(&song.paths)
                || !song.aliases.iter().all(|a| id(a))
            {
                return Err("Invalid song registry record".into());
            }
            for alias in song.aliases.iter().chain(std::iter::once(key)) {
                if aliases.insert(alias, key).is_some_and(|owner| owner != key) {
                    return Err("Ambiguous song registry ID".into());
                }
            }
            if song.present.iter().any(|p| !present.insert(p)) {
                return Err("Ambiguous current song location".into());
            }
        }
        Ok(())
    }

    /// Reconcile a COMPLETE snapshot of one library. Partial scans must not call this.
    /// Returns a new ledger; invalid input cannot partly mutate the old one.
    pub fn reconcile(&self, observed: &[Observation]) -> Result<Self, String> {
        self.validate()?;
        let mut paths = BTreeSet::new();
        for item in observed {
            if !path(&item.path) || !hash(&item.sha256) || !paths.insert(&item.path) {
                return Err("Invalid or duplicate song observation".into());
            }
        }
        let mut next = self.clone();
        for song in next.songs.values_mut() {
            song.present.clear();
        }
        let mut by_hash: BTreeMap<String, String> = next
            .songs
            .iter()
            .map(|(id, song)| (song.sha256.clone(), id.clone()))
            .collect();
        let mut by_alias: BTreeMap<String, String> = BTreeMap::new();
        for (key, song) in &next.songs {
            by_alias.insert(key.clone(), key.clone());
            for alias in &song.aliases {
                by_alias.insert(alias.clone(), key.clone());
            }
        }
        let mut sorted: Vec<_> = observed.iter().collect();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        for item in sorted {
            let legacy = legacy_id(&item.path);
            let canonical = if let Some(known) = by_hash.get(&item.sha256) {
                known.clone()
            } else {
                // Replacing bytes at an old path must not steal its former identity.
                let key = if !by_alias.contains_key(&legacy) {
                    legacy.clone()
                } else {
                    format!(
                        "song_{:x}",
                        Sha256::digest(format!("amp-song-v1\0{}\0{}", item.path, item.sha256))
                    )
                };
                if by_alias.contains_key(&key) {
                    return Err("Song registry identity collision".into());
                }
                next.songs.insert(
                    key.clone(),
                    Song {
                        sha256: item.sha256.clone(),
                        paths: BTreeSet::new(),
                        present: BTreeSet::new(),
                        aliases: BTreeSet::new(),
                    },
                );
                by_hash.insert(item.sha256.clone(), key.clone());
                by_alias.insert(key.clone(), key.clone());
                key
            };
            let alias_available = by_alias
                .get(&legacy)
                .is_none_or(|owner| owner == &canonical);
            let song = next
                .songs
                .get_mut(&canonical)
                .ok_or("Missing song registry record")?;
            song.paths.insert(item.path.clone());
            song.present.insert(item.path.clone());
            if alias_available {
                by_alias.insert(legacy.clone(), canonical);
                song.aliases.insert(legacy);
            }
        }
        next.validate()?;
        Ok(next)
    }

    pub fn canonical_id(&self, reference: &str) -> Option<&str> {
        self.songs
            .iter()
            .find(|(key, song)| key.as_str() == reference || song.aliases.contains(reference))
            .map(|(key, _)| key.as_str())
    }

    pub fn id_at(&self, current_path: &str) -> Option<&str> {
        self.songs
            .iter()
            .find(|(_, song)| song.present.contains(current_path))
            .map(|(key, _)| key.as_str())
    }

    /// Historical paths are hints only. Refuse reuse rather than play another song.
    pub fn resolve_path(&self, old_path: &str) -> Result<Option<&str>, String> {
        let mut owners = self
            .songs
            .values()
            .filter(|song| song.paths.contains(old_path));
        let Some(song) = owners.next() else {
            return Ok(None);
        };
        if owners.next().is_some() {
            return Err("Song path was reused; select the song by ID".into());
        }
        Ok(song.present.first().map(String::as_str))
    }

    pub fn locations(&self, reference: &str) -> Option<&BTreeSet<String>> {
        let key = self.canonical_id(reference)?;
        self.songs.get(key).map(|song| &song.present)
    }

    /// Read-only migration plan for old ordered playlists. Repeated occurrences
    /// deliberately survive; neither this method nor resolution edits the playlist.
    pub fn adopt_legacy_paths(&self, paths: &[PathBuf]) -> Result<Vec<Reference>, String> {
        let aliases = self.alias_index();
        paths
            .iter()
            .map(|old| {
                let relative_path = old
                    .to_str()
                    .ok_or("Non-UTF8 playlist path needs review")?
                    .replace('\\', "/");
                if !path(&relative_path) {
                    return Err("Invalid legacy playlist path".into());
                }
                let legacy = legacy_id(&relative_path);
                let canonical = aliases
                    .get(legacy.as_str())
                    .ok_or_else(|| format!("Unregistered playlist song: {relative_path}"))?;
                Ok(Reference {
                    owner: None,
                    song_id: (*canonical).into(),
                    relative_path,
                })
            })
            .collect()
    }

    /// Smart-list decisions/logs keep unknown IDs (e.g. offline sources). Never
    /// drop an exclusion merely because its source was absent from the snapshot.
    pub fn canonicalize_ids(&self, references: &[String]) -> Vec<String> {
        let aliases = self.alias_index();
        references
            .iter()
            .map(|reference| {
                aliases
                    .get(reference.as_str())
                    .copied()
                    .unwrap_or(reference)
                    .into()
            })
            .collect()
    }

    fn alias_index(&self) -> BTreeMap<&str, &str> {
        self.songs
            .iter()
            .flat_map(|(key, song)| {
                song.aliases
                    .iter()
                    .chain(std::iter::once(key))
                    .map(move |alias| (alias.as_str(), key.as_str()))
            })
            .collect()
    }
}

/// Revision is exact persisted bytes; stale writers fail without replacing the ledger.
pub struct Snapshot {
    registry: Registry,
    revision: Option<Vec<u8>>,
}
impl Snapshot {
    pub fn registry(&self) -> &Registry {
        &self.registry
    }
}
fn document(root: &Path) -> PathBuf {
    root.join("ampdj/song-registry.json")
}
fn bytes(file: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(file) {
        Ok(stat) if !stat.is_file() || stat.file_type().is_symlink() => {
            Err("Song registry must be a regular file".into())
        }
        Ok(_) => fs::read(file).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
pub fn load(root: &Path) -> Result<Snapshot, String> {
    let revision = bytes(&document(root))?;
    if revision.is_none() && prepared_song::uses_registered_preparation(root)? {
        return Err("Registered song ledger is missing; restore library data before use".into());
    }
    let registry = revision
        .as_ref()
        .map(|b| serde_json::from_slice(b))
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let snapshot = Snapshot { registry, revision };
    snapshot.registry.validate()?;
    Ok(snapshot)
}
pub fn publish(root: &Path, base: &Snapshot, next: &Registry) -> Result<(), String> {
    base.registry.validate_successor(next)?;
    // Establish the library identity before the first durable registry. Once a
    // registry exists, losing that marker must fail rather than enroll a new ID.
    crate::coordination::library_id(root)?;
    let file = document(root);
    crate::coordination::directory(&root.join("ampdj"))?;
    let _lock = crate::coordination::Lock::acquire(&file)?;
    if bytes(&file)? != base.revision {
        return Err("Song registry changed; rescan before saving".into());
    }
    crate::storage::register(root);
    crate::coordination::atomic_write(&file, next)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn observation(path: &str, contents: &[u8]) -> Observation {
        Observation {
            path: path.into(),
            sha256: format!("{:x}", Sha256::digest(contents)),
        }
    }

    #[test]
    fn twenty_moves_and_restart_preserve_ids_aliases_and_original_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let original: Vec<_> = (0..20)
            .map(|i| observation(&format!("song-{i}.wav"), &[i]))
            .collect();
        for (i, item) in original.iter().enumerate() {
            fs::write(root.join(&item.path), [i as u8]).unwrap();
        }
        let saved = Registry::default().reconcile(&original).unwrap();
        publish(root, &load(root).unwrap(), &saved).unwrap();
        fs::create_dir(root.join("moved")).unwrap();
        let moved: Vec<_> = original
            .iter()
            .enumerate()
            .map(|(i, old)| {
                let new = format!("moved/renamed-{i}.wav");
                fs::rename(root.join(&old.path), root.join(&new)).unwrap();
                observation(&new, &fs::read(root.join(&new)).unwrap())
            })
            .collect();
        let restarted = load(root).unwrap();
        let relinked = restarted.registry.reconcile(&moved).unwrap();
        publish(root, &restarted, &relinked).unwrap();
        let final_state = load(root).unwrap().registry;
        assert_eq!(final_state.songs.len(), 20);
        for (i, (old, new)) in original.iter().zip(&moved).enumerate() {
            let id = legacy_id(&old.path);
            assert_eq!(final_state.id_at(&new.path), Some(id.as_str()));
            assert_eq!(
                final_state.resolve_path(&old.path).unwrap(),
                Some(new.path.as_str())
            );
            assert_eq!(
                final_state.canonical_id(&legacy_id(&new.path)),
                Some(id.as_str())
            );
            assert_eq!(fs::read(root.join(&new.path)).unwrap(), [i as u8]);
        }
    }

    #[test]
    fn copies_share_identity_and_keep_both_legacy_references() {
        let a = observation("a.wav", b"same");
        let b = observation("b.wav", b"same");
        let registry = Registry::default().reconcile(&[b, a]).unwrap();
        assert_eq!(registry.songs.len(), 1);
        assert_eq!(
            registry.canonical_id(&legacy_id("b.wav")),
            registry.id_at("a.wav")
        );
        assert_eq!(registry.locations(&legacy_id("b.wav")).unwrap().len(), 2);
    }

    #[test]
    fn replacement_does_not_inherit_old_id_or_redirect_old_path() {
        let before = Registry::default()
            .reconcile(&[observation("same.wav", b"old")])
            .unwrap();
        let after = before
            .reconcile(&[observation("same.wav", b"replacement")])
            .unwrap();
        let old = legacy_id("same.wav");
        assert_ne!(after.id_at("same.wav"), Some(old.as_str()));
        assert!(after.locations(&old).unwrap().is_empty());
        assert!(after.resolve_path("same.wav").is_err());
    }

    #[test]
    fn missing_songs_stay_registered_and_failed_plans_leave_the_base_unchanged() {
        let old = Registry::default()
            .reconcile(&[observation("a.wav", b"audio")])
            .unwrap();
        let absent = old.reconcile(&[]).unwrap();
        assert_eq!(absent.songs.len(), 1);
        assert!(absent.locations(&legacy_id("a.wav")).unwrap().is_empty());
        for invalid in [
            "../escape.wav",
            "/absolute.wav",
            "a//b.wav",
            "a\\b.wav",
            "a/./b.wav",
        ] {
            assert!(old.reconcile(&[observation(invalid, b"audio")]).is_err());
        }
        assert_eq!(old.id_at("a.wav"), Some(legacy_id("a.wav").as_str()));
        assert!(
            old.reconcile(&[observation("a.wav", b"one"), observation("a.wav", b"two")])
                .is_err()
        );
    }

    #[test]
    fn stale_and_corrupt_ledgers_are_not_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let first = load(root).unwrap();
        let stale = load(root).unwrap();
        let next = first
            .registry
            .reconcile(&[observation("a.wav", b"audio")])
            .unwrap();
        publish(root, &first, &next).unwrap();
        assert_eq!(
            crate::library_commits::kind(&document(root)),
            Some((root.into(), crate::library_commits::Kind::Catalog))
        );
        let saved = fs::read(document(root)).unwrap();
        assert!(publish(root, &stale, &Registry::default()).is_err());
        assert!(publish(root, &load(root).unwrap(), &Registry::default()).is_err());
        assert_eq!(fs::read(document(root)).unwrap(), saved);
        fs::write(document(root), b"not JSON").unwrap();
        assert!(load(root).is_err());
        assert!(publish(root, &first, &next).is_err());
        assert_eq!(fs::read(document(root)).unwrap(), b"not JSON");
    }

    #[test]
    fn permanent_reference_survives_move_and_cannot_follow_a_replacement() {
        let initial = Registry::default()
            .reconcile(&[observation("a.wav", b"original")])
            .unwrap();
        let reference = Reference::from_current(&initial, "a.wav").unwrap();
        let moved = initial
            .reconcile(&[
                observation("renamed.wav", b"original"),
                observation("a.wav", b"different song"),
            ])
            .unwrap();
        assert_eq!(reference.resolve(&moved).unwrap(), Some("renamed.wav"));
        assert_ne!(
            Reference::from_current(&moved, "a.wav").unwrap().song_id,
            reference.song_id
        );
        let offline = moved
            .reconcile(&[observation("a.wav", b"different song")])
            .unwrap();
        assert_eq!(reference.resolve(&offline).unwrap(), None);
        let unknown = Reference {
            owner: None,
            song_id: legacy_id("unknown.wav"),
            relative_path: "a.wav".into(),
        };
        assert!(unknown.resolve(&moved).is_err());
    }

    #[test]
    fn legacy_playlist_order_repeats_and_missing_smart_decisions_survive_migration() {
        let registry = Registry::default()
            .reconcile(&[
                observation("a.wav", b"a"),
                observation("b.wav", b"b"),
                observation("copy.wav", b"a"),
            ])
            .unwrap();
        let paths = vec!["b.wav".into(), "copy.wav".into(), "b.wav".into()];
        let references = registry.adopt_legacy_paths(&paths).unwrap();
        assert_eq!(references.len(), 3);
        assert_eq!(references[0], references[2]);
        assert_eq!(references[1].song_id, legacy_id("a.wav"));
        assert_eq!(references[1].relative_path, "copy.wav");
        let decisions = vec![legacy_id("copy.wav"), legacy_id("offline.wav")];
        assert_eq!(
            registry.canonicalize_ids(&decisions),
            vec![legacy_id("a.wav"), legacy_id("offline.wav")]
        );
        assert!(
            registry
                .adopt_legacy_paths(&["unregistered.wav".into()])
                .is_err()
        );
        assert!(
            registry
                .adopt_legacy_paths(&["../outside.wav".into()])
                .is_err()
        );
    }
}
