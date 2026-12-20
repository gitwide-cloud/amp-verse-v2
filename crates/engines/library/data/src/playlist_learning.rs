//! Smart playlists that learn the energy the owner wants.
//!
//! Each smart playlist keeps its own small learning file in
//! `ampdj/playlist-learning/<id>.json`. It learns from what happens while the
//! playlist plays (songs played through or skipped, Dislike, "Flag last mix"
//! energy jumps, Hype/Steady/Chill presses, songs added by hand) and adjusts:
//!
//! - an **energy target curve** over the session (15-minute slots, 1–10);
//! - the **biggest energy jump** between songs that is OK;
//! - a **rest score** per song, so often-skipped songs play less.
//!
//! It never adds or removes songs, and never relaxes clean/explicit rules: it
//! only changes the energy target and the order of eligible songs. One
//! playlist's learning never touches another's. Reset and Freeze are explicit.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Session slots of 15 minutes; the last slot covers everything after.
pub const SLOT_MINUTES: f64 = 15.;
pub const SLOTS: usize = 12;
const MAX_REASONS: usize = 12;
/// How far learning may move a slot away from the playlist's own plan.
const MAX_OFFSET: f64 = 3.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StyleNudge {
    Hype,
    Steady,
    Chill,
}

/// Something the owner did (or let happen) while this playlist was playing.
/// Energies are on the public 1–10 scale; `minute` is minutes into the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The song played until Auto Mix moved on by itself.
    PlayedThrough {
        song: String,
        energy: Option<f64>,
        minute: f64,
    },
    /// The owner cut the song short (Mix now / Next).
    Skipped {
        song: String,
        energy: Option<f64>,
        minute: f64,
    },
    /// Dislike: removed from the playback playlist.
    Disliked {
        song: String,
        energy: Option<f64>,
        minute: f64,
    },
    /// "Flag last mix" with the Energy jump reason.
    EnergyJumpFlagged {
        from: Option<f64>,
        to: Option<f64>,
        minute: f64,
    },
    /// Hype / Steady / Chill pressed while playing.
    StyleChanged { style: StyleNudge, minute: f64 },
    /// A song the owner loaded or queued by hand.
    AddedByHand {
        song: String,
        energy: Option<f64>,
        minute: f64,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    /// Learned shift from the playlist's own plan, in energy units.
    pub offset: f64,
    /// 0–1: how much evidence this slot has.
    pub confidence: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SongStats {
    pub played: u32,
    pub skipped: u32,
    pub disliked: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Learning {
    /// Exact bytes loaded by this client, never part of the shared document.
    #[serde(skip)]
    loaded_revision: Option<[u8; 32]>,
    pub version: u32,
    pub playlist_id: String,
    #[serde(default)]
    pub frozen: bool,
    #[serde(default)]
    pub slots: Vec<Slot>,
    /// Learned largest comfortable energy jump between songs (1–10 units).
    #[serde(default)]
    pub max_jump: Option<f64>,
    #[serde(default)]
    pub songs: BTreeMap<String, SongStats>,
    /// Plain-language reasons, newest last (one per topic).
    #[serde(default)]
    pub reasons: Vec<String>,
    #[serde(default)]
    reason_topics: Vec<String>,
    #[serde(default)]
    pub events: u32,
    // Running counters behind the reasons (not shown directly).
    #[serde(default)]
    tallies: BTreeMap<String, u32>,
}

impl Learning {
    pub fn new(playlist_id: &str) -> Self {
        Self {
            loaded_revision: None,
            version: 1,
            playlist_id: playlist_id.into(),
            frozen: false,
            slots: vec![Slot::default(); SLOTS],
            max_jump: None,
            songs: BTreeMap::new(),
            reasons: Vec::new(),
            reason_topics: Vec::new(),
            events: 0,
            tallies: BTreeMap::new(),
        }
    }
    pub fn path(root: &Path, playlist_id: &str) -> PathBuf {
        let safe: String = playlist_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        root.join("ampdj/playlist-learning")
            .join(format!("{safe}.json"))
    }
    /// Missing or unreadable files start fresh for playback only. Saving still
    /// requires the exact loaded revision, so unreadable data is never replaced.
    pub fn load(root: &Path, playlist_id: &str) -> Self {
        std::fs::read(Self::path(root, playlist_id))
            .ok()
            .and_then(|bytes| {
                let mut learning = serde_json::from_slice::<Self>(&bytes).ok()?;
                if learning.playlist_id != playlist_id {
                    return None;
                }
                learning.loaded_revision = Some(Sha256::digest(&bytes).into());
                learning.slots.resize(SLOTS, Slot::default());
                Some(learning)
            })
            .unwrap_or_else(|| Self::new(playlist_id))
    }
    pub fn save(&mut self, root: &Path) -> Result<(), String> {
        let path = Self::path(root, &self.playlist_id);
        crate::coordination::directory(path.parent().ok_or("Learning needs a parent")?)?;
        // The same byte-range lock serializes the comparison and atomic publish
        // across clients on a coherent NAS mount. Atomic writes use unique temps.
        let _lock = crate::coordination::Lock::acquire(&path)?;
        let current = match std::fs::read(&path) {
            Ok(bytes) => Some(<[u8; 32]>::from(Sha256::digest(&bytes))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        };
        if current != self.loaded_revision {
            return Err("Playlist learning changed on another device; reload before saving".into());
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        crate::coordination::atomic_write(&path, self)?;
        self.loaded_revision = Some(Sha256::digest(&bytes).into());
        Ok(())
    }
    pub fn reset(&mut self) {
        let frozen = self.frozen;
        let revision = self.loaded_revision;
        *self = Self::new(&self.playlist_id);
        self.frozen = frozen;
        self.loaded_revision = revision;
    }
    pub fn slot_index(minute: f64) -> usize {
        if !minute.is_finite() || minute < 0. {
            return 0;
        }
        ((minute / SLOT_MINUTES) as usize).min(SLOTS - 1)
    }
    /// The playlist's energy target at `minute`, after learning. `base` is
    /// what the playlist would ask for on its own (style curve, fixed target
    /// or progression). Without a base, only a confident slot speaks.
    pub fn target(&self, base: Option<f64>, minute: f64) -> Option<f64> {
        let slot = self.slots.get(Self::slot_index(minute))?;
        let shift = slot.offset * slot.confidence;
        base.map(|base| (base + shift).clamp(1., 10.))
    }
    /// Extra ranking cost for a song (0 = no change). Often-skipped or
    /// disliked songs rest; songs that keep playing through are left alone.
    pub fn rest_cost(&self, song: &str) -> f64 {
        self.songs.get(song).map_or(0., |s| {
            let negative = s.skipped as f64 + 2. * s.disliked as f64;
            let total = negative + s.played as f64;
            if total < 1. {
                0.
            } else {
                // Up to +1.5 energy units of cost for a song that is always skipped.
                1.5 * negative / (total + 1.)
            }
        })
    }
    /// Extra cost when the jump from `from` to `to` is bigger than learned OK.
    pub fn jump_cost(&self, from: Option<f64>, to: Option<f64>) -> f64 {
        match (self.max_jump, from, to) {
            (Some(max), Some(a), Some(b)) if (a - b).abs() > max => ((a - b).abs() - max) * 0.8,
            _ => 0.,
        }
    }
    fn nudge(&mut self, minute: f64, toward: f64, base: Option<f64>, strength: f64) {
        let index = Self::slot_index(minute);
        let slot = &mut self.slots[index];
        // Without a known base, a direction is all we can learn.
        let current = base.map(|b| b + slot.offset);
        let delta = match current {
            Some(current) => toward - current,
            None => toward.signum(),
        };
        slot.offset = (slot.offset + delta * strength).clamp(-MAX_OFFSET, MAX_OFFSET);
        slot.confidence = (slot.confidence + strength).min(1.);
    }
    fn tally(&mut self, key: &str) -> u32 {
        let count = self.tallies.entry(key.into()).or_default();
        *count += 1;
        *count
    }
    /// One line per topic: a newer count replaces the older line.
    fn reason(&mut self, topic: &str, text: String) {
        if self.reason_topics.len() != self.reasons.len() {
            self.reason_topics = self.reasons.clone();
        }
        if let Some(i) = self.reason_topics.iter().position(|t| t == topic) {
            self.reason_topics.remove(i);
            self.reasons.remove(i);
        }
        self.reason_topics.push(topic.into());
        self.reasons.push(text);
        if self.reasons.len() > MAX_REASONS {
            self.reasons.remove(0);
            self.reason_topics.remove(0);
        }
    }
    fn when(minute: f64) -> String {
        let slot = Self::slot_index(minute);
        if slot + 1 == SLOTS {
            format!("after {} minutes", (slot as f64 * SLOT_MINUTES) as u32)
        } else if slot < 4 {
            "in the first hour".into()
        } else if slot < 8 {
            "in the second hour".into()
        } else {
            "late in the session".into()
        }
    }
    /// Apply one event. `base` is the playlist's own target at that moment.
    /// Returns false when frozen (nothing changes).
    pub fn record(&mut self, event: &Event, base: Option<f64>) -> bool {
        if self.frozen {
            return false;
        }
        self.events = self.events.saturating_add(1);
        match event {
            Event::PlayedThrough {
                song,
                energy,
                minute,
            } => {
                self.songs.entry(song.clone()).or_default().played += 1;
                if let Some(e) = energy {
                    self.nudge(*minute, *e, base, 0.08);
                }
            }
            Event::Skipped {
                song,
                energy,
                minute,
            } => {
                self.songs.entry(song.clone()).or_default().skipped += 1;
                if let (Some(e), Some(base)) = (energy, base) {
                    // Skipping a song below the plan says "more"; above says "less".
                    let direction = if *e < base { "slow" } else { "intense" };
                    let away = if *e < base { base + 1. } else { base - 1. };
                    self.nudge(*minute, away, Some(base), 0.06);
                    let topic = format!("skip-{direction}-{}", Self::slot_index(*minute) / 4);
                    let n = self.tally(&topic);
                    if n >= 3 {
                        self.reason(
                            &topic,
                            format!("You skipped {n} {direction} songs {}", Self::when(*minute)),
                        );
                    }
                }
            }
            Event::Disliked {
                song,
                energy,
                minute,
            } => {
                self.songs.entry(song.clone()).or_default().disliked += 1;
                if let (Some(e), Some(base)) = (energy, base) {
                    let away = if *e < base { base + 1. } else { base - 1. };
                    self.nudge(*minute, away, Some(base), 0.05);
                }
                let n = self.tally("dislike");
                if n >= 2 {
                    self.reason(
                        "dislike",
                        format!("{n} songs disliked; similar picks are rested"),
                    );
                }
            }
            Event::EnergyJumpFlagged { from, to, minute } => {
                if let (Some(a), Some(b)) = (from, to) {
                    let jump = (a - b).abs();
                    let max = (jump - 0.5).max(1.);
                    self.max_jump = Some(self.max_jump.map_or(max, |m| m.min(max)));
                    self.reason(
                        "jump",
                        format!(
                            "Energy jump flagged {}: keeps jumps under {max:.1}",
                            Self::when(*minute)
                        ),
                    );
                } else {
                    self.reason("jump", "Energy jump flagged".into());
                }
            }
            Event::StyleChanged { style, minute } => {
                let (toward, label) = match style {
                    StyleNudge::Hype => (base.map_or(1., |b| b + 1.5), "Hype"),
                    StyleNudge::Chill => (base.map_or(-1., |b| b - 1.5), "Chill"),
                    StyleNudge::Steady => return true,
                };
                self.nudge(*minute, toward, base, 0.25);
                let topic = format!("style-{label}-{}", Self::slot_index(*minute));
                let n = self.tally(&topic);
                self.reason(
                    &topic,
                    format!("You pressed {label} {n}× {}", Self::when(*minute)),
                );
            }
            Event::AddedByHand {
                song,
                energy,
                minute,
            } => {
                self.songs.entry(song.clone()).or_default().played += 1;
                if let Some(e) = energy {
                    self.nudge(*minute, *e, base, 0.12);
                }
            }
        }
        true
    }
    /// Learned curve for the chart: (slot start minute, learned shift).
    pub fn curve(&self) -> Vec<(f64, f64)> {
        self.slots
            .iter()
            .enumerate()
            .map(|(i, s)| (i as f64 * SLOT_MINUTES, s.offset * s.confidence))
            .collect()
    }
    pub fn has_learned(&self) -> bool {
        self.events > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hype_presses_raise_that_part_of_the_session_only() {
        let mut l = Learning::new("party");
        for _ in 0..4 {
            l.record(
                &Event::StyleChanged {
                    style: StyleNudge::Hype,
                    minute: 50.,
                },
                Some(6.),
            );
        }
        let at_50 = l.target(Some(6.), 50.).unwrap();
        assert!(at_50 > 7., "Hype presses raise the target: {at_50}");
        assert_eq!(l.target(Some(6.), 5.), Some(6.), "Other slots unchanged");
        assert!(l.reasons.iter().any(|r| r.contains("Hype")));
    }
    #[test]
    fn skipping_slow_songs_raises_the_target_and_explains_why() {
        let mut l = Learning::new("party");
        for i in 0..6 {
            l.record(
                &Event::Skipped {
                    song: format!("s{i}"),
                    energy: Some(3.),
                    minute: 20.,
                },
                Some(6.),
            );
        }
        assert!(l.target(Some(6.), 20.).unwrap() > 6.);
        assert!(
            l.reasons
                .iter()
                .any(|r| r.contains("skipped 6 slow songs in the first hour"))
        );
    }
    #[test]
    fn skipped_and_disliked_songs_rest_but_never_disappear() {
        let mut l = Learning::new("p");
        for _ in 0..3 {
            l.record(
                &Event::Skipped {
                    song: "a".into(),
                    energy: None,
                    minute: 1.,
                },
                None,
            );
        }
        l.record(
            &Event::PlayedThrough {
                song: "b".into(),
                energy: None,
                minute: 1.,
            },
            None,
        );
        assert!(l.rest_cost("a") > 0.5);
        assert_eq!(l.rest_cost("b"), 0.);
        assert_eq!(l.rest_cost("never-seen"), 0.);
        assert!(
            l.rest_cost("a") <= 1.5,
            "Resting is bounded; the song stays eligible"
        );
    }
    #[test]
    fn flagged_energy_jump_limits_later_jumps() {
        let mut l = Learning::new("p");
        l.record(
            &Event::EnergyJumpFlagged {
                from: Some(3.),
                to: Some(8.),
                minute: 30.,
            },
            None,
        );
        assert_eq!(l.max_jump, Some(4.5));
        assert!(l.jump_cost(Some(3.), Some(8.)) > 0.);
        assert_eq!(l.jump_cost(Some(5.), Some(7.)), 0.);
    }
    #[test]
    fn frozen_learning_ignores_events_and_reset_clears() {
        let mut l = Learning::new("p");
        l.frozen = true;
        assert!(!l.record(
            &Event::StyleChanged {
                style: StyleNudge::Hype,
                minute: 0.
            },
            Some(5.)
        ));
        assert!(!l.has_learned());
        l.frozen = false;
        l.record(
            &Event::StyleChanged {
                style: StyleNudge::Chill,
                minute: 0.,
            },
            Some(5.),
        );
        assert!(l.target(Some(5.), 0.).unwrap() < 5.);
        l.reset();
        assert_eq!(l.target(Some(5.), 0.), Some(5.));
        assert!(!l.has_learned());
    }
    #[test]
    fn learning_is_saved_per_playlist() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Learning::new("a/b");
        a.record(
            &Event::StyleChanged {
                style: StyleNudge::Hype,
                minute: 0.,
            },
            Some(5.),
        );
        a.save(dir.path()).unwrap();
        assert_eq!(Learning::load(dir.path(), "a/b"), a);
        assert!(!Learning::load(dir.path(), "other").has_learned());
    }
    #[test]
    fn stale_client_cannot_replace_another_clients_learning() {
        let dir = tempfile::tempdir().unwrap();
        let mut initial = Learning::new("shared");
        initial.save(dir.path()).unwrap();
        let mut first = Learning::load(dir.path(), "shared");
        let mut stale = first.clone();
        first.frozen = true;
        first.save(dir.path()).unwrap();
        let retained = std::fs::read(Learning::path(dir.path(), "shared")).unwrap();
        stale.events = 7;
        assert!(stale.save(dir.path()).unwrap_err().contains("reload"));
        assert_eq!(
            std::fs::read(Learning::path(dir.path(), "shared")).unwrap(),
            retained
        );
        assert_eq!(Learning::load(dir.path(), "shared"), first);
        // A new instance cannot bypass the existing document's revision either.
        assert!(Learning::new("shared").save(dir.path()).is_err());
    }
    #[test]
    fn repeated_saves_and_explicit_reset_keep_the_loaded_revision() {
        let dir = tempfile::tempdir().unwrap();
        let mut learning = Learning::new("shared");
        learning.events = 9;
        learning.save(dir.path()).unwrap();
        learning.frozen = true;
        learning.save(dir.path()).unwrap();
        let mut loaded = Learning::load(dir.path(), "shared");
        loaded.reset();
        loaded.save(dir.path()).unwrap();
        let saved = Learning::load(dir.path(), "shared");
        assert!(saved.frozen);
        assert_eq!(saved.events, 0);
        assert_eq!(loaded, saved);
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(Learning::path(dir.path(), "shared")).unwrap())
                .unwrap();
        assert!(value.get("loaded_revision").is_none());
    }
    #[test]
    fn unreadable_document_and_playlist_name_collision_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = Learning::path(dir.path(), "shared");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"unfinished document").unwrap();
        let mut fresh = Learning::load(dir.path(), "shared");
        assert!(!fresh.has_learned());
        assert!(fresh.save(dir.path()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"unfinished document");
        let mut original = Learning::new("a/b");
        original.save(dir.path()).unwrap();
        assert!(Learning::load(dir.path(), "a_b").save(dir.path()).is_err());
        assert_eq!(Learning::load(dir.path(), "a/b"), original);
    }
    #[test]
    fn simultaneous_clients_publish_only_one_revision() {
        let dir = tempfile::tempdir().unwrap();
        Learning::new("shared").save(dir.path()).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let clients: Vec<_> = (1..=2)
            .map(|events| {
                let root = dir.path().to_path_buf();
                let mut learning = Learning::load(&root, "shared");
                learning.events = events;
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    learning.save(&root).is_ok()
                })
            })
            .collect();
        let successes = clients
            .into_iter()
            .map(|client| client.join().unwrap())
            .filter(|saved| *saved)
            .count();
        assert_eq!(successes, 1);
        let saved = Learning::load(dir.path(), "shared");
        assert!(matches!(saved.events, 1 | 2));
        assert!(
            !std::fs::read_dir(Learning::path(dir.path(), "shared").parent().unwrap())
                .unwrap()
                .any(|entry| entry
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "tmp"))
        );
    }
    #[test]
    fn learned_shift_is_bounded() {
        let mut l = Learning::new("p");
        for _ in 0..100 {
            l.record(
                &Event::StyleChanged {
                    style: StyleNudge::Hype,
                    minute: 0.,
                },
                Some(5.),
            );
        }
        assert!(l.target(Some(5.), 0.).unwrap() <= 8. + 1e-9);
        assert_eq!(l.target(Some(9.5), 0.), Some(10.));
    }
}
