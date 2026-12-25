use serde::Serialize;

pub const TRUST_NOTICE: &str = "An add-on is a program that runs on your computer with your account. These permissions limit what it can ask AMP Verse to do. They don't limit what the program itself can do on your computer. Install add-ons only from people you trust.";

#[derive(Serialize, Debug)]
pub struct Permission {
    pub name: &'static str,
    pub allows: &'static str,
    pub label: &'static str,
}

pub(crate) const TRANSCRIPT: &str = "podcasts.transcript";

pub const PERMISSIONS: &[Permission] = &[
    Permission {
        name: "bookshelf.create",
        allows: "Official Lab only, register locally made audiobooks with aligned text",
        label: "Add audiobooks you make to Bookshelf",
    },
    Permission {
        name: TRANSCRIPT,
        allows: "Official Bookshelf only, share timed transcript cues for matching downloaded episodes",
        label: "Send transcribed episode cues to Podcasts",
    },
    Permission {
        name: "library.read",
        allows: "Library song list, search, song details, artwork",
        label: "Read your music library",
    },
    Permission {
        name: "library.add",
        allows: "Register a file it saved through files.download",
        label: "Add songs it downloads to your library",
    },
    Permission {
        name: "player.read",
        allows: "Now playing, queue, position (and player.* events)",
        label: "See what's playing",
    },
    Permission {
        name: "player.control",
        allows: "Play, pause, skip, seek, set queue",
        label: "Control playback",
    },
    Permission {
        name: "playlists.read",
        allows: "Read playlists",
        label: "Read your playlists",
    },
    Permission {
        name: "playlists.write",
        allows: "Create and edit playlists",
        label: "Change your playlists",
    },
    Permission {
        name: "genius.read",
        allows: "Analysis results (BPM, key, grid, sections)",
        label: "Read song analysis",
    },
    Permission {
        name: "cast.send",
        allows: "List cast targets, send a stream, stop",
        label: "Send audio or video to your speakers and TVs",
    },
    Permission {
        name: "remote.read",
        allows: "Guest URL, request list",
        label: "See guest requests",
    },
    Permission {
        name: "discord",
        allows: "Post and read through AMP Verse's Discord bot",
        label: "Use your Discord bot",
    },
    Permission {
        name: "files.download",
        allows: "Write files only under Music/Downloads/<addon-id>/, through the host's file broker",
        label: "Save downloads to your music folder",
    },
    Permission {
        name: "net.lan",
        allows: "Declared only. Add-ons open their own sockets (see the trust note)",
        label: "Use your home network",
    },
    Permission {
        name: "net.internet",
        allows: "Declared only. Add-ons open their own sockets (see the trust note)",
        label: "Use the internet",
    },
    Permission {
        name: "audio.output",
        allows: "Play audio through the Player's outputs",
        label: "Play sound through AMP Verse",
    },
    Permission {
        name: "mic",
        allows: "Record from the microphone while its screen is open",
        label: "Use your microphone",
    },
    Permission {
        name: "video.play",
        allows: "The host plays a video file or stream inside its screen.web",
        label: "Play videos",
    },
    Permission {
        name: "display.fullscreen",
        allows: "Open its screen.web full screen on a chosen display",
        label: "Show full screen on a display",
    },
    Permission {
        name: "display.offscreen",
        allows: "Render its screen.web off-screen into frames",
        label: "Make video from its screen",
    },
    Permission {
        name: "display.stream",
        allows: "Publish that render as a live H.264 HLS stream",
        label: "Stream its screen to other devices",
    },
    Permission {
        name: "video.feed",
        allows: "Push frames that show inside its screen.web",
        label: "Show live video it receives",
    },
    Permission {
        name: "web.publish",
        allows: "Serve pages under /addons/<id>/… (with a key; LAN only unless remote access is on)",
        label: "Publish a page on your network",
    },
    Permission {
        name: "events.subscribe:<topic>",
        allows: "Subscribe to one topic pattern, e.g. player.*",
        label: "Get updates about <topic>",
    },
];

pub fn label(name: &str) -> Option<String> {
    if let Some(topic) = name.strip_prefix("events.subscribe:") {
        let (engine, event) = topic.rsplit_once('.')?;
        let id = amp_api::EngineId::new(engine).ok()?;
        if id.as_str().split('.').any(str::is_empty)
            || (event != "*"
                && (event.is_empty()
                    || !event
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')))
        {
            return None;
        }
        let pattern = PERMISSIONS
            .iter()
            .find(|p| p.name == "events.subscribe:<topic>")?;
        return Some(pattern.label.replace("<topic>", topic));
    }
    PERMISSIONS
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.label.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_is_unique_and_defaults_to_denial() {
        let mut names = std::collections::HashSet::new();
        for p in PERMISSIONS {
            assert!(names.insert(p.name));
            assert!(!p.allows.is_empty());
            if !p.name.contains('<') {
                assert_eq!(label(p.name).as_deref(), Some(p.label));
            }
        }
        assert_eq!(names.len(), 24);
        for bad in [
            "",
            "admin",
            "player.*",
            "events.subscribe:*",
            "events.subscribe:player.",
            "events.subscribe:player.*.state",
            "events.subscribe:player..state",
            "events.subscribe:player.<topic>",
            "events.subscribe:player.state*",
        ] {
            assert_eq!(label(bad), None);
        }
    }
    #[test]
    fn topic_labels_keep_the_requested_scope() {
        for topic in [
            "player.*",
            "dj.ai.requests",
            "community.acme.display.now_playing",
        ] {
            assert_eq!(
                label(&format!("events.subscribe:{topic}")),
                Some(format!("Get updates about {topic}"))
            );
        }
    }
}
