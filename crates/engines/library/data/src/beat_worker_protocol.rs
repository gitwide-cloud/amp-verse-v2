//! Host-side validation for explicitly selected optional beat workers. No inference or IO.
use serde::{Deserialize, Serialize};

const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_FRAMES: usize = 30_000;
#[derive(Clone)]
pub struct JobIdentity {
    pub job_id: String,
    /// Fingerprint of the actual worker input, which may be a decoded snapshot.
    pub source_sha256: String,
    pub pack_sha256: String,
    pub base_revision_sha256: String,
}
#[derive(Clone)]
pub struct ModelIdentity {
    pub model_sha256: String,
    pub runtime_sha256: String,
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum MemoryLimit {
    #[serde(rename = "linux-address-space-bytes")]
    LinuxAddressSpace,
    #[serde(rename = "windows-job-commit-bytes")]
    WindowsJobCommit,
}
pub struct Expected {
    pub job: JobIdentity,
    pub model: ModelIdentity,
    pub samples: usize,
    pub channels: usize,
    pub memory_limit: MemoryLimit,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Threads {
    intra: u32,
    inter: u32,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    protocol: u32,
    operation: String,
    engine: String,
    job_id: String,
    source_sha256: String,
    base_revision_sha256: String,
    pack_sha256: String,
    model_sha256: String,
    runtime_sha256: String,
    provider: String,
    telemetry: bool,
    threads: Threads,
    source_rate: u32,
    channels: usize,
    samples: usize,
    duration: f64,
    frames: usize,
    chunks: usize,
    median_bpm: Option<f64>,
    beats: Vec<f64>,
    downbeats: Vec<f64>,
    confidence: Option<f64>,
    meter: Option<u32>,
    reviewed: bool,
    elapsed_seconds: f64,
    peak_rss_bytes: u64,
    memory_limit_mib: u32,
    memory_limit_kind: MemoryLimit,
    deadline_seconds: u32,
}
/// Can only be constructed by validating a bounded worker response.
/// A display tempo is not a verified downbeat/meter or permission to replace a grid.
pub struct Validated {
    wire: Wire,
}
impl Validated {
    pub fn beats(&self) -> &[f64] {
        &self.wire.beats
    }
    pub fn downbeats(&self) -> &[f64] {
        &self.wire.downbeats
    }
    pub fn median_bpm(&self) -> Option<f64> {
        self.wire.median_bpm
    }
    pub fn proposal(&self) -> Result<serde_json::Value, String> {
        serde_json::to_value(&self.wire).map_err(|e| e.to_string())
    }
}
fn hexadecimal(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}
fn median_bpm(beats: &[f64]) -> Option<f64> {
    let mut gaps: Vec<_> = beats.windows(2).map(|p| p[1] - p[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let middle = gaps.len() / 2;
    let gap = if gaps.len().is_multiple_of(2) {
        (*gaps.get(middle)? + *gaps.get(middle.checked_sub(1)?)?) / 2.
    } else {
        *gaps.get(middle)?
    };
    let bpm = 60. / gap;
    (40. ..=300.).contains(&bpm).then_some(bpm)
}
fn sequence(values: &[f64], duration: f64) -> bool {
    values.len() <= MAX_FRAMES
        && values
            .iter()
            .all(|v| v.is_finite() && *v >= 0. && *v <= duration)
        && values.windows(2).all(|p| p[1] > p[0])
}
/// Bounded events for visual/metronome comparison only. This is deliberately a
/// different type from `Validated`: it cannot authorize an active playback grid.
pub struct Preview {
    duration: f64,
    beats: Vec<f64>,
    downbeats: Vec<f64>,
}
impl Preview {
    /// Transfer geometry for an already authorized host consumer. This method
    /// itself does not establish review or source identity.
    pub(crate) fn into_event_clock(
        self,
    ) -> Result<amp_dj_policy::source_timing::EventClock, String> {
        amp_dj_policy::source_timing::EventClock::new(
            self.duration,
            self.beats,
            self.downbeats,
            None,
        )
    }
    pub fn from_proposal(value: &serde_json::Value) -> Result<Self, String> {
        let duration = value["duration"]
            .as_f64()
            .filter(|v| v.is_finite() && *v > 0. && *v <= 600.)
            .ok_or("Alternative grid has no valid duration")?;
        let events = |name: &str| -> Result<Vec<f64>, String> {
            let array = value[name]
                .as_array()
                .filter(|v| v.len() <= MAX_FRAMES)
                .ok_or_else(|| format!("Alternative {name} list is missing or too large"))?;
            let values = array
                .iter()
                .map(|v| {
                    v.as_f64()
                        .ok_or_else(|| format!("Alternative {name} contains a nonnumeric time"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if !sequence(&values, duration) {
                return Err(format!(
                    "Alternative {name} are unordered or outside the song"
                ));
            }
            Ok(values)
        };
        Ok(Self {
            duration,
            beats: events("beats")?,
            downbeats: events("downbeats")?,
        })
    }
    pub fn duration(&self) -> f64 {
        self.duration
    }
    pub fn beat_count(&self) -> usize {
        self.beats.len()
    }
    pub fn downbeat_count(&self) -> usize {
        self.downbeats.len()
    }
    pub fn visible_beats(&self, start: f64, end: f64) -> &[f64] {
        window(&self.beats, start, end)
    }
    pub fn visible_downbeats(&self, start: f64, end: f64) -> &[f64] {
        window(&self.downbeats, start, end)
    }
    /// Audition exactly the observed events, without periodic extrapolation or
    /// an assumed meter. Safe on the sample clock: no allocation, locks or IO.
    pub fn click(&self, seconds: f64) -> f32 {
        if !seconds.is_finite()
            || !(0. ..=self.duration).contains(&seconds)
            || self.beats.is_empty()
        {
            return 0.;
        }
        let previous = |events: &[f64]| {
            events
                .partition_point(|event| *event <= seconds)
                .checked_sub(1)
                .map(|index| events[index])
        };
        let beat = previous(&self.beats);
        let downbeat = previous(&self.downbeats);
        let (event, strong) = match (beat, downbeat) {
            (Some(beat), Some(downbeat)) if downbeat >= beat => (downbeat, true),
            (Some(beat), _) => (beat, false),
            (None, Some(downbeat)) => (downbeat, true),
            (None, None) => return 0.,
        };
        crate::grid_review::click_tone(seconds - event, strong)
    }
}
fn window(values: &[f64], start: f64, end: f64) -> &[f64] {
    if !start.is_finite() || !end.is_finite() || end < start {
        return &[];
    }
    let first = values.partition_point(|v| *v < start);
    let last = values.partition_point(|v| *v <= end);
    &values[first..last]
}
/// `expected` comes from the host's pending job and verified pack, never this response.
/// Original compressed audio identity and current preparation/lease are checked by
/// the publication transaction; worker-input identity alone cannot authorize a write.
pub fn validate(bytes: &[u8], expected: &Expected) -> Result<Validated, String> {
    if bytes.is_empty() || bytes.len() > MAX_RESPONSE {
        return Err("Beat worker response exceeds its bound".into());
    }
    if !hexadecimal(&expected.job.job_id, 32)
        || [
            &expected.job.source_sha256,
            &expected.job.pack_sha256,
            &expected.job.base_revision_sha256,
            &expected.model.model_sha256,
            &expected.model.runtime_sha256,
        ]
        .iter()
        .any(|v| !hexadecimal(v, 64))
        || !(513..MAX_FRAMES * 441).contains(&expected.samples)
        || !(1..=2).contains(&expected.channels)
    {
        return Err("Invalid pending beat job identity or input shape".into());
    }
    let wire: Wire =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid beat worker response: {e}"))?;
    if wire.protocol != 1
        || wire.operation != "beat-events"
        || wire.engine != "amp-prep-structure-1"
        || wire.job_id != expected.job.job_id
        || wire.source_sha256 != expected.job.source_sha256
        || wire.pack_sha256 != expected.job.pack_sha256
        || wire.base_revision_sha256 != expected.job.base_revision_sha256
        || wire.model_sha256 != expected.model.model_sha256
        || wire.runtime_sha256 != expected.model.runtime_sha256
    {
        return Err("Beat worker response belongs to another job, source, revision or pack".into());
    }
    let duration = expected.samples as f64 / 22050.;
    let frames = expected.samples / 441 + 1;
    if wire.provider != "cpu"
        || wire.telemetry
        || wire.threads.intra != 2
        || wire.threads.inter != 1
        || wire.source_rate != 22050
        || wire.samples != expected.samples
        || wire.channels != expected.channels
        || !wire.duration.is_finite()
        || (wire.duration - duration).abs() > 1e-9
        || wire.frames != frames
        || wire.chunks != frames.div_ceil(1488)
        || wire.confidence.is_some()
        || wire.meter.is_some()
        || wire.reviewed
    {
        return Err("Beat worker provider, geometry or unreviewed status differs".into());
    }
    if !sequence(&wire.beats, duration) || !sequence(&wire.downbeats, duration) {
        return Err("Beat worker events are nonfinite, unordered or outside the source".into());
    }
    match (wire.median_bpm, median_bpm(&wire.beats)) {
        (Some(actual), Some(expected))
            if actual.is_finite() && (actual - expected).abs() <= 1e-9 => {}
        (None, None) => (),
        _ => return Err("Beat worker display tempo disagrees with its events".into()),
    }
    if wire.memory_limit_mib != 2048
        || wire.memory_limit_kind != expected.memory_limit
        || wire.deadline_seconds != 120
        || !wire.elapsed_seconds.is_finite()
        || !(0. ..120.).contains(&wire.elapsed_seconds)
        || wire.peak_rss_bytes == 0
    {
        return Err("Beat worker resource receipt differs".into());
    }
    Ok(Validated { wire })
}
#[cfg(test)]
#[path = "beat_worker_protocol/tests.rs"]
mod tests;
