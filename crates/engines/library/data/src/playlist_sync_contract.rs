//! Staged playlist-only wire contract. No routes, publication, retries or deletion enabled.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const PROTOCOL: u32 = 1;
/// Explicitly negotiated permanent-ID contract. Legacy clients keep protocol 1.
pub const REGISTERED_PROTOCOL: u32 = 2;
pub const MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Normal,
    Smart,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Create,
    Update,
    Delete,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Private,
    Unlisted,
    Public,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub protocol: u32,
    pub operation_id: String,
    pub device_id: String,
    pub server_id: String,
    pub library_id: String,
    pub document_id: String,
    pub kind: Kind,
    pub document_version: u32,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_visibility: Option<Visibility>,
    pub base_revision: Option<Value>,
    pub document: Option<Value>,
}

/// Never a numeric catalog index, filesystem absolute path, or Android content URI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrackRef {
    pub library_id: String,
    pub track_key: String,
    pub relative_path: String,
}
impl TrackRef {
    /// Validates identity, not availability. Missing audio is intentionally representable.
    pub fn validate(&self, library: &str) -> Result<(), String> {
        self.validate_path(library)?;
        let expected = format!("song_{:x}", Sha256::digest(self.relative_path.as_bytes()));
        if expected != self.track_key {
            return Err("Track key does not match relative path".into());
        }
        Ok(())
    }

    /// Protocol 2 keeps server/library authority and verifies the ID-to-location
    /// association in the shared ledger. Availability is deliberately separate.
    pub fn validate_registered(
        &self,
        library: &str,
        registry: &crate::song_registry::Registry,
    ) -> Result<(), String> {
        self.validate_indexed(library, &registry.index()?)
    }

    fn validate_indexed(
        &self,
        library: &str,
        index: &crate::song_registry::Index<'_>,
    ) -> Result<(), String> {
        self.validate_path(library)?;
        let song = index
            .song(&self.track_key)
            .ok_or("Unknown registered track key")?;
        if !song.paths.contains(&self.relative_path) {
            return Err("Track path does not belong to registered song".into());
        }
        Ok(())
    }

    fn validate_path(&self, library: &str) -> Result<(), String> {
        if self.library_id != library {
            return Err("Track belongs to another library".into());
        }
        if self.relative_path.is_empty()
            || self.relative_path.len() > 4096
            || self.relative_path.contains(['\\', ':', '\0'])
            || self
                .relative_path
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == "..")
        {
            return Err("Expected portable root-relative track path".into());
        }
        Ok(())
    }
}
fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
/// A legacy document ID is an exact filename stem, never a path.
pub fn safe_existing_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 512
        && value != "."
        && value != ".."
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}
impl Operation {
    /// Pure validation only. A delete names its baseline and carries no document;
    /// the server keeps a tombstone so every device removes its copy.
    pub fn validate(&self, server: &str, library: &str) -> Result<(), String> {
        self.validate_using(server, library, PROTOCOL, |track| track.validate(library))
    }

    pub fn validate_registered(
        &self,
        server: &str,
        library: &str,
        registry: &crate::song_registry::Registry,
    ) -> Result<(), String> {
        let index = registry.index()?;
        self.validate_using(server, library, REGISTERED_PROTOCOL, |track| {
            track.validate_indexed(library, &index)
        })
    }

    fn validate_using(
        &self,
        server: &str,
        library: &str,
        protocol: u32,
        validate_track: impl Fn(&TrackRef) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.protocol != protocol {
            return Err("Unsupported playlist sync protocol".into());
        }
        if self.server_id != server
            || self.library_id != library
            || server.is_empty()
            || library.is_empty()
        {
            return Err("Wrong canonical server or library".into());
        }
        if !token(&self.operation_id) || !token(&self.device_id) {
            return Err("Invalid operation/device ID".into());
        }
        if match self.kind {
            Kind::Normal => self.document_version != 1,
            Kind::Smart => !(1..=5).contains(&self.document_version),
        } {
            return Err("Unsupported document schema".into());
        }
        let prefix = match self.kind {
            Kind::Normal => "normal_",
            Kind::Smart => "smart_",
        };
        let id = self
            .document_id
            .strip_prefix(prefix)
            .filter(|id| {
                if self.action == Action::Create {
                    token(id)
                } else {
                    safe_existing_id(id)
                }
            })
            .ok_or("Invalid document ID")?;
        if self.action != Action::Create && self.creation_visibility.is_some() {
            return Err("Initial visibility is only valid when creating a playlist".into());
        }
        if self.action == Action::Update && self.base_revision.is_none() {
            return Err("Update requires a baseline".into());
        }
        if self.action == Action::Delete {
            if self.base_revision.as_ref().is_none_or(|r| !r.is_object()) {
                return Err("Delete requires a baseline".into());
            }
            if self.document.is_some() {
                return Err("Delete carries no document".into());
            }
            return Ok(());
        }
        if self.kind == Kind::Normal
            && (self.action == Action::Create) != self.base_revision.is_none()
        {
            return Err("Create requires no baseline; update requires a baseline".into());
        }
        if self.base_revision.as_ref().is_some_and(|r| !r.is_object()) {
            return Err("Expected revision object".into());
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > MAX_BYTES {
            return Err("Playlist operation too large".into());
        }
        let doc = self
            .document
            .as_ref()
            .and_then(Value::as_object)
            .ok_or("Expected complete playlist document")?;
        if doc.keys().any(|k| k.starts_with("_amp_")) {
            return Err("Storage-managed fields belong in the revision envelope".into());
        }
        if doc
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|n| n.trim().is_empty() || n.len() > 200)
        {
            return Err("Invalid playlist name".into());
        }
        if doc
            .get("companion_available")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err("Invalid companion availability".into());
        }
        match self.kind {
            Kind::Normal => {
                if doc.get("version").and_then(Value::as_u64) != Some(1) {
                    return Err("Unsupported normal playlist version".into());
                }
                let tracks = doc
                    .get("tracks")
                    .and_then(Value::as_array)
                    .ok_or("Expected ordered track references")?;
                if tracks.len() > 20000 {
                    return Err("Too many playlist tracks".into());
                }
                for track in tracks {
                    validate_track(
                        &serde_json::from_value::<TrackRef>(track.clone())
                            .map_err(|e| e.to_string())?,
                    )?;
                }
            }
            Kind::Smart => {
                // Validate through shared rules without reserializing: unknown compatible fields survive.
                let rules: crate::show::SmartPlaylist =
                    serde_json::from_value(Value::Object(doc.clone()))
                        .map_err(|e| e.to_string())?;
                if rules.id != id {
                    return Err("Smart rule ID differs from document ID".into());
                }
                if rules.source_library.as_ref().is_some_and(|v| v != library) {
                    return Err("Smart rules require explicit source remapping".into());
                }
                if rules.folders.iter().any(|p| {
                    p.to_string_lossy()
                        .contains([char::from(92), char::from(58)])
                }) {
                    return Err("Smart folders must use portable relative paths".into());
                }
                let settings = crate::show::Settings {
                    version: self.document_version,
                    playlists: vec![rules],
                    ..Default::default()
                };
                settings.validate()?;
            }
        }
        Ok(())
    }
    /// Receipt lookup MUST compare this digest; an operation ID alone is insufficient.
    pub fn request_digest(&self) -> Result<String, String> {
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(self).map_err(|e| e.to_string())?)
        ))
    }
}

/// An ambiguous receipt never authorizes automatic retry or acknowledgment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Receipt {
    Applied {
        request_digest: String,
        canonical_document: Value,
        canonical_revision: Value,
    },
    Uncertain {
        request_digest: String,
        reason: String,
    },
}

/// Internal phone source-membership documents stay in sync history, not user playlist menus.
/// The device that made a playlist. Only it may change or delete the
/// playlist. Playlists without an owner are server playlists.
pub const OWNER: &str = "_amp_owner";
pub const VISIBILITY: &str = "_amp_visibility";
pub const SHARE_GENERATION: &str = "_amp_share_generation";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistRead {
    Hidden,
    NameOnly,
    Full,
}

/// Access before applying a direct-link or owner-approved grant. The caller
/// supplies the verified device ID and current pairing status.
pub fn playlist_read(document: &Value, viewer: Option<&str>, paired: bool) -> PlaylistRead {
    if viewer.is_some() && viewer == owner(document) {
        return PlaylistRead::Full;
    }
    match document.get(VISIBILITY) {
        None => PlaylistRead::Full, // Preserve the existing read policy for legacy playlists.
        Some(value) => match (value.as_str(), paired) {
            (Some("public"), true) => PlaylistRead::Full,
            (Some("unlisted"), true) => PlaylistRead::NameOnly,
            _ => PlaylistRead::Hidden,
        },
    }
}

/// A legacy writer can omit the sharing setting while updating other fields,
/// and a writer that models only the song list (the Library engine) omits who
/// owns the playlist; a save never clears either.
pub(crate) fn retain_visibility(current: &Value, next: &mut Value) {
    use std::collections::HashMap;

    let retain = |old: &Value, next: &mut Value| {
        if let Some(fields) = next.as_object_mut() {
            for key in [
                VISIBILITY,
                SHARE_GENERATION,
                OWNER,
                "phone_sync",
                crate::playlist_names::FIELD,
            ] {
                if let Some(value) = old.get(key) {
                    fields.entry(key).or_insert_with(|| value.clone());
                }
            }
        }
    };
    retain(current, next);
    if let (Some(old), Some(updated)) = (
        current.get("playlists").and_then(Value::as_array),
        next.get_mut("playlists").and_then(Value::as_array_mut),
    ) {
        let old_by_id: HashMap<_, _> = old
            .iter()
            .filter_map(|playlist| Some((playlist.get("id")?.as_str()?, playlist)))
            .collect();
        for playlist in updated {
            if let Some(previous) = playlist["id"].as_str().and_then(|id| old_by_id.get(id)) {
                retain(previous, playlist);
            }
        }
    }
}
/// Marks a deleted playlist. The record stays so every device learns of the
/// delete and removes its own copy instead of putting it back.
pub const DELETED: &str = "_amp_deleted";
/// Deleted Smart Playlist rule IDs, kept in the Smart Playlist settings.
pub const DELETED_RULES: &str = "_amp_deleted_rules";

pub fn is_deleted(document: &Value) -> bool {
    document.get(DELETED).is_some()
}

pub fn owner(document: &Value) -> Option<&str> {
    document.get(OWNER).and_then(Value::as_str)
}

pub fn is_phone_source_document(document: &Value) -> bool {
    let Some(marker) = document.get("phone_sync") else {
        return false;
    };
    let owner = marker["owner"].as_str().unwrap_or("");
    let local = marker["local_id"].as_str().unwrap_or("");
    marker["version"].as_u64() == Some(1)
        && marker["kind"].as_str() == Some("source")
        && !owner.is_empty()
        && owner.len() <= 80
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !local.is_empty()
        && local.len() <= 256
        && !local.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn track(path: &str) -> Value {
        json!({"library_id":"library","relative_path":path,"track_key":format!("song_{:x}",Sha256::digest(path.as_bytes()))})
    }
    fn operation() -> Operation {
        Operation {
            protocol: 1,
            operation_id: "op-1".into(),
            device_id: "phone-1".into(),
            server_id: "server".into(),
            library_id: "library".into(),
            document_id: "normal_existing".into(),
            kind: Kind::Normal,
            document_version: 1,
            action: Action::Create,
            creation_visibility: None,
            base_revision: None,
            document: Some(
                json!({"version":1,"name":"Ordered","companion_available":true,"tracks":[track("missing/song.mp3"),track("another.flac"),track("missing/song.mp3")],"future_extension":{"preserve":true}}),
            ),
        }
    }
    #[test]
    fn creation_visibility_is_optional_and_changes_the_request_digest() {
        let mut op = operation();
        let legacy = serde_json::to_value(&op).unwrap();
        assert!(legacy.get("creation_visibility").is_none());
        let legacy_digest = op.request_digest().unwrap();

        op.creation_visibility = Some(Visibility::Private);
        assert!(op.validate("server", "library").is_ok());
        assert_ne!(op.request_digest().unwrap(), legacy_digest);

        op.action = Action::Update;
        op.base_revision = Some(json!({"revision": 1}));
        assert!(op.validate("server", "library").is_err());
        op.creation_visibility = None;
        assert!(op.validate("server", "library").is_ok());
    }

    #[test]
    fn older_saves_keep_visibility_by_stable_playlist_id() {
        let current = json!({"playlists":[
            {"id":"a", "_amp_visibility":"private"},
            {"id":"b", "_amp_visibility":"public"}
        ]});
        let mut next = json!({"playlists":[
            {"id":"b", "_amp_visibility":"unlisted"},
            {"id":"new"},
            {"id":"a", "name":"Edited"}
        ]});
        retain_visibility(&current, &mut next);
        assert_eq!(next["playlists"][0][VISIBILITY], "unlisted");
        assert!(next["playlists"][1].get(VISIBILITY).is_none());
        assert_eq!(next["playlists"][2][VISIBILITY], "private");
        assert_eq!(next["playlists"][2]["name"], "Edited");
    }

    #[test]
    fn sharing_checks_explicit_visibility_and_keeps_legacy_reads() {
        let mut document = json!({"_amp_owner": "owner", "name": "Road trip"});
        assert_eq!(playlist_read(&document, None, false), PlaylistRead::Full);
        for (visibility, paired_access) in [
            (json!("public"), PlaylistRead::Full),
            (json!("unlisted"), PlaylistRead::NameOnly),
            (json!("private"), PlaylistRead::Hidden),
            (json!("future"), PlaylistRead::Hidden),
            (Value::Null, PlaylistRead::Hidden),
        ] {
            document[VISIBILITY] = visibility;
            assert_eq!(
                playlist_read(&document, Some("owner"), true),
                PlaylistRead::Full
            );
            assert_eq!(playlist_read(&document, Some("other"), true), paired_access);
            assert_eq!(playlist_read(&document, None, false), PlaylistRead::Hidden);
        }
    }

    #[test]
    fn only_typed_source_helpers_are_hidden_from_user_menus() {
        let mut value = serde_json::json!({"name":"[Phone source] User playlist"});
        assert!(!is_phone_source_document(&value));
        value["phone_sync"] =
            serde_json::json!({"version":1,"kind":"playlist","owner":"owner","local_id":"id"});
        assert!(!is_phone_source_document(&value));
        value["phone_sync"]["kind"] = serde_json::json!("source");
        assert!(is_phone_source_document(&value));
        value["phone_sync"]["owner"] = serde_json::json!("http://untrusted");
        assert!(!is_phone_source_document(&value));
    }
    #[test]
    fn preserves_duplicates_unresolved_references_and_compatible_fields() {
        let op = operation();
        let before = op.document.clone();
        op.validate("server", "library").unwrap();
        let round: Operation = serde_json::from_slice(&serde_json::to_vec(&op).unwrap()).unwrap();
        assert_eq!(round.document, before);
        assert_eq!(
            round.document.unwrap()["tracks"].as_array().unwrap().len(),
            3
        );
    }

    #[test]
    fn registered_protocol_preserves_moved_ids_without_weakening_legacy_or_authority_checks() {
        use crate::song_registry::{Observation, Registry, legacy_id};
        let digest = format!("{:x}", Sha256::digest(b"audio"));
        let before = Registry::default()
            .reconcile(&[Observation {
                path: "old/song.mp3".into(),
                sha256: digest.clone(),
            }])
            .unwrap();
        let after = before
            .reconcile(&[Observation {
                path: "renamed.mp3".into(),
                sha256: digest,
            }])
            .unwrap();
        let reference = TrackRef {
            library_id: "library".into(),
            track_key: legacy_id("old/song.mp3"),
            relative_path: "renamed.mp3".into(),
        };
        assert!(reference.validate("library").is_err());
        reference.validate_registered("library", &after).unwrap();
        assert!(
            reference
                .validate_registered("other-library", &after)
                .is_err()
        );
        let mut forged = reference.clone();
        forged.relative_path = "somebody-elses.mp3".into();
        assert!(forged.validate_registered("library", &after).is_err());
        forged = reference.clone();
        forged.track_key = legacy_id("unknown.mp3");
        assert!(forged.validate_registered("library", &after).is_err());
        let offline = after.reconcile(&[]).unwrap();
        reference.validate_registered("library", &offline).unwrap();

        let mut op = operation();
        op.protocol = REGISTERED_PROTOCOL;
        op.document.as_mut().unwrap()["tracks"] = json!([reference, reference]);
        let document = op.document.clone();
        op.validate_registered("server", "library", &after).unwrap();
        assert_eq!(op.document, document);
        assert!(op.validate("server", "library").is_err());
        assert!(
            op.validate_registered("wrong-server", "library", &after)
                .is_err()
        );
        op.protocol = PROTOCOL;
        assert!(op.validate_registered("server", "library", &after).is_err());
    }
    #[test]
    fn rejects_wrong_authority_and_nonportable_or_forged_refs() {
        let mut op = operation();
        assert!(op.validate("other", "library").is_err());
        assert!(op.validate("server", "other").is_err());
        for path in [
            "../song.mp3",
            "/song.mp3",
            "C:/song.mp3",
            "content://song",
            "a\\song.mp3",
            "a//song.mp3",
        ] {
            op.document.as_mut().unwrap()["tracks"] = json!([track(path)]);
            assert!(op.validate("server", "library").is_err(), "{path}");
        }
        op.document.as_mut().unwrap()["tracks"] =
            json!([{"library_id":"library","relative_path":"ok.mp3","track_key":"song_wrong"}]);
        assert!(op.validate("server", "library").is_err());
    }
    #[test]
    fn replay_digest_binds_order_payload_and_authority() {
        let op = operation();
        let digest = op.request_digest().unwrap();
        let mut changed = op.clone();
        changed.document.as_mut().unwrap()["tracks"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert_ne!(digest, changed.request_digest().unwrap());
        changed = op.clone();
        changed.server_id = "other".into();
        assert_ne!(digest, changed.request_digest().unwrap());
        let receipt = Receipt::Uncertain {
            request_digest: digest,
            reason: "Publication acknowledgment interrupted".into(),
        };
        assert!(matches!(
            serde_json::from_value::<Receipt>(serde_json::to_value(receipt).unwrap()).unwrap(),
            Receipt::Uncertain { .. }
        ));
    }
    #[test]
    fn deletes_need_a_baseline_and_no_document() {
        let mut op = operation();
        op.action = Action::Delete;
        assert!(op.validate("server", "library").is_err(), "no baseline");
        op.base_revision = Some(json!({"revision":1}));
        assert!(
            op.validate("server", "library").is_err(),
            "delete needs no document"
        );
        op.document = None;
        op.validate("server", "library").unwrap();
        let mut op = operation();
        op.action = Action::Update;
        assert!(op.validate("server", "library").is_err());
        op.base_revision = Some(json!({"revision":1}));
        op.validate("server", "library").unwrap();
    }
    #[test]
    fn preserves_complete_smart_definitions_and_extensions() {
        let mut op = operation();
        op.kind = Kind::Smart;
        op.document_id = "smart_demo".into();
        let mut rules =
            serde_json::to_value(&crate::show::Settings::default().playlists[0]).unwrap();
        rules["companion_available"] = json!(true);
        rules["future_compatible"] = json!({"keep":[1,2]});
        op.document = Some(rules.clone());
        op.validate("server", "library").unwrap();
        assert_eq!(op.document, Some(rules));
        op.document.as_mut().unwrap()["source_library"] = json!("unrelated");
        assert!(op.validate("server", "library").is_err());
    }
    #[test]
    fn rejects_nonplaylist_operations_and_unknown_envelope_fields() {
        let mut raw = serde_json::to_value(operation()).unwrap();
        raw["metadata"] = json!({});
        assert!(serde_json::from_value::<Operation>(raw).is_err());
        let mut op = operation();
        op.document_version = 999;
        assert!(op.validate("server", "library").is_err());
        op.document_version = 1;
        op.document_id = "preparation_track".into();
        assert!(op.validate("server", "library").is_err());
    }
}
