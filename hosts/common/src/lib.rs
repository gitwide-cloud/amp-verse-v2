use amp_api::{Envelope, Origin};
use amp_core::Core;
use std::{collections::HashSet, io, path::PathBuf, sync::Mutex};

pub async fn start() -> io::Result<Core> {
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
    core.install(amp_podcasts::Podcasts::default)
        .await
        .map_err(|_| io::Error::other("Podcasts failed to start"))?;
    #[cfg(any(feature = "lite", feature = "full", feature = "server"))]
    core.install(|| amp_ui::Ui)
        .await
        .map_err(|_| io::Error::other("UI engine failed to start"))?;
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
