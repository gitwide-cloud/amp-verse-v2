//! Portable activity profiles and optional functional metadata. No model inference.
use crate::Preparation;
use serde::{Deserialize, Serialize};
pub const FIELD: &str = "energy_profile";
pub const ACTIVITY_METHOD: &str = "amp-section-activity-1";
#[path = "energy_profile/structure.rs"]
mod structure;
pub use structure::{SectionSource, with_sections};
pub(crate) fn mean_between(curve: &[f64], step: f64, start: f64, end: f64) -> f64 {
    if end <= start || step <= 0. {
        return 0.;
    }
    curve
        .iter()
        .enumerate()
        .map(|(i, value)| {
            value * ((end.min((i + 1) as f64 * step) - start.max(i as f64 * step)).max(0.))
        })
        .sum::<f64>()
        / (end - start)
}
pub fn mixing_allowed(p: &Preparation) -> bool {
    p.extensions
        .get("energy_section_mixing")
        .and_then(|v| v.as_bool())
        .unwrap_or(!p.manual_override && p.manual_cues.is_empty())
}
pub fn entry_bound(p: &Preparation) -> f64 {
    if !p.manual_override && p.manual_cues.is_empty() {
        p.cues
            .iter()
            .find(|c| c.id == "auto-in")
            .map_or(p.cue_in, |c| c.seconds)
    } else {
        p.cue_in
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub name: String,
    pub start: f64,
    pub end: f64,
    pub energy: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<crate::functional_sections::Label>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bars: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_bar: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SectionSource>,
    /// An independent heuristic hint; the model's functional label stays intact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation: Option<crate::edm_sections::Annotation>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub version: u32,
    pub duration: f64,
    pub step: f64,
    pub curve: Vec<f64>,
    pub sections: Vec<Section>,
}
impl Section {
    pub fn display_name(&self) -> std::borrow::Cow<'_, str> {
        self.annotation.as_ref().map_or_else(
            || self.name.as_str().into(),
            |a| format!("{} · {}", a.label.title(), self.name).into(),
        )
    }
}
impl Profile {
    /// Scale compatibility only; consumers must still validate the complete profile.
    pub fn normalized(&self) -> bool {
        matches!(self.version, 2 | 3)
    }
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.version, 1..=3)
            || !self.duration.is_finite()
            || !(0. ..=21600.).contains(&self.duration)
            || !self.step.is_finite()
            || !(0.1..=30.).contains(&self.step)
            || self.curve.len() > 216_001
            || self.sections.len() > 4096
            || self
                .curve
                .iter()
                .any(|x| !x.is_finite() || !(0. ..=1.).contains(x))
        {
            return Err("Invalid energy profile".into());
        }
        let mut end = 0.;
        let mut ids = std::collections::HashSet::new();
        for s in &self.sections {
            if s.id.is_empty()
                || s.id.len() > 160
                || !ids.insert(&s.id)
                || s.name.len() > 160
                || !s.start.is_finite()
                || !s.end.is_finite()
                || s.start < end
                || s.end <= s.start
                || s.end > self.duration + 0.001
                || !s.energy.is_finite()
                || !(0. ..=1.).contains(&s.energy)
                || !structure::valid_metadata(s, self.version)
                || s.annotation
                    .as_ref()
                    .is_some_and(|a| self.version != 3 || !a.valid())
            {
                return Err("Invalid or overlapping energy sections".into());
            }
            end = s.end;
        }
        if self.version == 3 && !self.covered() {
            return Err("Functional sections must cover the exact audio duration".into());
        }
        Ok(())
    }
    pub fn at(&self, seconds: f64) -> Option<f64> {
        self.sections
            .iter()
            .find(|s| seconds >= s.start && seconds < s.end)
            .map(|s| s.energy)
            .or_else(|| {
                self.curve
                    .get((seconds.max(0.) / self.step) as usize)
                    .copied()
            })
    }
    /// Common track/section scale, weighted by the actual final partial bin.
    pub fn mean_energy(&self) -> Option<f64> {
        if !self.normalized() || self.duration <= 0. {
            return None;
        }
        if self.covered() {
            Some(
                self.sections
                    .iter()
                    .map(|s| s.energy * (s.end - s.start))
                    .sum::<f64>()
                    / self.duration,
            )
        } else {
            (!self.curve.is_empty() && self.curve.len() as f64 * self.step >= self.duration)
                .then(|| mean_between(&self.curve, self.step, 0., self.duration))
        }
    }
    fn covered(&self) -> bool {
        self.duration > 0.
            && self.sections.first().is_some_and(|s| s.start == 0.)
            && self
                .sections
                .last()
                .is_some_and(|s| (s.end - self.duration).abs() < 1e-6)
            && self
                .sections
                .windows(2)
                .all(|w| (w[0].end - w[1].start).abs() < 1e-6)
    }
    pub fn entry(&self, target: f64, first: f64, last: f64, minimum: f64) -> Option<&Section> {
        self.sections
            .iter()
            .filter(|s| {
                s.start >= first - 0.001 && s.start + minimum <= last && s.end - s.start >= 1.
            })
            .min_by(|a, b| {
                ((a.energy - target).abs() + a.start / self.duration.max(1.) * 0.025).total_cmp(
                    &((b.energy - target).abs() + b.start / self.duration.max(1.) * 0.025),
                )
            })
    }
}
pub fn read(p: &Preparation) -> Option<Profile> {
    let profile: Profile = serde_json::from_value(p.extensions.get(FIELD)?.clone()).ok()?;
    profile.validate().ok()?;
    Some(profile)
}
/// Legacy RMS sections remain viewable, but cannot be compared to normalized
/// analyzed track scores. Saved cues and explicit track values remain separate.
pub fn mixing_profile(p: &Preparation) -> Option<Profile> {
    read(p).filter(Profile::normalized)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutomaticEntry {
    pub seconds: f64,
    pub energy: f64,
}
/// Select the early entry actually available to automatic mixing. Explicit and
/// reviewed preparation keeps its saved cue; callers can score that cue instead.
pub fn automatic_entry(p: &Preparation, target: f64, minimum: f64) -> Option<AutomaticEntry> {
    if p.manual_override
        || !p.manual_cues.is_empty()
        || p.analysis.as_ref().is_some_and(|a| a.reviewed)
        || !mixing_allowed(p)
    {
        return None;
    }
    let profile = mixing_profile(p)?;
    let first = entry_bound(p);
    let end = p.cue_out.unwrap_or(profile.duration).min(profile.duration);
    let limit = crate::cue_policy::automatic_entry_limit(first, end);
    let section = profile.entry(target, first, end.min(limit + minimum), minimum)?;
    let seconds = p
        .cues
        .iter()
        .filter(|c| {
            matches!(c.kind.as_str(), "drop" | "chorus" | "chorus_start")
                && c.seconds >= section.start
                && c.seconds < section.end
                && c.seconds >= first
                && c.seconds <= limit
                && c.seconds + minimum <= end
        })
        .min_by(|a, b| {
            (a.seconds - section.start)
                .abs()
                .total_cmp(&(b.seconds - section.start).abs())
        })
        .map(|feature| feature.seconds)
        .unwrap_or(section.start);
    Some(AutomaticEntry {
        seconds,
        energy: section.energy,
    })
}
pub fn validate(p: &Preparation) -> Result<(), String> {
    if p.extensions
        .get("energy_section_mixing")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err("Energy section mixing must be on or off".into());
    }
    if let Some(value) = p.extensions.get(FIELD) {
        serde_json::from_value::<Profile>(value.clone())
            .map_err(|e| e.to_string())?
            .validate()?;
    }
    Ok(())
}
/// Normalized activity on the same scale as track scoring. No per-track min/max scaling.
#[cfg(feature = "analysis")]
pub(crate) fn build(
    rms: &[f64],
    hz: f64,
    integrated_lufs: f64,
    duration: f64,
    bpm: Option<f64>,
    offset: Option<f64>,
) -> Result<Profile, String> {
    if rms.len() < 2
        || !hz.is_finite()
        || hz <= 0.
        || !integrated_lufs.is_finite()
        || !duration.is_finite()
        || duration <= 0.
        || rms.iter().any(|v| !v.is_finite() || *v < 0.)
    {
        return Err("Invalid normalized energy input".into());
    }
    let bin = (hz * 2.).round().max(1.) as usize;
    let curve: Vec<f64> = rms
        .chunks(bin)
        .map(|xs| {
            if xs.len() < 2 {
                Ok(0.)
            } else {
                crate::perceptual_energy::from_rms(xs, hz, integrated_lufs)
                    .ok_or_else(|| "Invalid section activity measurement".to_string())
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let step = bin as f64 / hz;
    let width = bpm
        .filter(|b| b.is_finite() && *b > 0.)
        .map_or(8., |b| (16. * 60. / b).clamp(4., 24.));
    let mut boundaries = vec![0.];
    let mut next = offset.unwrap_or(0.).max(0.);
    if next < width * 0.5 {
        next += width;
    }
    while next < duration - 1. && boundaries.len() < 4096 {
        boundaries.push(next);
        next += width;
    }
    boundaries.push(duration);
    let sections = boundaries
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[1] > w[0])
        .map(|(i, w)| {
            let energy = mean_between(&curve, step, w[0], w[1]);
            Section {
                id: format!("section-{}", i + 1),
                name: format!("Section {}", i + 1),
                start: w[0],
                end: w[1],
                energy,
                ..Default::default()
            }
        })
        .collect();
    let profile = Profile {
        version: 2,
        duration,
        step,
        curve,
        sections,
    };
    profile.validate()?;
    Ok(profile)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "analysis")]
    #[test]
    fn normalized_profile_rejects_missing_activity_evidence() {
        assert!(build(&[], 20., -14., 10., None, None).is_err());
        assert!(build(&[0.5], 20., -14., 10., None, None).is_err());
    }
    fn sample() -> Profile {
        Profile {
            version: 1,
            duration: 60.,
            step: 2.,
            curve: vec![0.2; 30],
            sections: vec![
                Section {
                    id: "quiet".into(),
                    name: "Opening".into(),
                    start: 0.,
                    end: 20.,
                    energy: 0.2,
                    ..Default::default()
                },
                Section {
                    id: "strong".into(),
                    name: "Main".into(),
                    start: 20.,
                    end: 45.,
                    energy: 0.8,
                    ..Default::default()
                },
                Section {
                    id: "tail".into(),
                    name: "Tail".into(),
                    start: 45.,
                    end: 60.,
                    energy: 0.4,
                    ..Default::default()
                },
            ],
        }
    }
    #[test]
    fn automatic_entry_does_not_snap_into_a_different_energy_section() {
        let mut p = Preparation {
            cue_out: Some(150.),
            ..Default::default()
        };
        p.extensions.insert(
            FIELD.into(),
            serde_json::json!({
                "version":2,"duration":150.,"step":1.,"curve":[],"sections":[
                    {"id":"intro","name":"Intro","start":0.,"end":16.,"energy":0.2},
                    {"id":"strong","name":"Strong","start":16.,"end":32.,"energy":0.9},
                    {"id":"quiet","name":"Quiet","start":32.,"end":150.,"energy":0.1}
                ]
            }),
        );
        p.cues.push(crate::preparation::Cue {
            id: "wrong-section".into(),
            kind: "drop".into(),
            seconds: 40.,
            ..Default::default()
        });
        assert_eq!(
            automatic_entry(&p, 0.9, 8.),
            Some(AutomaticEntry {
                seconds: 16.,
                energy: 0.9
            })
        );
    }
    #[test]
    fn automatic_entry_keeps_compatible_landmarks_and_track_tail_bounds() {
        let mut p = Preparation {
            cue_out: Some(150.),
            ..Default::default()
        };
        p.extensions.insert(
            FIELD.into(),
            serde_json::json!({
                "version":2,"duration":150.,"step":1.,"curve":[],"sections":[
                    {"id":"intro","name":"Intro","start":0.,"end":30.,"energy":0.2},
                    {"id":"strong","name":"Strong","start":30.,"end":80.,"energy":0.6},
                    {"id":"tail","name":"Tail","start":80.,"end":150.,"energy":0.1}
                ]
            }),
        );
        p.cues.push(crate::preparation::Cue {
            id: "good".into(),
            kind: "drop".into(),
            seconds: 42.,
            ..Default::default()
        });
        assert_eq!(
            automatic_entry(&p, 0.9, 8.),
            Some(AutomaticEntry {
                seconds: 42.,
                energy: 0.6
            })
        );
        p.cue_out = Some(45.);
        // Forty-two no longer leaves the required eight seconds of track.
        assert_eq!(
            automatic_entry(&p, 0.9, 8.),
            Some(AutomaticEntry {
                seconds: 0.,
                energy: 0.2
            })
        );
    }
    #[test]
    fn energy_entry_chooses_local_match_and_rejects_too_short_tail() {
        let p = sample();
        p.validate().unwrap();
        assert_eq!(p.entry(0.8, 0., 60., 16.).unwrap().id, "strong");
        assert_ne!(p.entry(0.4, 0., 60., 16.).unwrap().id, "tail");
        assert_eq!(p.at(25.), Some(0.8));
        let mut bad = p;
        bad.sections[1].start = 1.;
        assert!(bad.validate().is_err());
    }
    #[cfg(feature = "analysis")]
    #[test]
    fn normalized_sections_ignore_gain_and_distinguish_rhythm_from_a_loud_pad() {
        let dance = (0..6000)
            .map(|i| if i % 50 < 4 { 0.25 } else { 0.02 })
            .collect::<Vec<_>>();
        let a = build(&dance, 100., -15.8, 60., Some(120.), Some(0.)).unwrap();
        let b = build(&vec![0.7; 6000], 100., -3.6, 60., Some(120.), Some(0.)).unwrap();
        let loud = build(
            &dance.iter().map(|v| v * 2.).collect::<Vec<_>>(),
            100.,
            -15.8 + 20. * 2f64.log10(),
            60.,
            Some(120.),
            Some(0.),
        )
        .unwrap();
        a.validate().unwrap();
        b.validate().unwrap();
        assert!(a.sections[0].energy > b.sections[0].energy + 0.1);
        for (a, b) in a.curve.iter().zip(loud.curve) {
            assert!((a - b).abs() < 0.01);
        }
        assert_eq!(a.version, 2);
        assert!(
            (a.mean_energy().unwrap()
                - a.sections
                    .iter()
                    .map(|s| s.energy * (s.end - s.start))
                    .sum::<f64>()
                    / a.duration)
                .abs()
                < 1e-12
        );
        assert_eq!(a.sections[0].end, 8.);
        assert_eq!(a.sections.last().unwrap().end, 60.);
    }
    #[test]
    fn legacy_profiles_load_without_being_ranked_against_normalized_track_energy() {
        let mut p = Preparation::default();
        p.extensions
            .insert(FIELD.into(), serde_json::to_value(sample()).unwrap());
        assert!(read(&p).is_some());
        assert!(mixing_profile(&p).is_none());
        p.extensions
            .insert("perceptual_energy".into(), serde_json::json!(0.5));
        assert!(read(&p).is_some());
        assert!(mixing_profile(&p).is_none());
    }
}
