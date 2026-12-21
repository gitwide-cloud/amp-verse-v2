use amp_api::{Envelope, Origin};
use amp_core::Core;
use std::{collections::HashSet, io, path::PathBuf, sync::Mutex};

#[derive(Clone, Copy)]
pub enum Host {
    Desktop,
    Server,
}

pub async fn start(host: Host) -> io::Result<Core> {
    let profile = std::env::var_os("AMP_TEST_PROFILE")
        .map(PathBuf::from)
        .or_else(|| {
            dirs::data_dir().map(|p| {
                p.join(if cfg!(target_os = "linux") {
                    "amp-verse-v2"
                } else {
                    "AMP Verse v2"
                })
            })
        })
        .ok_or_else(|| io::Error::other("Profile directory unavailable"))?;
    start_at(host, profile).await
}
pub async fn start_at(host: Host, profile: PathBuf) -> io::Result<Core> {
    #[cfg(any(not(any(feature = "full", feature = "server")), target_os = "android"))]
    let _ = host;
    #[cfg(any(feature = "server", feature = "full"))]
    amp_server_engine::apply_pending(&profile)
        .map_err(|_| io::Error::other("Could not restore profile"))?;
    let core = Core::new(profile)?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(amp_demo::Demo::default)
        .await
        .map_err(|_| io::Error::other("Demo engine failed to start"))?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(amp_library::LibraryEngine::default)
        .await
        .map_err(|_| io::Error::other("Library failed to start"))?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(amp_player::Player::default)
        .await
        .map_err(|_| io::Error::other("Player failed to start"))?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(amp_playlists::Playlists::default)
        .await
        .map_err(|_| io::Error::other("Playlists failed to start"))?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(|| amp_stems::Stems::new(!cfg!(any(feature = "server", feature = "full"))))
        .await
        .map_err(|_| io::Error::other("Stems failed to start"))?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(amp_podcasts::Podcasts::default)
        .await
        .map_err(|_| io::Error::other("Podcasts failed to start"))?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(|| amp_ui::Ui)
        .await
        .map_err(|_| io::Error::other("UI engine failed to start"))?;
    #[cfg(all(
        any(feature = "lite", feature = "full", feature = "server"),
        not(target_os = "android")
    ))]
    {
        core.install(amp_genius_quick::Quick::default)
            .await
            .map_err(|_| io::Error::other("Quick analysis failed to start"))?;
        core.install(amp_genius_deep::Deep::default)
            .await
            .map_err(|_| io::Error::other("Deep analysis failed to start"))?;
    }
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(move || {
        #[cfg(target_os = "android")]
        let role = amp_genius::Role::Phone;
        #[cfg(not(target_os = "android"))]
        let role = match host {
            Host::Desktop => amp_genius::Role::Desktop,
            Host::Server => amp_genius::Role::Server,
        };
        amp_genius::Genius::new(role)
    })
    .await
    .map_err(|_| io::Error::other("Genius failed to start"))?;
    #[cfg(any(feature = "full", feature = "server"))]
    {
        core.install(amp_cast::Cast::default)
            .await
            .map_err(|_| io::Error::other("cast failed to start"))?;
        #[cfg(not(target_os = "android"))]
        core.install(amp_discord::Discord::default)
            .await
            .map_err(|_| io::Error::other("discord failed to start"))?;
        core.install(amp_remote::Remote::default)
            .await
            .map_err(|_| io::Error::other("remote failed to start"))?;
        core.install(|| amp_lab::Filters)
            .await
            .map_err(|_| io::Error::other("Lab filters failed to start"))?;
        core.install(amp_lab::Lab::default)
            .await
            .map_err(|_| io::Error::other("lab failed to start"))?;
        core.install(|| {
            std::env::var_os("AMP_TRUSTED_PROVIDERS")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(amp_downloader::Downloader::trusted)
                .unwrap_or_default()
        })
        .await
        .map_err(|_| io::Error::other("downloader failed to start"))?;
        core.install(|| amp_dj::Dj::with_filters("lab", amp_lab::deck_filters))
            .await
            .map_err(|_| io::Error::other("DJ failed to start"))?;
        core.install(amp_dj_ai::DjAi::default)
            .await
            .map_err(|_| io::Error::other("Automatic DJ failed to start"))?;
    }
    #[cfg(any(feature = "server", feature = "full"))]
    core.install(move || amp_server_engine::Server::new(matches!(host, Host::Server)))
        .await
        .map_err(|_| io::Error::other("Server engine failed to start"))?;
    Ok(core)
}

#[derive(Default)]
pub struct Topics(Mutex<HashSet<String>>);

impl Topics {
    pub fn accepts(&self, topic: &str) -> bool {
        self.0.lock().unwrap().iter().any(|pattern| {
            pattern == topic
                || pattern
                    .strip_suffix(".*")
                    .is_some_and(|id| topic.strip_prefix(id).is_some_and(|s| s.starts_with('.')))
        })
    }

    pub fn receive(&self, message: Envelope) -> Result<Option<amp_api::Request>, &'static str> {
        match message {
            Envelope::Request(req) => Ok(Some(req)),
            Envelope::Subscribe { topics } => {
                let mut current = self.0.lock().unwrap();
                if current.len() + topics.len() > 512 || topics.iter().any(|t| t.len() > 128) {
                    return Err("Too many topics or topic name too long");
                }
                current.extend(topics);
                Ok(None)
            }
            Envelope::Unsubscribe { topics } => {
                let mut current = self.0.lock().unwrap();
                for topic in topics {
                    current.remove(&topic);
                }
                Ok(None)
            }
            _ => Err("Unexpected client envelope"),
        }
    }
}

pub async fn local_request(core: &Core, req: amp_api::Request) -> Envelope {
    Envelope::Reply(core.request(req, Origin::LocalUi).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscriptions_are_per_connection() {
        let topics = Topics::default();
        topics
            .receive(Envelope::Subscribe {
                topics: vec!["demo.*".into(), "core.engines".into()],
            })
            .unwrap();
        assert!(topics.accepts("demo.clock"));
        assert!(!topics.accepts("demox.clock"));
        assert!(!Topics::default().accepts("demo.clock"));
        topics
            .receive(Envelope::Unsubscribe {
                topics: vec!["demo.*".into()],
            })
            .unwrap();
        assert!(!topics.accepts("demo.clock"));
        assert!(topics.accepts("core.engines"));
    }
}

#[cfg(all(test, any(feature = "full", feature = "server", feature = "lite")))]
#[tokio::test]
async fn build_manifest_and_private_calls() {
    use amp_api::{ErrorCode, Outcome, Request};
    let dir = tempfile::tempdir().unwrap();
    let core = start_at(Host::Server, dir.path().into()).await.unwrap();
    let call = |engine: &str, method: &str| {
        core.request(
            Request {
                id: 1,
                engine: engine.parse().unwrap(),
                method: method.into(),
                params: serde_json::json!({}),
                origin: Origin::LocalUi,
            },
            Origin::LocalUi,
        )
    };
    let Outcome::Ok(rows) = call("core", "manifest").await.outcome else {
        panic!("missing manifest")
    };
    let full = cfg!(any(feature = "full", feature = "server"));
    let local = !cfg!(target_os = "android");
    for (id, expected) in [
        ("stems", true),
        ("server", full),
        ("dj", full),
        ("dj.ai", full),
        ("genius", true),
        ("cast", full),
        ("remote", full),
        ("lab", full),
        ("lab.filters", full),
        ("downloader", full),
        ("discord", full && local),
        ("quick", local),
        ("deep", local),
    ] {
        assert_eq!(
            rows.as_array()
                .unwrap()
                .iter()
                .any(|v| v["id"] == id && v["state"] == "running"),
            expected,
            "{id}"
        );
    }
    if full {
        assert!(
            matches!(call("lab.filters","list").await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
        assert!(
            matches!(call("dj","filters").await.outcome,Outcome::Ok(v) if v.as_array().unwrap().contains(&serde_json::json!("set_auto_tune")))
        );
        for (id, method) in [("dj", "state"), ("dj.ai", "plan"), ("genius", "queue")] {
            assert!(
                matches!(call(id, method).await.outcome, Outcome::Ok(_)),
                "{id}"
            );
        }
        assert!(
            matches!(call("dj","transition").await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
    }
    if local {
        for (id, m) in [("quick", "scan"), ("deep", "analyze")] {
            assert!(
                matches!(call(id,m).await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
            );
        }
    }
    core.stop().await;
}
