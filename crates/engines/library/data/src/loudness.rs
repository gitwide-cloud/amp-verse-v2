//! Offline BS.1770 metadata and session-only gain. No sidecars are written here.
#[path = "loudness_settings.rs"]
pub mod settings;
use crate::Preparation;
use serde::{Deserialize, Serialize};
#[cfg(feature = "playback")]
#[path = "loudness_probe.rs"]
pub mod probe;
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Loudness {
    pub integrated_lufs: f64,
    pub true_peak_dbtp: f64,
    pub lra_lu: f64,
}
impl Loudness {
    pub fn valid(self) -> bool {
        self.integrated_lufs.is_finite()
            && self.true_peak_dbtp.is_finite()
            && self.lra_lu.is_finite()
            && self.lra_lu >= 0.
    }
}
pub fn read(p: &Preparation) -> Option<Loudness> {
    serde_json::from_value::<Loudness>(p.extensions.get("loudness")?.clone())
        .ok()
        .filter(|l| l.valid())
}
pub const DEFAULT_TARGET_LUFS: f64 = -14.;
pub const MAX_BOOST_DB: f64 = 9.;
pub const MIX_FIELD: &str = "mix_loudness";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MixLoudness {
    pub version: u32,
    #[serde(flatten)]
    pub loudness: Loudness,
    pub ranges: Vec<[f64; 2]>,
}
impl MixLoudness {
    pub fn valid(&self) -> bool {
        self.version == 1
            && self.loudness.valid()
            && !self.ranges.is_empty()
            && self.ranges.len() <= 128
            && self.ranges.iter().enumerate().all(|(i, r)| {
                r[0].is_finite()
                    && r[1].is_finite()
                    && r[0] >= 0.
                    && r[1] > r[0]
                    && r[1] <= 21600.
                    && (i == 0 || r[0] >= self.ranges[i - 1][1])
            })
    }
}
pub fn playback_loudness(p: &Preparation) -> Option<Loudness> {
    if let Some(value) = p.extensions.get(MIX_FIELD) {
        let measured: MixLoudness = serde_json::from_value(value.clone()).ok()?;
        return measured.valid().then_some(measured.loudness);
    }
    read(p)
}
/// Manual deck trims are applied separately. This target is shared by all callers.
pub fn gain_db(p: &Preparation, target_lufs: f64) -> Result<Option<f32>, String> {
    if !target_lufs.is_finite() || !(-24. ..=-9.).contains(&target_lufs) {
        return Err("Playback loudness target must be between -24 and -9 LUFS".into());
    }
    Ok(playback_loudness(p)
        .map(|l| (target_lufs - l.integrated_lufs).clamp(-12., MAX_BOOST_DB) as f32))
}
pub fn auto_gain_db(p: &Preparation) -> f32 {
    // Unknown loudness remains unknown in metadata, never a fabricated measurement.
    gain_db(p, DEFAULT_TARGET_LUFS).ok().flatten().unwrap_or(0.)
}
/// Sample the upper half by duration, ranked by section energy (at most 120
/// seconds / 128 intervals). Preserve original time order and expose the ranges.
pub fn main_ranges(profile: &crate::energy_profile::Profile) -> Result<Vec<[f64; 2]>, String> {
    profile.validate()?;
    if !profile.normalized() || profile.sections.is_empty() {
        return Err("Main-section loudness requires the normalized section profile".into());
    }
    let mut sections: Vec<_> = profile.sections.iter().collect();
    sections.sort_by(|a, b| {
        b.energy
            .total_cmp(&a.energy)
            .then(a.start.total_cmp(&b.start))
    });
    let mut remaining = profile
        .sections
        .iter()
        .map(|s| s.end - s.start)
        .sum::<f64>()
        / 2.;
    remaining = remaining.min(120.);
    let mut ranges = Vec::new();
    for s in sections {
        if remaining <= 0. || ranges.len() == 128 {
            break;
        }
        let duration = (s.end - s.start).min(remaining);
        ranges.push([s.start, s.start + duration]);
        remaining -= duration;
    }
    ranges.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut joined: Vec<[f64; 2]> = Vec::new();
    for r in ranges {
        if let Some(last) = joined.last_mut()
            && (last[1] - r[0]).abs() < 0.001
        {
            last[1] = r[1];
        } else {
            joined.push(r);
        }
    }
    Ok(joined)
}
pub fn measure_mix(
    path: &std::path::Path,
    profile: &crate::energy_profile::Profile,
) -> Result<MixLoudness, String> {
    let ranges = main_ranges(profile)?;
    let start = ranges.first().ok_or("No main sections to measure")?[0];
    let end = ranges.last().ok_or("No main sections to measure")?[1];
    let selection = ranges
        .iter()
        .map(|r| format!("gte(t,{})*lt(t,{})", r[0] - start, r[1] - start))
        .collect::<Vec<_>>()
        .join("+");
    let loudness = measure_filter(
        path,
        &format!("aselect='{selection}',asetpts=N/SR/TB,ebur128=peak=true:framelog=verbose"),
        Some([start, end]),
    )?;
    Ok(MixLoudness {
        version: 1,
        loudness,
        ranges,
    })
}
/// ffmpeg's EBU R128 meter implements gated BS.1770 loudness and oversampled peak.
/// Called only during explicit offline analysis, never from an audio callback.
pub fn measure(path: &std::path::Path) -> Result<Loudness, String> {
    measure_filter(path, "ebur128=peak=true:framelog=verbose", None)
}
fn measure_filter(
    path: &std::path::Path,
    filter: &str,
    range: Option<[f64; 2]>,
) -> Result<Loudness, String> {
    let mut command = crate::command("ffmpeg");
    command.args(["-nostdin", "-hide_banner", "-nostats", "-threads", "1"]);
    if let Some([start, end]) = range {
        command.args(["-ss", &start.to_string(), "-t", &(end - start).to_string()]);
    }
    let output = command
        .arg("-i")
        .arg(path)
        .args(["-vn", "-af", filter, "-f", "null", "-"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("Loudness measurement failed".into());
    }
    parse_meter(&output.stderr)
}
pub(super) fn parse_meter(bytes: &[u8]) -> Result<Loudness, String> {
    let result = meter_values(bytes)?;
    result
        .valid()
        .then_some(result)
        .ok_or_else(|| "Non-finite loudness (silence)".into())
}
pub(super) fn meter_values(bytes: &[u8]) -> Result<Loudness, String> {
    let text = String::from_utf8_lossy(bytes);
    let summary = text
        .rsplit("Summary:")
        .next()
        .ok_or("No loudness summary")?;
    let value = |label: &str| -> Option<f64> {
        summary.lines().map(str::trim).find_map(|line| {
            line.strip_prefix(label)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
    };
    Ok(Loudness {
        integrated_lufs: value("I:").ok_or("No integrated loudness")?,
        true_peak_dbtp: value("Peak:").ok_or("No true peak")?,
        lra_lu: value("LRA:").ok_or("No LRA")?,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn prepared(lufs: f64, peak: f64) -> Preparation {
        let mut p = Preparation::default();
        p.extensions.insert(
            "loudness".into(),
            serde_json::json!({
                "integrated_lufs":lufs,"true_peak_dbtp":peak,"lra_lu":2.
            }),
        );
        p
    }
    fn profile() -> crate::energy_profile::Profile {
        use crate::energy_profile::{Profile, Section};
        Profile {
            version: 2,
            duration: 32.,
            step: 1.,
            curve: vec![0.5; 32],
            sections: vec![
                Section {
                    id: "intro".into(),
                    name: "Intro".into(),
                    start: 0.,
                    end: 16.,
                    energy: 0.2,
                    ..Default::default()
                },
                Section {
                    id: "main".into(),
                    name: "Main".into(),
                    start: 16.,
                    end: 32.,
                    energy: 0.8,
                    ..Default::default()
                },
            ],
        }
    }
    #[test]
    fn main_section_measurement_wins_and_whole_song_metadata_stays_intact() {
        let mut p = prepared(-20., -1.);
        p.manual_override = true;
        p.cue_in = 12.;
        let original = p.clone();
        p.extensions.insert(
            MIX_FIELD.into(),
            serde_json::to_value(MixLoudness {
                version: 1,
                loudness: Loudness {
                    integrated_lufs: -15.,
                    true_peak_dbtp: -1.,
                    lra_lu: 2.,
                },
                ranges: vec![[16., 32.]],
            })
            .unwrap(),
        );
        assert_eq!(auto_gain_db(&p), 1.);
        assert_eq!(read(&p).unwrap().integrated_lufs, -20.);
        assert_eq!(p.manual_override, original.manual_override);
        assert_eq!(p.cue_in, original.cue_in);
        assert_eq!(gain_db(&p, -18.).unwrap(), Some(-3.));
        for bad in [f64::NAN, f64::INFINITY, -100., 0.] {
            assert!(gain_db(&p, bad).is_err());
        }
        p.extensions
            .insert(MIX_FIELD.into(), serde_json::json!({"version":999}));
        assert!(
            playback_loudness(&p).is_none(),
            "Invalid new data must not silently select a different measurement"
        );
        assert!(p.validate().is_err());
    }
    #[test]
    fn main_section_ranges_are_energy_ranked_bounded_and_do_not_mutate_the_profile() {
        let p = profile();
        let unchanged = p.clone();
        assert_eq!(main_ranges(&p).unwrap(), vec![[16., 32.]]);
        assert_eq!(p, unchanged);
        let mut long = p.clone();
        long.duration = 2000.;
        long.curve = vec![0.5; 2000];
        long.sections[0].end = 1000.;
        long.sections[1].start = 1000.;
        long.sections[1].end = 2000.;
        assert_eq!(main_ranges(&long).unwrap(), vec![[1000., 1120.]]);
        long.version = 1;
        assert!(main_ranges(&long).is_err());
    }
    #[test]
    fn dynamic_recordings_reach_the_target_with_bounded_gain() {
        let mut p = Preparation::default();
        assert_eq!(auto_gain_db(&p), 0.);
        for (lufs, peak, expected) in [
            (-9.6, -1., -4.4),
            (-18., -8., 4.),
            (-40., -30., 9.),
            (-18., -2., 4.),
        ] {
            p.extensions.insert(
                "loudness".into(),
                serde_json::json!({"integrated_lufs":lufs,"true_peak_dbtp":peak,"lra_lu":2.}),
            );
            assert!((auto_gain_db(&p) - expected).abs() < 1e-5);
        }
    }
}
