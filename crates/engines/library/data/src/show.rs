//! Portable show rules and runtime energy plans; no playback or metadata mutation.
use crate::{Preparation, Track};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
pub fn song_id(track: &Track) -> String {
    if let Some(id) = crate::song_registry::registered_id(&track.preparation) {
        return id.into();
    }
    format!(
        "song_{:x}",
        Sha256::digest(track.path.to_string_lossy().replace('\\', "/").as_bytes())
    )
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Hype,
    #[default]
    Steady,
    Chill,
    Basic,
    Mashup,
    Festival,
}
impl Style {
    pub fn label(self) -> &'static str {
        match self {
            Self::Steady => "Balanced",
            Self::Hype => "Hype",
            Self::Chill => "Chill",
            Self::Basic => "Basic",
            Self::Mashup => "Mashup",
            Self::Festival => "Festival",
        }
    }
}
/// Public UI energy units (1–10); shared policy stores normalized values.
pub fn style_target(style: Style, progress: f64) -> Option<f64> {
    let style = match style {
        Style::Basic => return None,
        Style::Festival if progress.is_finite() => return Some(8. + progress.clamp(0., 1.)),
        Style::Festival => return None,
        Style::Hype => amp_dj_policy::EnergyStyle::Hype,
        Style::Steady | Style::Mashup => amp_dj_policy::EnergyStyle::Steady,
        Style::Chill => amp_dj_policy::EnergyStyle::Chill,
    };
    amp_dj_policy::style_energy_target(style, progress).map(|energy| 1. + 9. * energy)
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Fallback {
    Stop,
    #[default]
    RelaxRecent,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub enum ArcShape {
    #[default]
    Linear,
    Wave {
        amplitude: f64,
        period_transitions: u32,
    },
    WarmupPeakCooldown {
        peak_fraction: f64,
        peak_energy: f64,
        end_energy: f64,
    },
}
impl ArcShape {
    fn valid(self) -> bool {
        match self {
            Self::Linear => true,
            Self::Wave {
                amplitude,
                period_transitions,
            } => amplitude.is_finite() && (0. ..=9.).contains(&amplitude) && period_transitions > 0,
            Self::WarmupPeakCooldown {
                peak_fraction,
                peak_energy,
                end_energy,
            } => {
                peak_fraction.is_finite()
                    && peak_fraction > 0.
                    && peak_fraction < 1.
                    && (1. ..=10.).contains(&peak_energy)
                    && (1. ..=10.).contains(&end_energy)
            }
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnergyPlan {
    #[serde(default)]
    pub arc: ArcShape,
    pub target: f64,
    pub transitions: u32,
    pub hold: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistSource {
    pub name: String,
    pub songs: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartPlaylist {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<serde_json::Value>,
    #[serde(default)]
    pub companion_available: bool,
    pub id: String,
    pub name: String,
    /// Imported sources stay bound to their originating library until explicitly remapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_library: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_root_hint: Option<PathBuf>,
    // Keep the conservative state in device-local startup caches; shared loads recompute it.
    #[serde(default)]
    pub source_unavailable: bool,
    /// Empty means all genres; selected genres are combined with OR.
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub filters: Vec<crate::smart_filters::Filter>,
    pub style: Style,
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    #[serde(default)]
    pub playlist_sources: Vec<PlaylistSource>,
    #[serde(default)]
    pub restrict_folders: bool,
    #[serde(default)]
    pub allowed: Vec<String>,
    #[serde(default)]
    pub restrict_allowed: bool,
    /// Saved membership. Absent on playlists created before curation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curated_tracks: Option<std::collections::BTreeSet<String>>,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub preferred: Vec<String>,
    #[serde(default)]
    pub recognition_song: Option<String>,
    #[serde(default)]
    pub target_energy: Option<f64>,
    #[serde(default = "default_recent")]
    pub recent_repeat: usize,
    #[serde(default)]
    pub fallback: Fallback,
    #[serde(default)]
    pub energy_progression: Option<EnergyPlan>,
    #[serde(default = "yes")]
    pub use_manual_cues: bool,
}
impl SmartPlaylist {
    /// Re-evaluate sources and rules only when the owner asks for a new list.
    pub fn proposed_membership(&self, tracks: &[Track]) -> std::collections::BTreeSet<String> {
        tracks
            .iter()
            .filter_map(|track| {
                let id = song_id(track);
                let pinned = self
                    .curated_tracks
                    .as_ref()
                    .is_some_and(|saved| saved.contains(&id) && self.preferred.contains(&id));
                (matches_rules(self, track, &id)
                    || (pinned
                        && !self.source_unavailable
                        && !self.excluded.contains(&id)
                        && self.allows_content(track)))
                .then_some(id)
            })
            .collect()
    }

    pub fn requires_annotations(&self) -> bool {
        use crate::smart_filters::Field;
        self.filters.iter().any(|f| {
            matches!(
                f.field(),
                Field::AiGenerated
                    | Field::Primerica
                    | Field::Acappella
                    | Field::Instrumental
                    | Field::Clip
            )
        })
    }
    /// Content rules must also be rechecked after staging, before the deck is heard.
    pub fn allows_content(&self, track: &Track) -> bool {
        self.filters
            .iter()
            .filter(|filter| {
                matches!(
                    filter.field(),
                    crate::smart_filters::Field::Clean | crate::smart_filters::Field::AvoidExplicit
                )
            })
            .all(|filter| filter.matches(track))
    }
    pub fn requires_advisory(&self) -> bool {
        self.filters.iter().any(|f| {
            matches!(
                f.field(),
                crate::smart_filters::Field::Clean | crate::smart_filters::Field::AvoidExplicit
            )
        })
    }
    pub fn requires_avoid_explicit(&self) -> bool {
        self.filters
            .iter()
            .any(|f| f.field() == crate::smart_filters::Field::AvoidExplicit)
    }
}
fn default_recent() -> usize {
    5
}
fn yes() -> bool {
    true
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default, rename = "_amp_sync", skip_serializing_if = "Option::is_none")]
    pub sync: Option<crate::coordination::Revision>,
    pub version: u32,
    pub playlists: Vec<SmartPlaylist>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            sync: None,
            version: 1,
            playlists: [("demo", "Demo", Style::Steady)]
                .into_iter()
                .map(|(id, name, style)| SmartPlaylist {
                    station: None,
                    companion_available: false,
                    id: id.into(),
                    name: name.into(),
                    source_library: None,
                    source_root_hint: None,
                    source_unavailable: false,
                    genres: vec![],
                    filters: vec![],
                    style,
                    folders: vec![],
                    playlist_sources: vec![],
                    restrict_folders: false,
                    allowed: vec![],
                    restrict_allowed: false,
                    curated_tracks: None,
                    excluded: vec![],
                    preferred: vec![],
                    recognition_song: None,
                    target_energy: None,
                    recent_repeat: 5,
                    fallback: Fallback::RelaxRecent,
                    energy_progression: None,
                    use_manual_cues: true,
                })
                .collect(),
        }
    }
}
impl Settings {
    pub fn required_version(&self) -> u32 {
        if self.playlists.iter().any(|p| p.requires_avoid_explicit()) {
            5
        } else if self.playlists.iter().any(|p| p.requires_annotations()) {
            4
        } else if self.playlists.iter().any(|p| p.requires_advisory()) {
            3
        } else if self.playlists.iter().any(|p| !p.filters.is_empty()) {
            2
        } else {
            1
        }
    }

    pub fn resolve_sources(&mut self, root: &Path) {
        if self.playlists.iter().all(|p| p.source_library.is_none()) {
            for p in &mut self.playlists {
                p.source_unavailable = false;
            }
            return;
        }
        let identity = crate::coordination::library_id(root).ok();
        for p in &mut self.playlists {
            p.source_unavailable = p
                .source_library
                .as_ref()
                .is_some_and(|id| Some(id) != identity.as_ref());
        }
    }
    fn normalize(&mut self) {
        if (1..=4).contains(&self.version) {
            self.version = self.required_version();
        }
        for p in &mut self.playlists {
            p.genres = p
                .genres
                .iter()
                .map(|g| crate::genres::canonical(g))
                .collect();
            let mut seen_genres = std::collections::HashSet::new();
            p.genres.retain(|g| seen_genres.insert(g.clone()));
            if !p.allowed.is_empty() {
                p.restrict_allowed = true;
            }
            for f in &mut p.folders {
                *f = PathBuf::from(f.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=5).contains(&self.version) || self.playlists.len() > 1000 {
            return Err("Unsupported show settings".into());
        }
        let mut ids = std::collections::HashSet::new();
        for p in &self.playlists {
            if p.id.is_empty()
                || !ids.insert(&p.id)
                || p.name.trim().is_empty()
                || p.target_energy
                    .is_some_and(|e| !e.is_finite() || !(1. ..=10.).contains(&e))
                || p.recent_repeat > 1000
                || (p.requires_advisory() && self.version < 3)
                || (p.requires_annotations() && self.version < 4)
                || (p.requires_avoid_explicit() && self.version < 5)
                || p.filters.len() > 64
                || p.filters.iter().any(|f| f.validate().is_err())
                || p.genres.len() > 256
                || p.genres
                    .iter()
                    .any(|g| g.trim().is_empty() || g.len() > 256)
            {
                return Err("Invalid Smart Playlist rule".into());
            }
            if let Some(plan) = &p.energy_progression {
                Progression::new(5., plan.target, plan.transitions, plan.hold)?
                    .with_arc(plan.arc)?;
            }
            if p.folders.iter().any(|p| {
                p.is_absolute()
                    || p.components().any(|c| {
                        !matches!(
                            c,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )
                    })
            }) {
                return Err("Source folders must be relative to this library".into());
            }
        }
        Ok(())
    }
    pub fn load(root: &Path) -> Result<Self, String> {
        Self::load_playlist_view(root, |_| true)
    }

    /// Select visible playlists from the same saved JSON used to load their rules.
    pub fn load_playlist_view(
        root: &Path,
        can_read: impl Fn(&serde_json::Value) -> bool,
    ) -> Result<Self, String> {
        let mut value = Self::read_settings(root)?;
        if let Some(playlists) = value
            .get_mut("playlists")
            .and_then(serde_json::Value::as_array_mut)
        {
            playlists.retain(can_read);
        }
        let mut settings: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
        settings.normalize();
        settings.validate()?;
        settings.resolve_sources(root);
        settings.resolve_permanent_ids(root)?;
        Ok(settings)
    }

    fn read_settings(root: &Path) -> Result<serde_json::Value, String> {
        if let Some(bytes) = crate::catalog_db::read(&root.join("ampdj/smart-playlists.json"))? {
            return serde_json::from_slice(&bytes).map_err(|e| e.to_string());
        }
        match std::fs::read(root.join("ampdj/smart-playlists.json")).or_else(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                std::fs::read(root.join(".ampverse/show.json"))
            } else {
                Err(e)
            }
        }) {
            Ok(b) => {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&b).map_err(|e| e.to_string())?;
                crate::coordination::adopt_legacy(&mut value)?;
                Ok(value)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                serde_json::to_value(Self::default()).map_err(|e| e.to_string())
            }
            Err(e) => Err(e.to_string()),
        }
    }
    fn resolve_permanent_ids(&mut self, root: &Path) -> Result<(), String> {
        if !crate::song_registry::uses_registered_preparation(root)? {
            return Ok(());
        }
        let ledger = crate::song_registry::load(root)?;
        for playlist in &mut self.playlists {
            if playlist.source_unavailable {
                continue;
            }
            playlist.allowed = ledger.registry().canonicalize_ids(&playlist.allowed);
            playlist.excluded = ledger.registry().canonicalize_ids(&playlist.excluded);
            playlist.preferred = ledger.registry().canonicalize_ids(&playlist.preferred);
            if let Some(tracks) = &mut playlist.curated_tracks {
                let ids: Vec<_> = tracks.iter().cloned().collect();
                *tracks = ledger
                    .registry()
                    .canonicalize_ids(&ids)
                    .into_iter()
                    .collect();
            }
            if let Some(id) = &mut playlist.recognition_song
                && let Some(canonical) = ledger.registry().canonical_id(id)
            {
                *id = canonical.into();
            }
        }
        Ok(())
    }
    pub fn save(&self, root: &Path) -> Result<(), String> {
        let mut portable = self.clone();
        portable.normalize();
        portable.validate()?;
        let file = root.join("ampdj/smart-playlists.json");
        let proposed = serde_json::to_value(&portable).map_err(|e| e.to_string())?;
        let result = (|| {
            let id = crate::coordination::library_id(root)?;
            crate::coordination::save_document(&file, &proposed, &id)
        })();
        result.map_err(|e| {
            crate::coordination::retain_document(
                &file,
                &proposed,
                portable.sync.as_ref().map_or("", |r| r.library_id.as_str()),
                e,
            )
        })
    }
}
/// Small settings-only exchange file. Audio, analysis and shared revision tokens are excluded.
#[derive(Serialize, Deserialize)]
pub struct SmartPlaylistExport {
    format: String,
    version: u32,
    pub playlist: SmartPlaylist,
}
impl SmartPlaylistExport {
    pub const MAX_BYTES: u64 = 4 * 1024 * 1024;
    pub fn encode(playlist: &SmartPlaylist, root: &Path) -> Result<Vec<u8>, String> {
        let mut playlist = playlist.clone();
        if playlist.source_library.is_none() {
            playlist.source_library = Some(crate::coordination::library_id(root)?);
            playlist.source_root_hint = Some(root.to_path_buf());
        }
        let package = Self {
            format: "ampverse-smart-playlist".into(),
            version: if playlist.requires_avoid_explicit() {
                6
            } else if playlist.requires_annotations() {
                5
            } else if playlist.requires_advisory() {
                4
            } else if !playlist.filters.is_empty() {
                3
            } else if playlist.playlist_sources.is_empty() {
                1
            } else {
                2
            },
            playlist,
        };
        package.validate()?;
        let bytes = serde_json::to_vec_pretty(&package).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > Self::MAX_BYTES {
            return Err("Playlist export is too large".into());
        }
        Ok(bytes)
    }
    fn validate(&self) -> Result<(), String> {
        if self.format != "ampverse-smart-playlist" || !(1..=6).contains(&self.version) {
            return Err("Unsupported AMP Smart Playlist file".into());
        }
        let p = &self.playlist;
        if p.requires_avoid_explicit() && self.version < 6 {
            return Err("Avoid-explicit rules require playlist export version 6".into());
        }
        if p.requires_annotations() && self.version < 5 {
            return Err("Track category rules require playlist export version 5".into());
        }
        if p.requires_advisory() && self.version < 4 {
            return Err("Clean rules require playlist export version 4".into());
        }
        // Check both separator spellings, regardless of the importing operating system.
        if p.folders.iter().any(|f| {
            let s = f.to_string_lossy().replace('\\', "/");
            s.starts_with('/') || s.contains(':') || s.split('/').any(|c| c == "..")
        }) {
            return Err("Export contains an unsafe source folder".into());
        }
        if p.source_library.as_ref().is_none_or(|s| s.is_empty()) {
            return Err("Export has no source library identity".into());
        }
        Settings {
            sync: None,
            version: if p.requires_avoid_explicit() {
                5
            } else if p.requires_annotations() {
                4
            } else if p.requires_advisory() {
                3
            } else {
                1
            },
            playlists: vec![p.clone()],
        }
        .validate()
    }
    pub fn decode(bytes: &[u8], root: &Path) -> Result<SmartPlaylist, String> {
        if bytes.len() as u64 > Self::MAX_BYTES {
            return Err("Playlist file is too large".into());
        }
        let package: Self = serde_json::from_slice(bytes)
            .map_err(|e| format!("Invalid Smart Playlist file: {e}"))?;
        package.validate()?;
        let mut settings = Settings {
            sync: None,
            version: 1,
            playlists: vec![package.playlist],
        };
        settings.normalize();
        settings.resolve_sources(root);
        let mut playlist = settings.playlists.remove(0);
        playlist.id = format!("imported-{}", uuid::Uuid::new_v4());
        Ok(playlist)
    }
}
pub fn energy(p: &Preparation) -> Option<f64> {
    crate::smart::energy(p).map(|e| 1. + e * 9.)
}
pub fn eligible(p: &SmartPlaylist, t: &Track) -> bool {
    let id = song_id(t);
    if let Some(saved) = &p.curated_tracks {
        return !p.source_unavailable
            && saved.contains(&id)
            && !p.excluded.contains(&id)
            && p.allows_content(t);
    }
    matches_rules(p, t, &id)
}

fn matches_rules(p: &SmartPlaylist, t: &Track, id: &str) -> bool {
    if p.source_unavailable {
        return false;
    }
    // Broad folder selections are still music mixes. Spoken audio requires an
    // explicit song selection or playlist membership, not merely a parent folder.
    if !crate::media_kind::is_music(&t.path, &t.preparation)
        && !p.allowed.iter().any(|candidate| candidate == id)
        && !p
            .playlist_sources
            .iter()
            .any(|source| source.songs.iter().any(|candidate| candidate == id))
    {
        return false;
    }
    // Folder sources include all descendants. Older drafts used restrict_allowed as
    // an empty-source guard; do not require per-song Allow ticks after a folder is chosen.
    let allowed = p.allowed.iter().any(|candidate| candidate == id)
        || (p.allowed.is_empty() && (!p.restrict_allowed || !p.folders.is_empty()));
    p.filters.iter().all(|f| f.matches(t))
        && (p.genres.is_empty() || crate::genres::matches(&p.genres, &t.preparation))
        && !p.excluded.iter().any(|candidate| candidate == id)
        && ((allowed
            && ((!p.restrict_folders && p.folders.is_empty())
                || p.folders.iter().any(|f| crate::folder_contains(&t.path, f))))
            || p.playlist_sources
                .iter()
                .any(|source| source.songs.iter().any(|candidate| candidate == id)))
}
pub fn choose(
    p: &SmartPlaylist,
    tracks: &[Track],
    current: Option<usize>,
    recent: &[String],
    target: Option<f64>,
    alternate: usize,
) -> Option<usize> {
    choose_with_snapshot(p, tracks, current, recent, target, alternate, None)
}
pub fn choose_with_snapshot(
    p: &SmartPlaylist,
    tracks: &[Track],
    current: Option<usize>,
    recent: &[String],
    target: Option<f64>,
    alternate: usize,
    snapshot: Option<&Preparation>,
) -> Option<usize> {
    let ranked = ranked_with_snapshot(p, tracks, current, recent, target, snapshot);
    ranked
        .get(alternate.min(ranked.len().saturating_sub(1)))
        .copied()
}
pub type CandidateEntryPlan<'a> = &'a dyn Fn(&Track) -> Result<(f64, Option<f64>), String>;
#[derive(Clone, Copy, Default)]
pub struct RankingContext<'a> {
    pub preparation: Option<&'a Preparation>,
    pub outgoing_energy: Option<f64>,
    /// Planned source-time handoff end, supplied by the playback owner.
    pub outgoing_position: Option<f64>,
    /// Exact session-only decode start, including pre-roll, supplied by its owner.
    pub entry_plan: Option<CandidateEntryPlan<'a>>,
    /// What this playlist has learned: rests often-skipped songs and avoids
    /// energy jumps the owner flagged. Never changes eligibility.
    pub learning: Option<&'a crate::playlist_learning::Learning>,
}
pub fn ranked_with_snapshot(
    p: &SmartPlaylist,
    tracks: &[Track],
    current: Option<usize>,
    recent: &[String],
    target: Option<f64>,
    snapshot: Option<&Preparation>,
) -> Vec<usize> {
    ranked_candidates(
        p,
        tracks,
        current,
        recent,
        target,
        RankingContext {
            preparation: snapshot,
            outgoing_energy: None,
            outgoing_position: None,
            entry_plan: None,
            learning: None,
        },
    )
    .into_iter()
    .map(|(_, index)| index)
    .collect()
}
/// The same planned section point used by candidate ranking and trick admission.
pub fn candidate_entry(
    p: &SmartPlaylist,
    prepared: &Preparation,
    wanted: Option<f64>,
) -> (f64, Option<f64>) {
    let selected = if matches!(p.style, Style::Hype | Style::Festival) {
        let at = if p.use_manual_cues {
            crate::hype_sections::marked_entry(prepared)
        } else {
            None
        }
        .or_else(|| crate::hype_sections::entry(prepared))
        .unwrap_or(prepared.cue_in);
        (
            at,
            crate::energy_profile::mixing_profile(prepared).and_then(|profile| profile.at(at)),
        )
    } else {
        let selected = crate::energy_profile::automatic_entry(
            prepared,
            wanted.map_or(0.5, |e| (e - 1.) / 9.),
            8.,
        );
        (
            selected.map_or(prepared.cue_in, |e| e.seconds),
            selected.map(|e| e.energy),
        )
    };
    let (entry_at, entry) = selected;
    let entry = entry.or_else(|| {
        crate::energy_profile::mixing_profile(prepared)
            .and_then(|profile| profile.at(prepared.cue_in))
    });
    (entry_at, entry)
}
pub(crate) fn ranked_candidates(
    p: &SmartPlaylist,
    tracks: &[Track],
    current: Option<usize>,
    recent: &[String],
    target: Option<f64>,
    context: RankingContext<'_>,
) -> Vec<(f64, usize)> {
    let playing = context
        .preparation
        .or_else(|| current.and_then(|i| tracks.get(i)).map(|t| &t.preparation));
    let recent_ids: std::collections::HashSet<_> =
        recent.iter().rev().take(p.recent_repeat).collect();
    let recent_keys: std::collections::HashSet<_> = tracks
        .iter()
        .filter(|t| recent_ids.contains(&song_id(t)))
        .flat_map(crate::song_identity::keys)
        .collect();
    let mut candidates: Vec<_> = tracks
        .iter()
        .enumerate()
        .filter(|(i, t)| {
            Some(*i) != current
                && eligible(p, t)
                && !current
                    .and_then(|i| tracks.get(i))
                    .is_some_and(|out| crate::song_identity::same_song(out, t))
                && !context
                    .preparation
                    .is_some_and(|out| crate::song_identity::matches_preparation(t, out))
        })
        .collect();
    let fresh: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|(_, t)| {
            !recent_ids.contains(&song_id(t))
                && !crate::song_identity::keys(t)
                    .iter()
                    .any(|key| recent_keys.contains(key))
        })
        .collect();
    if !fresh.is_empty() {
        candidates = fresh;
    } else if p.fallback == Fallback::Stop {
        return Vec::new();
    }
    let wanted = target
        .or(p.target_energy)
        .or(context
            .outgoing_energy
            .filter(|e| e.is_finite() && (0. ..=1.).contains(e))
            .map(|e| 1. + 9. * e))
        .or(playing.and_then(energy));
    let outgoing = if let Some(out) = playing {
        let at = context
            .outgoing_position
            .or(out.cue_out)
            .or_else(|| out.analysis.as_ref().map(|a| a.duration))
            .unwrap_or(out.cue_in);
        match crate::key_timeline::harmonic_before(out, at) {
            Ok(key) => Some((out, key)),
            Err(error) => {
                eprintln!("Auto Mix outgoing key analysis unavailable: {error}");
                return Vec::new();
            }
        }
    } else {
        None
    };
    let score = |t: &Track| -> Result<f64, String> {
        let prepared = &t.preparation;
        let (entry_at, entry) = match context.entry_plan {
            Some(plan) => plan(t)?,
            None => candidate_entry(p, prepared, wanted),
        };
        let incoming_key = crate::key_timeline::harmonic_at(prepared, entry_at)?;
        let base = outgoing.map_or_else(
            || {
                Ok(
                    match (
                        wanted,
                        entry.map(|e| 1. + 9. * e).or_else(|| energy(prepared)),
                    ) {
                        (Some(a), Some(b)) => (a - b).abs(),
                        _ => 3.,
                    },
                )
            },
            |(out, outgoing_key)| {
                Ok::<f64, String>(crate::smart::cost_with_harmony(
                    out,
                    prepared,
                    wanted.map(|e| (e - 1.) / 9.),
                    context.outgoing_energy,
                    entry,
                    [outgoing_key, incoming_key],
                ))
            },
        )?;
        Ok(base
            - if p.preferred.contains(&song_id(t)) {
                0.25
            } else {
                0.
            }
            + context.learning.map_or(0., |learning| {
                learning.rest_cost(&song_id(t))
                    + learning.jump_cost(
                        playing.and_then(energy),
                        entry.map(|e| 1. + 9. * e).or_else(|| energy(prepared)),
                    )
            }))
    };
    let mut invalid_keys = 0usize;
    let mut scored: Vec<_> = candidates
        .iter()
        .filter_map(|(i, t)| match score(t) {
            Ok(score) if score.is_finite() => Some((
                score,
                crate::loudness::gain_db(&t.preparation, crate::loudness::DEFAULT_TARGET_LUFS)
                    .is_ok_and(|gain| gain.is_some()),
                *i,
            )),
            Ok(_) => None,
            Err(error) => {
                if invalid_keys < 3 {
                    eprintln!("Auto Mix skipped {:?}: {error}", t.title);
                }
                invalid_keys += 1;
                None
            }
        })
        .collect();
    if invalid_keys > 3 {
        eprintln!(
            "Auto Mix skipped {} additional invalid key records",
            invalid_keys - 3
        );
    }
    // Musical fit and explicit preferences remain authoritative. Among equal
    // matches, avoid an unnecessary on-load measurement before the next mix.
    scored.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    scored
        .into_iter()
        .map(|(cost, _, index)| (cost, index))
        .collect()
}
#[derive(Debug, Clone, Serialize)]
pub struct Progression {
    pub arc: ArcShape,
    pub start: f64,
    pub target: f64,
    pub total: u32,
    pub completed: u32,
    pub hold: bool,
}
impl Progression {
    pub fn new(start: f64, target: f64, total: u32, hold: bool) -> Result<Self, String> {
        if !start.is_finite()
            || !target.is_finite()
            || !(1. ..=10.).contains(&start)
            || !(1. ..=10.).contains(&target)
            || !(1..=100).contains(&total)
        {
            return Err("Energy must be 1–10 and progression 1–100 transitions".into());
        }
        Ok(Self {
            arc: ArcShape::Linear,
            start,
            target,
            total,
            completed: 0,
            hold,
        })
    }
    pub fn with_arc(mut self, arc: ArcShape) -> Result<Self, String> {
        if !arc.valid() {
            return Err("Invalid energy arc".into());
        }
        self.arc = arc;
        Ok(self)
    }
    pub fn next(&self) -> f64 {
        let step = (self.completed + 1).min(self.total) as f64;
        let progress = step / self.total as f64;
        let linear = self.start + (self.target - self.start) * progress;
        match self.arc {
            ArcShape::Linear => linear,
            ArcShape::Wave {
                amplitude,
                period_transitions,
            } => (linear
                + amplitude
                    * (std::f64::consts::TAU * step / period_transitions.max(1) as f64).sin())
            .clamp(1., 10.),
            ArcShape::WarmupPeakCooldown {
                peak_fraction,
                peak_energy,
                end_energy,
            } => {
                if progress <= peak_fraction {
                    self.start + (peak_energy - self.start) * progress / peak_fraction
                } else {
                    peak_energy
                        + (end_energy - peak_energy) * (progress - peak_fraction)
                            / (1. - peak_fraction)
                }
            }
        }
    }
    pub fn remaining(&self) -> u32 {
        self.total.saturating_sub(self.completed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn repeat_track(path: &str, title: &str, hash: &str) -> Track {
        let mut preparation = Preparation::default();
        preparation
            .extensions
            .insert("artist".into(), serde_json::json!("Artist"));
        preparation
            .extensions
            .insert("title".into(), serde_json::json!(title));
        preparation
            .extensions
            .insert("audio_sha256".into(), serde_json::json!(hash));
        Track {
            path: path.into(),
            title: title.into(),
            preparation,
        }
    }
    #[test]
    fn playing_identity_is_never_relaxed_into_another_index_or_edit() {
        let playlist = Settings::default().playlists.remove(0);
        let tracks = vec![
            repeat_track("one.mp3", "Song (Radio Edit)", &"a".repeat(64)),
            repeat_track("one.mp3", "Song (Radio Edit)", &"a".repeat(64)),
            repeat_track("copy.mp3", "Different metadata", &"a".repeat(64)),
            repeat_track("edit.mp3", "Song (Extended Mix)", &"b".repeat(64)),
        ];
        assert_eq!(choose(&playlist, &tracks, Some(0), &[], None, 0), None);
        assert_eq!(
            choose_with_snapshot(
                &playlist,
                &tracks,
                None,
                &[],
                None,
                0,
                Some(&tracks[0].preparation)
            ),
            None
        );
    }
    #[test]
    fn recent_identity_covers_another_edit_when_alternatives_exist() {
        let playlist = Settings::default().playlists.remove(0);
        let tracks = vec![
            repeat_track("old.mp3", "Song (Radio Edit)", &"a".repeat(64)),
            repeat_track("edit.mp3", "Song (Extended Mix)", &"b".repeat(64)),
            repeat_track("next.mp3", "Another song", &"c".repeat(64)),
        ];
        assert_eq!(
            ranked_with_snapshot(
                &playlist,
                &tracks,
                Some(0),
                &[song_id(&tracks[0])],
                None,
                None
            ),
            vec![2]
        );
    }
    #[test]
    fn f07_arcs_advance_only_on_completed_handoffs_and_legacy_defaults() {
        let legacy: EnergyPlan =
            serde_json::from_str(r#"{"target":5.0,"transitions":4,"hold":false}"#).unwrap();
        assert!(matches!(legacy.arc, ArcShape::Linear));
        let mut p = Progression::new(2., 5., 4, false)
            .unwrap()
            .with_arc(ArcShape::WarmupPeakCooldown {
                peak_fraction: 0.5,
                peak_energy: 9.,
                end_energy: 3.,
            })
            .unwrap();
        assert_eq!(p.next(), 5.5);
        assert_eq!(p.next(), 5.5);
        p.completed = 1;
        assert_eq!(p.next(), 9.);
        p.completed = 3;
        assert_eq!(p.next(), 3.);
    }
    #[test]
    fn equal_musical_matches_prefer_saved_loudness_without_changing_preparation() {
        let tracks = vec![
            Track {
                path: "unprepared.wav".into(),
                title: "Unprepared".into(),
                preparation: Preparation::default(),
            },
            Track {
                path: "prepared.wav".into(),
                title: "Prepared".into(),
                preparation: {
                    let mut p = Preparation::default();
                    p.extensions.insert(
                        "loudness".into(),
                        serde_json::json!({
                            "integrated_lufs": -20., "true_peak_dbtp": -2., "lra_lu": 3.
                        }),
                    );
                    p
                },
            },
        ];
        let before: Vec<_> = tracks.iter().map(|t| t.preparation.clone()).collect();
        let mut profile = Settings::default().playlists.remove(0);
        assert_eq!(choose(&profile, &tracks, None, &[], None, 0), Some(1));
        profile.preferred.push(song_id(&tracks[0]));
        assert_eq!(choose(&profile, &tracks, None, &[], None, 0), Some(0));
        assert_eq!(
            tracks
                .iter()
                .map(|t| t.preparation.clone())
                .collect::<Vec<_>>(),
            before
        );
    }

    #[test]
    fn hype_selection_scores_the_drop_it_will_actually_play() {
        let make = |name: &str, opening: f64, peak: f64| {
            let mut preparation = Preparation::default();
            preparation.extensions.insert("energy_profile".into(), serde_json::json!({
                "version":2,"duration":160.,"step":2.,
                "curve":([vec![opening;40],vec![peak;30],vec![0.2;10]].concat()),
                "sections":[{"id":"intro","name":"Intro","start":0.,"end":80.,"energy":opening},{"id":"drop","name":"Strong","start":80.,"end":140.,"energy":peak},{"id":"tail","name":"Tail","start":140.,"end":160.,"energy":0.2}]
            }));
            Track {
                path: name.into(),
                title: name.into(),
                preparation,
            }
        };
        let tracks = vec![
            make("wrong-drop.wav", 0.8, 1.),
            make("matched-drop.wav", 0.2, 0.8),
        ];
        let saved: Vec<_> = tracks.iter().map(|t| t.preparation.clone()).collect();
        let mut profile = Settings::default().playlists.remove(0);
        profile.style = Style::Hype;
        assert_eq!(choose(&profile, &tracks, None, &[], Some(8.2), 0), Some(1));
        assert_eq!(
            tracks
                .iter()
                .map(|t| t.preparation.clone())
                .collect::<Vec<_>>(),
            saved
        );
    }
    #[test]
    fn legacy_raw_sections_cannot_win_a_normalized_entry_comparison() {
        let make = |name: &str, version: u32, section: f64, average: f64| {
            let mut preparation = Preparation {
                bpm: Some(120.),
                harmonic_key: Some("8A".into()),
                cue_out: Some(60.),
                analysis: Some(crate::preparation::AnalysisInfo {
                    engine: if version == 1 {
                        "amp-prep-heuristic-5"
                    } else {
                        "amp-prep-heuristic-6"
                    }
                    .into(),
                    duration: 60.,
                    tempo_confidence: 1.,
                    key_confidence: 1.,
                    reviewed: false,
                }),
                ..Default::default()
            };
            preparation
                .extensions
                .insert("energy".into(), serde_json::json!(average));
            if version == 2 {
                preparation
                    .extensions
                    .insert("perceptual_energy".into(), serde_json::json!(average));
            }
            preparation.extensions.insert("energy_profile".into(),serde_json::json!({"version":version,"duration":60.,"step":2.,"curve":[],"sections":[{"id":"main","name":"Main","start":0.,"end":60.,"energy":section}]}));
            Track {
                path: name.into(),
                title: name.into(),
                preparation,
            }
        };
        let tracks = vec![
            make("playing.wav", 2, 0.8, 0.8),
            make("raw.wav", 1, 0.8, 0.1),
            make("normalized.wav", 2, 0.7, 0.1),
        ];
        let saved = tracks
            .iter()
            .map(|track| track.preparation.clone())
            .collect::<Vec<_>>();
        let playlist = Settings::default().playlists.remove(0);
        let ranked = ranked_candidates(
            &playlist,
            &tracks,
            Some(0),
            &[],
            None,
            RankingContext {
                preparation: Some(&tracks[0].preparation),
                outgoing_energy: Some(0.8),
                outgoing_position: None,
                entry_plan: None,
                learning: None,
            },
        );
        assert_eq!(
            ranked[0].1, 2,
            "A raw legacy number must not look like a normalized exact match"
        );
        assert!(crate::energy_profile::read(&tracks[1].preparation).is_some());
        assert_eq!(
            tracks
                .iter()
                .map(|track| track.preparation.clone())
                .collect::<Vec<_>>(),
            saved
        );
    }

    #[test]
    fn selection_uses_entry_section_energy_instead_of_only_song_average() {
        let make = |name: &str, average: f64, local: f64| {
            let mut p = Preparation {
                bpm: Some(120.),
                cue_out: Some(60.),
                ..Default::default()
            };
            p.extensions
                .insert("energy".into(), serde_json::json!(average));
            p.extensions.insert("energy_profile".into(),serde_json::json!({"version":2,"duration":60.,"step":2.,"curve":[local],"sections":[{"id":"one","name":"Main","start":0.,"end":60.,"energy":local}]}));
            Track {
                path: name.into(),
                title: name.into(),
                preparation: p,
            }
        };
        let tracks = vec![
            make("current.wav", 0.8, 0.8),
            make("matched-section.wav", 0.1, 0.8),
            make("wrong-section.wav", 0.8, 0.1),
        ];
        // Real analyzed tracks have this field; it must not shadow the selected
        // entry section as it did when ranking rewrote only legacy `energy`.
        let mut tracks = tracks;
        for track in &mut tracks {
            track
                .preparation
                .extensions
                .insert("perceptual_energy".into(), serde_json::json!(0.5));
        }
        let saved = tracks
            .iter()
            .map(|t| t.preparation.clone())
            .collect::<Vec<_>>();
        let profile = Settings::default().playlists.remove(0);
        assert_eq!(
            choose(&profile, &tracks, Some(0), &[], Some(8.2), 0),
            Some(1)
        );
        assert_eq!(
            tracks
                .iter()
                .map(|t| t.preparation.clone())
                .collect::<Vec<_>>(),
            saved
        );
    }
    #[test]
    fn selection_does_not_rank_an_unreachable_late_energy_section() {
        let make = |name: &str, early: f64, late: f64| {
            let mut preparation = Preparation {
                cue_out: Some(150.),
                ..Default::default()
            };
            preparation.extensions.insert(
                "energy_profile".into(),
                serde_json::json!({
                    "version":2,"duration":150.,"step":1.,"curve":[],"sections":[
                        {"id":"early","name":"Early","start":0.,"end":132.,"energy":early},
                        {"id":"late","name":"Late","start":132.,"end":150.,"energy":late}
                    ]
                }),
            );
            Track {
                path: name.into(),
                title: name.into(),
                preparation,
            }
        };
        let tracks = vec![
            make("late-match.wav", 0.2, 0.9),
            make("early-match.wav", 0.8, 0.8),
        ];
        let profile = Settings::default().playlists.remove(0);
        // The .9 outro is outside the automatic entry horizon; .8 is the
        // closest energy that can actually be used when loading the next song.
        assert_eq!(choose(&profile, &tracks, None, &[], Some(9.1), 0), Some(1));
    }
    #[test]
    fn selection_scores_saved_entry_when_no_early_section_is_available() {
        let mut unreachable = Preparation {
            cue_out: Some(150.),
            ..Default::default()
        };
        unreachable
            .extensions
            .insert("energy".into(), serde_json::json!(0.9));
        unreachable.extensions.insert(
            "energy_profile".into(),
            serde_json::json!({
                "version":2,"duration":150.,"step":1.,"curve":[0.2],"sections":[
                    {"id":"late","name":"Late","start":80.,"end":150.,"energy":0.9}
                ]
            }),
        );
        let mut available = unreachable.clone();
        available.extensions.insert(
            "energy_profile".into(),
            serde_json::json!({
                "version":2,"duration":150.,"step":1.,"curve":[0.8],"sections":[
                    {"id":"early","name":"Early","start":0.,"end":150.,"energy":0.8}
                ]
            }),
        );
        let tracks = vec![
            Track {
                path: "unreachable.wav".into(),
                title: "Unreachable".into(),
                preparation: unreachable,
            },
            Track {
                path: "available.wav".into(),
                title: "Available".into(),
                preparation: available,
            },
        ];
        let saved = tracks[0].preparation.clone();
        assert_eq!(
            crate::energy_profile::automatic_entry(&saved, 0.9, 8.),
            None
        );
        let profile = Settings::default().playlists.remove(0);
        assert_eq!(choose(&profile, &tracks, None, &[], Some(9.1), 0), Some(1));
        assert_eq!(tracks[0].preparation, saved);
    }
    #[test]
    fn selection_scores_saved_entry_when_automatic_section_selection_is_protected() {
        let mut protected = Preparation {
            cue_out: Some(150.),
            ..Default::default()
        };
        protected.extensions.insert(
            "energy_profile".into(),
            serde_json::json!({
                "version":2,"duration":150.,"step":1.,"curve":[],"sections":[
                    {"id":"saved","name":"Saved entry","start":0.,"end":16.,"energy":0.2},
                    {"id":"strong","name":"Strong","start":16.,"end":150.,"energy":0.9}
                ]
            }),
        );
        let mut playable = Preparation {
            cue_out: Some(150.),
            ..Default::default()
        };
        playable.extensions.insert(
            "energy_profile".into(),
            serde_json::json!({
                "version":2,"duration":150.,"step":1.,"curve":[],"sections":[
                    {"id":"main","name":"Main","start":0.,"end":150.,"energy":0.8}
                ]
            }),
        );
        let profile = Settings::default().playlists.remove(0);
        for protection in ["manual_override", "manual_cue", "reviewed", "disabled"] {
            let mut preparation = protected.clone();
            // Explicit section-mixing opt-in must not bypass the desktop's
            // existing protection for manual cues or reviewed preparation.
            preparation
                .extensions
                .insert("energy_section_mixing".into(), serde_json::json!(true));
            match protection {
                "manual_override" => preparation.manual_override = true,
                "manual_cue" => preparation.manual_cues.push(crate::preparation::Cue {
                    id: "saved".into(),
                    kind: "hot".into(),
                    seconds: 0.,
                    ..Default::default()
                }),
                "reviewed" => {
                    preparation.analysis = Some(crate::preparation::AnalysisInfo {
                        engine: "fixture".into(),
                        duration: 150.,
                        tempo_confidence: 0.,
                        key_confidence: 0.,
                        reviewed: true,
                    })
                }
                _ => {
                    preparation
                        .extensions
                        .insert("energy_section_mixing".into(), serde_json::json!(false));
                }
            }
            let tracks = vec![
                Track {
                    path: "protected.wav".into(),
                    title: "Protected".into(),
                    preparation,
                },
                Track {
                    path: "playable.wav".into(),
                    title: "Playable".into(),
                    preparation: playable.clone(),
                },
            ];
            let saved = tracks[0].preparation.clone();
            assert_eq!(
                crate::energy_profile::automatic_entry(&saved, 0.9, 8.),
                None,
                "{protection}"
            );
            assert_eq!(
                choose(&profile, &tracks, None, &[], Some(9.1), 0),
                Some(1),
                "{protection}"
            );
            assert_eq!(tracks[0].preparation, saved);
        }
    }
    #[test]
    fn curated_membership_survives_catalog_changes_until_applied() {
        let track = |path: &str| Track {
            path: path.into(),
            title: path.into(),
            preparation: Default::default(),
        };
        let first = track("first.wav");
        let added = track("added.wav");
        let mut playlist = Settings::default().playlists.remove(0);
        assert!(eligible(&playlist, &added));

        playlist.curated_tracks = Some(playlist.proposed_membership(std::slice::from_ref(&first)));
        let saved = serde_json::to_vec(&playlist).unwrap();
        let mut restored: SmartPlaylist = serde_json::from_slice(&saved).unwrap();
        assert!(eligible(&restored, &first));
        assert!(!eligible(&restored, &added));

        let proposal = restored.proposed_membership(&[first.clone(), added.clone()]);
        assert!(proposal.contains(&song_id(&added)));
        assert!(!eligible(&restored, &added));
        restored.curated_tracks = Some(proposal);
        assert!(eligible(&restored, &added));
        restored.excluded.push(song_id(&added));
        assert!(!eligible(&restored, &added));
        restored.curated_tracks = Some(Default::default());
        assert!(!eligible(&restored, &first));
    }

    #[test]
    fn allow_exclude_and_recent_fallback_are_enforced() {
        let tracks = vec![
            Track {
                path: "a.wav".into(),
                title: "A".into(),
                preparation: Default::default(),
            },
            Track {
                path: "b.wav".into(),
                title: "B".into(),
                preparation: Default::default(),
            },
        ];
        let mut p = Settings::default().playlists.remove(0);
        p.restrict_allowed = true;
        assert!(choose(&p, &tracks, None, &[], None, 0).is_none());
        p.allowed.push(song_id(&tracks[1]));
        assert_eq!(choose(&p, &tracks, None, &[], None, 0), Some(1));
        p.excluded.push(song_id(&tracks[1]));
        assert!(choose(&p, &tracks, None, &[], None, 0).is_none());
        p.excluded.clear();
        let recent = vec![song_id(&tracks[1])];
        p.fallback = Fallback::Stop;
        assert!(choose(&p, &tracks, None, &recent, None, 0).is_none());
        p.fallback = Fallback::RelaxRecent;
        assert_eq!(choose(&p, &tracks, None, &recent, None, 0), Some(1));
    }
    #[test]
    fn saved_folder_rules_use_portable_separators() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Settings::default();
        s.playlists[0].folders = vec![PathBuf::from("Music\\Sets")];
        s.save(d.path()).unwrap();
        let text = std::fs::read_to_string(d.path().join("ampdj/smart-playlists.json")).unwrap();
        assert!(text.contains("Music/Sets"));
        Settings::load(d.path()).unwrap().validate().unwrap();
    }
    #[test]
    fn energy_changes_only_advance_with_completed_transitions() {
        let mut p = Progression::new(9., 3., 3, true).unwrap();
        assert_eq!(p.next(), 7.);
        p.completed += 1;
        assert_eq!(p.next(), 5.);
        p.completed += 1;
        assert_eq!(p.next(), 3.);
        assert_eq!(p.remaining(), 1);
    }
    #[test]
    fn defaults_are_editable_and_ids_survive_serialization() {
        let mut s = Settings::default();
        s.playlists[0].name = "Awards".into();
        s.validate().unwrap();
        let b = serde_json::to_vec(&s).unwrap();
        let v: Settings = serde_json::from_slice(&b).unwrap();
        assert_eq!(v.playlists[0].id, "demo");
    }
    #[test]
    fn performance_selection_uses_loaded_snapshot_after_shared_update() {
        let p = Settings::default().playlists.pop().unwrap();
        let track = |name: &str, bpm| Track {
            path: name.into(),
            title: name.into(),
            preparation: Preparation {
                bpm: Some(bpm),
                ..Default::default()
            },
        };
        let tracks = vec![
            track("playing.wav", 128.),
            track("old-match.wav", 120.),
            track("new-match.wav", 128.),
        ];
        let snapshot = Preparation {
            bpm: Some(120.),
            ..Default::default()
        };
        assert_eq!(choose(&p, &tracks, Some(0), &[], None, 0), Some(2));
        assert_eq!(
            choose_with_snapshot(&p, &tracks, Some(0), &[], None, 0, Some(&snapshot)),
            Some(1)
        );
    }
}

#[cfg(test)]
mod portable_playlist_tests {
    use super::*;
    #[test]
    fn roundtrip_all_rules_and_new_identity() {
        let root = tempfile::tempdir().unwrap();
        let mut p = Settings::default().playlists.remove(0);
        p.name = "Portable mix".into();
        p.style = Style::Hype;
        p.genres = vec!["Rock".into(), "R&B".into()];
        p.folders = vec!["Dance/House".into()];
        p.restrict_folders = true;
        p.allowed = vec!["song_allowed".into()];
        p.restrict_allowed = true;
        p.excluded = vec!["song_excluded".into()];
        p.preferred = vec!["song_preferred".into()];
        p.recognition_song = Some("song_recognition".into());
        p.target_energy = Some(8.);
        p.recent_repeat = 17;
        p.fallback = Fallback::Stop;
        p.use_manual_cues = false;
        p.energy_progression = Some(EnergyPlan {
            arc: ArcShape::Linear,
            target: 9.,
            transitions: 6,
            hold: true,
        });
        let bytes = SmartPlaylistExport::encode(&p, root.path()).unwrap();
        let imported = SmartPlaylistExport::decode(&bytes, root.path()).unwrap();
        assert_ne!(p.id, imported.id);
        assert!(!imported.source_unavailable);
        let mut actual = serde_json::to_value(imported).unwrap();
        let mut expected = serde_json::to_value(p).unwrap();
        for key in ["id", "source_library", "source_root_hint"] {
            actual.as_object_mut().unwrap().remove(key);
            expected.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(actual, expected);
        assert!(bytes.len() < 4096);
    }
    #[test]
    fn unavailable_import_retains_settings_and_blocks_unrelated_music() {
        let source = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let p = Settings::default().playlists.remove(0);
        let bytes = SmartPlaylistExport::encode(&p, source.path()).unwrap();
        let imported = SmartPlaylistExport::decode(&bytes, other.path()).unwrap();
        assert!(imported.source_unavailable);
        let cached: SmartPlaylist =
            serde_json::from_slice(&serde_json::to_vec(&imported).unwrap()).unwrap();
        assert!(cached.source_unavailable);
        assert_eq!(imported.name, p.name);
        let t = Track {
            path: "song.mp3".into(),
            title: "song".into(),
            preparation: Preparation::default(),
        };
        assert!(!eligible(&imported, &t));
        let mut settings = Settings {
            sync: None,
            version: 1,
            playlists: vec![imported],
        };
        settings.save(other.path()).unwrap();
        settings = Settings::load(other.path()).unwrap();
        assert!(settings.playlists[0].source_unavailable);
        settings.resolve_sources(source.path());
        assert!(eligible(&settings.playlists[0], &t));
    }
    #[test]
    fn rejects_unsupported_unsafe_and_oversized_packages() {
        let root = tempfile::tempdir().unwrap();
        let p = Settings::default().playlists.remove(0);
        let bytes = SmartPlaylistExport::encode(&p, root.path()).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        for field in ["../outside", "C:\\music", "/music", "..\\outside"] {
            let mut invalid = value.clone();
            invalid["playlist"]["folders"] = serde_json::json!([field]);
            assert!(
                SmartPlaylistExport::decode(&serde_json::to_vec(&invalid).unwrap(), root.path())
                    .is_err()
            );
        }
        let mut future = value;
        future["version"] = 99.into();
        assert!(
            SmartPlaylistExport::decode(&serde_json::to_vec(&future).unwrap(), root.path())
                .is_err()
        );
        assert!(SmartPlaylistExport::decode(b"not a playlist", root.path()).is_err());
        assert!(
            SmartPlaylistExport::decode(
                &vec![b' '; SmartPlaylistExport::MAX_BYTES as usize + 1],
                root.path()
            )
            .is_err()
        );
    }
    #[test]
    fn duplicate_imports_are_independent_and_share_identity_survives_relocation() {
        let source = tempfile::tempdir().unwrap();
        let relocated = tempfile::tempdir().unwrap();
        let p = Settings::default().playlists.remove(0);
        let bytes = SmartPlaylistExport::encode(&p, source.path()).unwrap();
        std::fs::create_dir_all(relocated.path().join("ampdj")).unwrap();
        std::fs::copy(
            source.path().join("ampdj/library.json"),
            relocated.path().join("ampdj/library.json"),
        )
        .unwrap();
        let a = SmartPlaylistExport::decode(&bytes, relocated.path()).unwrap();
        let b = SmartPlaylistExport::decode(&bytes, relocated.path()).unwrap();
        assert_ne!(a.id, b.id);
        assert!(!a.source_unavailable);
    }
}

/// Equal-power bus gains shared by AMP DJ and Smart Radio.
pub fn crossfade_weights(position: f32) -> [f32; 2] {
    let phase = position.clamp(0., 1.) * std::f32::consts::FRAC_PI_2;
    [phase.cos(), phase.sin()]
}
