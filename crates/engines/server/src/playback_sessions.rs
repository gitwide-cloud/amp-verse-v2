//! Ephemeral same-profile playback. No command channel: only a matching opted-in
//! source can consume a one-shot pause when it next reports that track.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(30);
const MAX: usize = 32;

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Track {
    id: String,
    title: String,
    artist: String,
    seconds: f64,
    playing: bool,
    #[serde(default)]
    can_transfer: bool,
}
struct Entry {
    track: Track,
    owner: String,
    seen: Instant,
    pause_by: Option<String>,
}
#[derive(Default)]
pub(super) struct Sessions(BTreeMap<String, Entry>);

pub(super) fn valid_id(id: &str) -> bool {
    !matches!(id, "" | "." | "..")
        && id.len() <= 512
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
}

struct Update<'a> {
    current: Option<Track>,
    transfer: Option<(&'a str, &'a str)>,
}

fn request(p: &Value) -> Result<Update<'_>> {
    if !p.as_object().is_some_and(|o| {
        o.keys()
            .all(|k| matches!(k.as_str(), "current" | "transfer"))
    }) {
        return Err(bad());
    }
    let current: Option<Track> = parse(p["current"].clone())?;
    if let Some(t) = &current
        && (!valid_id(&t.id)
            || !(0.0..=604800.0).contains(&t.seconds)
            || [&t.artist, &t.title]
                .iter()
                .any(|v| v.len() > 512 || v.chars().any(char::is_control)))
    {
        return Err(bad());
    }
    let transfer = if let Some(t) = p.get("transfer") {
        if t.as_object().is_none_or(|o| o.len() != 2) {
            return Err(bad());
        }
        Some((
            t["device"]
                .as_str()
                .filter(|s| valid_id(s))
                .ok_or_else(bad)?,
            t["id"].as_str().filter(|s| valid_id(s)).ok_or_else(bad)?,
        ))
    } else {
        None
    };
    Ok(Update { current, transfer })
}

fn enabled(ctx: &Ctx) -> bool {
    ctx.data_dir()
        .parent()
        .is_some_and(|d| d.join("remote/remote.phc").is_file())
}

impl Server {
    pub(super) async fn playback_sessions(&mut self, ctx: &Ctx, mut p: Value) -> Result<Value> {
        if let Some(t) = p.get_mut("current").filter(|t| t.is_object()) {
            t["canTransfer"] = json!(t["canTransfer"] == true && enabled(ctx));
        }
        if self.host {
            return self.relay_sessions(ctx, "host", p, true).await;
        }
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        let prefix = format!("server:{:x}:", Sha256::digest(peer.certificate.as_bytes()));
        for key in ["current", "transfer"] {
            if let Some(row) = p.get_mut(key).filter(|v| !v.is_null()) {
                let id = row["id"]
                    .as_str()
                    .and_then(|s| s.strip_prefix(&prefix))
                    .ok_or_else(bad)?;
                row["id"] = json!(id);
            }
        }
        request(&p)?;
        let mut response = self.send(ctx, "playback_sessions", p).await?;
        for row in response["sessions"].as_array_mut().ok_or_else(failed)? {
            let id = row["id"]
                .as_str()
                .filter(|s| valid_id(s))
                .ok_or_else(failed)?;
            row["id"] = json!(format!("{prefix}{id}"));
        }
        if let Some(id) = response["pause"]
            .as_str()
            .filter(|s| valid_id(s) && enabled(ctx))
        {
            response["pause"] = json!(format!("{prefix}{id}"));
        } else if let Some(o) = response.as_object_mut() {
            o.remove("pause");
        }
        response["host"] = json!(false);
        Ok(response)
    }

    async fn linked(&self, ctx: &Ctx, device: &str) -> Result<Value> {
        if device != "host"
            && !self
                .auth
                .as_ref()
                .ok_or_else(denied)?
                .controller_media(device)?
        {
            return Err(denied());
        }
        let who = profile_identity(ctx, device, &Value::Null).await?;
        if who["profile"].as_str().is_none_or(str::is_empty) || !who["limits"].is_object() {
            return Err(denied());
        }
        Ok(who)
    }

    pub(super) async fn relay_sessions(
        &mut self,
        ctx: &Ctx,
        device: &str,
        p: Value,
        local: bool,
    ) -> Result<Value> {
        let Update { current, transfer } = request(&p)?;
        if transfer.is_some() && !local {
            return Err(denied());
        }
        let identity = self.linked(ctx, device).await?;
        let owner = identity["profile"].as_str().ok_or_else(denied)?;
        self.playback.0.retain(|_, e| e.seen.elapsed() < TTL);
        let mut rows = vec![];
        let mut ids = vec![];
        for (other, e) in &self.playback.0 {
            if other == device
                || e.owner != owner
                || !self
                    .linked(ctx, other)
                    .await
                    .is_ok_and(|v| v["profile"] == owner)
            {
                continue;
            }
            let name = if other == "host" {
                discovery::name(ctx)
            } else {
                self.auth.as_ref().ok_or_else(denied)?.device_name(other)?
            };
            let mut row = json!(e.track);
            row["device"] = json!(other);
            row["name"] = json!(name);
            row["canTransfer"] = json!(
                local
                    && e.track.can_transfer
                    && e.track.playing
                    && (other != "host" || enabled(ctx))
            );
            if e.track.playing {
                row["seconds"] = json!(e.track.seconds + e.seen.elapsed().as_secs_f64());
            }
            rows.push(row);
            ids.push(e.track.id.as_str());
        }
        if let Some(t) = &current {
            ids.push(t.id.as_str());
        }
        if !ids.is_empty() {
            let visible = ok(ctx
                .ask(
                    "library",
                    "has_songs",
                    json!({"ids":ids,"_limits":identity["limits"]}),
                )
                .await)?;
            let flags = visible
                .as_array()
                .filter(|a| a.len() == ids.len())
                .ok_or_else(denied)?;
            if current.is_some() && flags.last() != Some(&Value::Bool(true)) {
                return Err(denied());
            }
            rows = rows
                .into_iter()
                .zip(flags)
                .filter_map(|(row, show)| (show == true).then_some(row))
                .collect();
        }
        if current.is_some()
            && self.playback.0.len() >= MAX
            && !self.playback.0.contains_key(device)
        {
            return Err(failed());
        }
        if let Some((target, id)) = transfer {
            if !rows
                .iter()
                .any(|r| r["device"] == target && r["id"] == id && r["canTransfer"] == true)
            {
                return Err(denied());
            }
            self.playback.0.get_mut(target).ok_or_else(denied)?.pause_by = Some(device.into());
        }
        let mut result = json!({"sessions":rows,"host":device=="host"});
        if let Some(mut track) = current {
            track.can_transfer &= local && (device != "host" || enabled(ctx));
            if track.can_transfer
                && track.playing
                && let Some(old) = self.playback.0.get(device)
                && old.owner == owner
                && old.track.id == track.id
                && let Some(by) = &old.pause_by
                && self
                    .linked(ctx, by)
                    .await
                    .is_ok_and(|v| v["profile"] == owner)
            {
                result["pause"] = json!(track.id);
                track.playing = false;
            }
            self.playback.0.insert(
                device.into(),
                Entry {
                    track,
                    owner: owner.into(),
                    seen: Instant::now(),
                    pause_by: None,
                },
            );
        } else if p.get("current").is_some() {
            self.playback.0.remove(device);
        }
        Ok(result)
    }
}

#[cfg(test)]
#[tokio::test]
async fn only_live_same_profile_visible_sessions_can_transfer_with_source_consent() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("server".parse().unwrap(), dir.path().join("server"));
    std::fs::create_dir_all(ctx.data_dir()).unwrap();
    let mut server = Server::new(true);
    server.auth = Some(auth::Auth::open(&ctx.data_dir()).unwrap());
    let key = auth::device_key().unwrap();
    let device = server
        .registry()
        .unwrap()
        .register(
            &STANDARD.encode(key.verifying_key().to_bytes()),
            Some("Phone"),
            now(),
        )
        .unwrap();
    let incoming = |can| {
        auth::sign(
            &key,
            &device,
            "playback_sessions",
            json!({"current":{"id":"song","title":"Song","artist":"A","seconds":17.0,"playing":true,"canTransfer":can}}),
            now(),
        )
    };
    let addr = "127.0.0.1:18791".parse().unwrap();
    let profile = |name: &str, visible: bool| {
        core.replies.lock().unwrap().extend([
            (
                "remote.profile_dispatch".into(),
                Outcome::Ok(json!({"profile":name,"limits":{}})),
            ),
            ("library.has_songs".into(), Outcome::Ok(json!([visible]))),
        ]);
    };
    let transfer = || json!({"transfer":{"device":device,"id":"song"}});
    profile("dad", true);
    server.incoming(&ctx, addr, &incoming(false)).await.unwrap();
    let joined = server.playback_sessions(&ctx, json!({})).await.unwrap();
    assert_eq!(joined["sessions"][0]["name"], "Phone");
    assert_eq!(joined["sessions"][0]["canTransfer"], false);
    assert!(server.playback_sessions(&ctx, transfer()).await.is_err());
    server.incoming(&ctx, addr, &incoming(true)).await.unwrap();
    profile("child", true);
    assert!(server.playback_sessions(&ctx, transfer()).await.is_err());
    assert_eq!(
        server.playback_sessions(&ctx, json!({})).await.unwrap()["sessions"],
        json!([])
    );
    profile("dad", false);
    assert!(server.playback_sessions(&ctx, transfer()).await.is_err());
    profile("dad", true);
    assert!(
        server
            .relay_sessions(&ctx, "host", transfer(), false)
            .await
            .is_err()
    );
    server.playback_sessions(&ctx, transfer()).await.unwrap();
    assert!(
        server
            .incoming(&ctx, addr, &incoming(false))
            .await
            .unwrap()
            .get("pause")
            .is_none()
    );
    server.incoming(&ctx, addr, &incoming(true)).await.unwrap();
    server.playback_sessions(&ctx, transfer()).await.unwrap();
    assert_eq!(
        server.incoming(&ctx, addr, &incoming(true)).await.unwrap()["pause"],
        "song"
    );
    assert!(
        server
            .incoming(&ctx, addr, &incoming(true))
            .await
            .unwrap()
            .get("pause")
            .is_none()
    );
    server.playback.0.get_mut(&device).unwrap().seen -= TTL;
    assert!(server.playback_sessions(&ctx, transfer()).await.is_err());
    server
        .registry()
        .unwrap()
        .set_controller_media(&device, false)
        .unwrap();
    assert!(server.incoming(&ctx, addr, &incoming(true)).await.is_err());
    assert!(request(&json!({"as_profile":"dad"})).is_err());
    assert!(request(&json!({"transfer":{"device":"host","id":"server:wrong:local"}})).is_err());
}
