pub mod delivery;
#[cfg(any(feature = "mobile", test))]
pub mod lab_import;
#[cfg(not(target_os = "android"))]
pub mod setup;
use amp_api::{Envelope, Origin};
use amp_core::Core;
#[cfg(feature = "lite")]
pub use amp_library::set_scan_logger;
use std::{collections::HashSet, io, path::PathBuf, sync::Mutex};

#[derive(Clone, Copy)]
pub enum Host {
    Desktop,
    Server,
}

impl Host {
    fn profile_name(self) -> &'static str {
        match (self, cfg!(target_os = "linux")) {
            (Self::Desktop, true) => "amp-verse-v2",
            (Self::Desktop, false) => "AMP Verse v2",
            (Self::Server, true) => "amp-verse-v2-server",
            (Self::Server, false) => "AMP Verse v2 Server",
        }
    }
}

#[cfg(any(feature = "server", feature = "desktop-host"))]
pub use amp_server_engine::launcher;

#[cfg(any(feature = "server", feature = "mobile"))]
pub use amp_server_engine::web_view::{close as close_server_view, open as open_server_view};

pub fn profile(host: Host) -> io::Result<PathBuf> {
    std::env::var_os("AMP_TEST_PROFILE")
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|root| root.join(host.profile_name())))
        .ok_or_else(|| io::Error::other("Profile directory unavailable"))
}
pub async fn start(host: Host) -> io::Result<Core> {
    start_at(host, profile(host)?).await
}

#[test]
fn server_and_desktop_use_separate_sibling_profiles() {
    let root = tempfile::tempdir().unwrap();
    let desktop = root.path().join(Host::Desktop.profile_name());
    let server = root.path().join(Host::Server.profile_name());
    assert_eq!(
        desktop,
        root.path().join(if cfg!(target_os = "linux") {
            "amp-verse-v2"
        } else {
            "AMP Verse v2"
        })
    );
    assert_eq!(server.parent(), desktop.parent());
    for (dir, value) in [(&desktop, "desktop"), (&server, "server")] {
        std::fs::create_dir(dir).unwrap();
        std::fs::write(dir.join("settings.json"), value).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(desktop.join("settings.json")).unwrap(),
        "desktop"
    );
    assert_eq!(
        std::fs::read_to_string(server.join("settings.json")).unwrap(),
        "server"
    );
}

pub async fn start_at(host: Host, profile: PathBuf) -> io::Result<Core> {
    start_inner(host, profile, None).await
}
#[cfg(all(feature = "desktop-host", not(target_os = "android")))]
pub async fn start_desktop(version: &'static str) -> io::Result<Core> {
    start_inner(Host::Desktop, profile(Host::Desktop)?, Some(version)).await
}
async fn start_inner(
    host: Host,
    profile: PathBuf,
    desktop_version: Option<&'static str>,
) -> io::Result<Core> {
    #[cfg(target_os = "android")]
    let _ = desktop_version;
    #[cfg(any(not(feature = "server"), target_os = "android"))]
    let _ = host;
    #[cfg(feature = "server")]
    amp_server_engine::apply_pending(&profile)
        .map_err(|_| io::Error::other("Could not restore profile"))?;
    let edition = if cfg!(any(feature = "full", feature = "mobile-full")) {
        amp_api::Edition::Full
    } else if cfg!(feature = "server") {
        amp_api::Edition::Server
    } else {
        amp_api::Edition::Lite
    };
    let core = Core::with_host(
        profile.clone(),
        edition.clone(),
        matches!(host, Host::Server),
    )?;
    #[cfg(feature = "lite")]
    core.install(amp_demo::Demo::default)
        .await
        .map_err(|_| io::Error::other("Demo engine failed to start"))?;
    #[cfg(feature = "lite")]
    let events = core.subscribe();
    #[cfg(feature = "lite")]
    core.install(move || amp_library::LibraryEngine::with_events(events.resubscribe()))
        .await
        .map_err(|_| io::Error::other("Library failed to start"))?;
    #[cfg(feature = "lite")]
    core.install(amp_player::Player::default)
        .await
        .map_err(|_| io::Error::other("Player failed to start"))?;
    #[cfg(feature = "lite")]
    core.install(amp_playlists::Playlists::default)
        .await
        .map_err(|_| io::Error::other("Playlists failed to start"))?;
    #[cfg(feature = "lite")]
    core.install(|| amp_stems::Stems)
        .await
        .map_err(|_| io::Error::other("Stems failed to start"))?;
    #[cfg(feature = "podcasts")]
    core.install(amp_podcasts::Podcasts::default)
        .await
        .map_err(|_| io::Error::other("Podcasts failed to start"))?;
    #[cfg(feature = "lite")]
    core.install(amp_skins::Skins::default)
        .await
        .map_err(|_| io::Error::other("Skins engine failed to start"))?;
    #[cfg(feature = "lite")]
    core.install(|| amp_ui::Ui)
        .await
        .map_err(|_| io::Error::other("UI engine failed to start"))?;
    #[cfg(all(feature = "lite", not(target_os = "android")))]
    {
        core.install(amp_genius_quick::Quick::default)
            .await
            .map_err(|_| io::Error::other("Quick analysis failed to start"))?;
        core.install(amp_genius_deep::Deep::default)
            .await
            .map_err(|_| io::Error::other("Deep analysis failed to start"))?;
    }
    #[cfg(feature = "lite")]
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
    #[cfg(feature = "cast")]
    core.install(amp_cast::Cast::default)
        .await
        .map_err(|_| io::Error::other("cast failed to start"))?;
    #[cfg(all(not(target_os = "android"), any(feature = "remote", feature = "cast")))]
    core.install(amp_discord::Discord::default)
        .await
        .map_err(|_| io::Error::other("discord failed to start"))?;
    #[cfg(feature = "remote")]
    core.install(amp_remote::Remote::default)
        .await
        .map_err(|_| io::Error::other("remote failed to start"))?;
    #[cfg(feature = "lab")]
    {
        core.install(|| amp_lab::Filters)
            .await
            .map_err(|_| io::Error::other("Lab filters failed to start"))?;
        core.install(amp_lab::Lab::default)
            .await
            .map_err(|_| io::Error::other("lab failed to start"))?;
    }
    #[cfg(feature = "downloader")]
    core.install(|| {
        std::env::var_os("AMP_TRUSTED_PROVIDERS")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(amp_downloader::Downloader::trusted)
            .unwrap_or_default()
    })
    .await
    .map_err(|_| io::Error::other("downloader failed to start"))?;
    #[cfg(feature = "dj")]
    {
        #[cfg(feature = "lab")]
        let make_dj = || amp_dj::Dj::with_filters("lab", amp_lab::deck_filters);
        #[cfg(not(feature = "lab"))]
        let make_dj = amp_dj::Dj::default;
        core.install(make_dj)
            .await
            .map_err(|_| io::Error::other("DJ failed to start"))?;
        core.install(amp_dj_ai::DjAi::default)
            .await
            .map_err(|_| io::Error::other("Automatic DJ failed to start"))?;
    }
    #[cfg(any(feature = "server", feature = "mobile", feature = "desktop-host"))]
    let clients = core.clone();
    #[cfg(any(feature = "server", feature = "mobile", feature = "desktop-host"))]
    core.install(move || {
        if desktop_version.is_some() && matches!(host, Host::Desktop) {
            if cfg!(feature = "remote") {
                return amp_server_engine::Server::desktop();
            }
            let clients = clients.clone();
            let remote = "remote".parse().unwrap();
            amp_server_engine::Server::lite_desktop(move || {
                clients
                    .engine_status(&remote)
                    .is_some_and(|(_, state)| state == "running")
            })
        } else {
            amp_server_engine::Server::new(matches!(host, Host::Server))
        }
    })
    .await
    .map_err(|_| io::Error::other("Server engine failed to start"))?;
    #[cfg(all(
        not(target_os = "android"),
        any(feature = "server", feature = "desktop-host")
    ))]
    if matches!(host, Host::Server) || desktop_version.is_some() {
        core.install(amp_icq::Icq::default)
            .await
            .map_err(|_| io::Error::other("ICQ failed to start"))?;
        core.install(|| amp_server_engine::circles::Circles)
            .await
            .map_err(|_| io::Error::other("Circles failed to start"))?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let router = core.clone();
        core.install(move || {
            amp_addons::manager::Manager::new(router.clone(), profile.clone(), edition.clone())
                .desktop_server(desktop_version)
        })
        .await
        .map_err(|_| io::Error::other("Add-on manager failed to start"))?;
    }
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

/// Secondary player windows only need transport, metadata, and their Likes playlist.
pub fn player_window_request(engine: &str, method: &str) -> bool {
    matches!(
        (engine, method),
        (
            "player",
            "state"
                | "position"
                | "queue"
                | "settings"
                | "play"
                | "pause"
                | "next"
                | "previous"
                | "seek"
                | "set_volume"
                | "set_repeat"
                | "set_shuffle"
        ) | (
            "library",
            "song" | "artwork" | "songs_by_ids" | "likes" | "set_like"
        ) | ("playlists", "list" | "get" | "create" | "add" | "remove")
    )
}

pub async fn local_request(core: &Core, req: amp_api::Request) -> Envelope {
    Envelope::Reply(core.request(req, Origin::LocalUi).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secondary_player_windows_cannot_manage_hosts_or_open_files() {
        assert!(player_window_request("player", "play"));
        assert!(player_window_request("library", "artwork"));
        for (engine, method) in [
            ("server", "set_role"),
            ("addons", "install"),
            ("player", "play_file"),
            ("library", "add_folder"),
            ("playlists", "delete"),
        ] {
            assert!(!player_window_request(engine, method));
        }
    }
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

#[cfg(all(test, any(feature = "server", feature = "lite")))]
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
    let hosting = cfg!(feature = "server");
    let client = hosting || cfg!(any(feature = "mobile", feature = "desktop-host"));
    let local = !cfg!(target_os = "android");
    for (id, expected) in [
        ("stems", true),
        ("addons", local),
        ("server", client),
        ("podcasts", cfg!(feature = "podcasts")),
        ("dj", cfg!(feature = "dj")),
        ("dj.ai", cfg!(feature = "dj")),
        ("genius", true),
        ("cast", cfg!(feature = "cast")),
        ("remote", cfg!(feature = "remote")),
        ("lab", cfg!(feature = "lab")),
        ("lab.filters", cfg!(feature = "lab")),
        ("downloader", cfg!(feature = "downloader")),
        (
            "discord",
            cfg!(any(feature = "cast", feature = "remote")) && local,
        ),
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
    if local {
        assert_eq!(
            call("addons", "list").await.outcome,
            Outcome::Ok(serde_json::json!([]))
        );
    }
    if cfg!(feature = "lab") {
        assert!(
            matches!(call("lab.filters","list").await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
        assert!(matches!(
            call("lab", "projects").await.outcome,
            Outcome::Ok(_)
        ));
    }
    if cfg!(feature = "dj") {
        let Outcome::Ok(filters) = call("dj", "filters").await.outcome else {
            panic!("DJ filters unavailable")
        };
        let filters = filters.as_array().unwrap();
        assert!(filters.contains(&serde_json::json!("set_echo")));
        assert_eq!(
            filters.contains(&serde_json::json!("set_auto_tune")),
            cfg!(feature = "lab")
        );
        for (id, method) in [("dj", "state"), ("dj.ai", "plan")] {
            assert!(
                matches!(call(id, method).await.outcome, Outcome::Ok(_)),
                "{id}"
            );
        }
        assert!(
            matches!(call("dj","transition").await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
    }
    let Outcome::Ok(modules) = call("core", "modules").await.outcome else {
        panic!("missing modules")
    };
    let modules = modules.as_array().unwrap();
    let expected = if cfg!(any(feature = "full", feature = "mobile-full")) {
        "full"
    } else if hosting {
        "server"
    } else {
        "lite"
    };
    assert!(modules.iter().all(|m| m["edition"] == expected));
    if hosting {
        for id in ["cast", "remote"] {
            assert!(
                modules
                    .iter()
                    .any(|m| m["id"] == id && m["kind"] == "built_in")
            );
        }
    }
    assert_eq!(modules[0]["id"], "music");
    assert_eq!(modules[1]["id"], "library");
    assert_eq!(modules.last().unwrap()["id"], "settings");
    assert_eq!(
        modules.iter().any(|m| m["id"] == "dj"),
        cfg!(feature = "dj")
    );
    let engines = modules[1]["engines"].as_array().unwrap();
    for id in ["library", "playlists"] {
        assert!(engines.iter().any(|e| e == id));
    }
    assert!(engines.iter().any(|e| e == "genius"));
    {
        assert!(matches!(
            call("genius", "queue").await.outcome,
            Outcome::Ok(_)
        ));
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

#[cfg(all(feature = "mobile", target_os = "android"))]
pub use amp_server_engine::{pair_intent, register_auto_vault, register_vault};

#[cfg(all(feature = "cast", target_os = "android"))]
pub use amp_cast::register_cast_discovery;
