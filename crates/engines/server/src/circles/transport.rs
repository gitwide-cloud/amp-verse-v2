//! Host-only repository boundary. Never accept a signing key or public-key pin
//! from a client request. Pin member identities independently of mutable git data.
pub mod connector;
pub mod github;
use super::{
    Ctx, MAX_TRACKS, Result, Song, Value, bad, denied, get, label, open, projection, rows,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

const MAX_DOCUMENT: usize = 512 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Playlist {
    id: String,
    name: String,
    updated: u64,
    songs: Vec<Song>,
    visibility: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    playlist: Playlist,
    signature: String,
}

fn identifier(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn path(member: &str, id: &str) -> Result<String> {
    if !identifier(member) || !identifier(id) {
        return Err(bad());
    }
    Ok(format!("members/{member}/playlists/{id}.json"))
}

fn message(circle: &str, member: &str, p: &Playlist) -> Result<Vec<u8>> {
    if !identifier(circle)
        || !label(&p.name)
        || p.visibility != "public"
        || p.updated == 0
        || p.songs.is_empty()
        || p.songs.len() > MAX_TRACKS
        || !p.songs.iter().all(Song::valid)
    {
        return Err(bad());
    }
    serde_json::to_vec(&(
        "ampverse-circle-playlist-v1",
        circle,
        path(member, &p.id)?,
        p,
    ))
    .map_err(|_| bad())
}

/// Complete desired contents of this member's playlists folder.
/// Only reconcile this prefix and only after a successful full read.
pub struct Snapshot {
    pub member: String,
    pub files: Vec<(String, Vec<u8>)>,
}

fn encode(circle: &str, member: &str, p: Playlist, key: &SigningKey) -> Result<(String, Vec<u8>)> {
    let name = path(member, &p.id)?;
    let signature = STANDARD.encode(key.sign(&message(circle, member, &p)?).to_bytes());
    let bytes = serde_json::to_vec(&Signed {
        playlist: p,
        signature,
    })
    .map_err(|_| bad())?;
    if bytes.len() > MAX_DOCUMENT {
        return Err(bad());
    }
    Ok((name, bytes))
}

/// Called only by the Circles actor with its own context. Recheck list and song
/// visibility for each publication, including retries after a ref race.
pub async fn snapshot(ctx: &Ctx, circle: &str, key: &SigningKey) -> Result<Snapshot> {
    let db = open(ctx)?;
    let info = get(&db, circle)?;
    let member = info["members"][0]["id"]
        .as_str()
        .filter(|s| identifier(s))
        .ok_or_else(bad)?
        .to_owned();
    let mut files = Vec::new();
    if info["share"]["lists"] == true {
        for (item, playlist, at) in rows(&db, circle)? {
            let data = match projection(ctx, &playlist, &item, at).await {
                Ok(v) => v,
                Err(e) if e.code == amp_engine_sdk::ErrorCode::NotFound => continue,
                Err(e) => return Err(e),
            };
            files.push(encode(
                circle,
                &member,
                serde_json::from_value(data).map_err(|_| bad())?,
                key,
            )?);
        }
    }
    Ok(Snapshot { member, files })
}

/// Validate before caching. The caller supplies the already enrolled member's
/// pinned key. A blob never provides its own authority.
pub fn verify(
    circle: &str,
    member: &str,
    name: &str,
    bytes: &[u8],
    pin: &VerifyingKey,
) -> Result<Value> {
    if bytes.len() > MAX_DOCUMENT {
        return Err(bad());
    }
    let doc: Signed = serde_json::from_slice(bytes).map_err(|_| bad())?;
    if path(member, &doc.playlist.id)? != name {
        return Err(denied());
    }
    let sig = Signature::from_slice(&STANDARD.decode(doc.signature).map_err(|_| bad())?)
        .map_err(|_| bad())?;
    pin.verify_strict(&message(circle, member, &doc.playlist)?, &sig)
        .map_err(|_| denied())?;
    serde_json::to_value(doc.playlist).map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const GROUP: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const MEMBER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const ITEM: &str = "cccccccccccccccccccccccccccccccc";

    fn fixture() -> Value {
        json!({"id":ITEM,"name":"Fixture","updated":1000,"visibility":"public",
          "songs":[{"audio_hash":"0123456789abcdef","duration_ms":1000,"artist":"Example","title":"Tone"}]})
    }

    #[test]
    fn repository_round_trip_is_bound_to_circle_member_path_and_pin() {
        let key = SigningKey::from_bytes(&[1; 32]);
        let pin = key.verifying_key();
        let (name, bytes) = encode(
            GROUP,
            MEMBER,
            serde_json::from_value(fixture()).unwrap(),
            &key,
        )
        .unwrap();
        assert_eq!(
            verify(GROUP, MEMBER, &name, &bytes, &pin).unwrap(),
            fixture()
        );
        assert!(verify(ITEM, MEMBER, &name, &bytes, &pin).is_err());
        assert!(verify(GROUP, ITEM, &path(ITEM, ITEM).unwrap(), &bytes, &pin).is_err());
        assert!(verify(GROUP, MEMBER, &path(MEMBER, GROUP).unwrap(), &bytes, &pin).is_err());
        assert!(
            verify(
                GROUP,
                MEMBER,
                &name,
                &bytes,
                &SigningKey::from_bytes(&[2; 32]).verifying_key()
            )
            .is_err()
        );
        let mut doc: Value = serde_json::from_slice(&bytes).unwrap();
        doc["playlist"]["name"] = json!("Altered");
        assert!(
            verify(
                GROUP,
                MEMBER,
                &name,
                &serde_json::to_vec(&doc).unwrap(),
                &pin
            )
            .is_err()
        );
        assert!(verify(GROUP, MEMBER, &name, &vec![0; MAX_DOCUMENT + 1], &pin).is_err());
    }

    #[test]
    fn repository_refuses_media_paths_and_non_public_lists() {
        for visibility in ["private", "unlisted"] {
            let mut data = fixture();
            data["visibility"] = json!(visibility);
            assert!(message(GROUP, MEMBER, &serde_json::from_value(data).unwrap()).is_err());
        }
        for k in ["audio", "path", "media", "url", "token"] {
            let mut data = fixture();
            data["songs"][0][k] = json!("hidden");
            assert!(serde_json::from_value::<Playlist>(data).is_err());
        }
        assert!(path("../other", ITEM).is_err());
    }
}
