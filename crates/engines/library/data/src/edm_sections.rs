//! Conservative hints on a separate candidate, never changes boundaries or model labels.
//! Thresholds are provisional generic DSP rules, not calibrated musical accuracy.
use crate::energy_profile::{self, Profile, SectionSource};
use crate::functional_sections::Label;
use serde::{Deserialize, Serialize};

pub const METHOD: &str = "amp-section-edm-heuristic-1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hint {
    Build,
    Drop,
    PreChorus,
}
impl Hint {
    pub fn title(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Drop => "Drop",
            Self::PreChorus => "Pre-chorus",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub label: Hint,
    /// Evidence strength only, not a calibrated probability.
    pub confidence: f64,
    pub reason: String,
    pub method: String,
    pub source: SectionSource,
}
impl Annotation {
    pub(crate) fn valid(&self) -> bool {
        self.confidence.is_finite()
            && (0. ..=1.).contains(&self.confidence)
            && !self.reason.is_empty()
            && self.reason.len() <= 256
            && self.method == METHOD
            && self.source == SectionSource::Heuristic
    }
}

#[derive(Deserialize)]
struct Evidence {
    method: String,
    step: f64,
    onset_activity: Vec<f64>,
    high_onset_activity: Vec<f64>,
    low_weight: Vec<f64>,
}
impl Evidence {
    fn read(value: &serde_json::Value, profile: &Profile) -> Result<Self, String> {
        let evidence: Self = serde_json::from_value(value.clone())
            .map_err(|_| "Section hints need complete current rhythm features".to_owned())?;
        let count = profile.curve.len();
        if evidence.method != energy_profile::ACTIVITY_METHOD
            || evidence.step != profile.step
            || count == 0
            || count > 216_001
            || count as f64 * evidence.step < profile.duration
            || [
                &evidence.onset_activity,
                &evidence.high_onset_activity,
                &evidence.low_weight,
            ]
            .iter()
            .any(|v| {
                v.len() != count || v.iter().any(|x| !x.is_finite() || !(0. ..=1.).contains(x))
            })
        {
            return Err("Section hint features differ from this normalized profile; analyze the track again".into());
        }
        Ok(evidence)
    }
    fn mean(&self, values: &[f64], start: f64, end: f64) -> f64 {
        energy_profile::mean_between(values, self.step, start, end)
    }
}

fn hint(label: Hint, strength: f64, reason: String) -> Annotation {
    Annotation {
        label,
        confidence: strength.clamp(0., 1.),
        reason,
        method: METHOD.into(),
        source: SectionSource::Heuristic,
    }
}

/// Retains exact energy, times, IDs, observed odd bar lengths and original labels.
/// No evidence means no hint. Malformed/present evidence is an explicit error.
pub fn annotate(
    profile: &Profile,
    evidence: Option<&serde_json::Value>,
) -> Result<Profile, String> {
    profile.validate()?;
    if profile.version != 3 {
        return Err("Section hints require a functional version-3 candidate".into());
    }
    let Some(value) = evidence else {
        return Ok(profile.clone());
    };
    let features = Evidence::read(value, profile)?;
    let mut result = profile.clone();
    // Builds first: their evidence may qualify the following section as a drop.
    for (i, pair) in profile.sections.windows(2).enumerate() {
        let section = &pair[0];
        let next = &pair[1];
        if section.annotation.is_some() || section.source == Some(SectionSource::Manual) {
            continue;
        }
        let Some(bars @ 4..=16) = section.bars else {
            continue;
        };
        let quarter = (section.end - section.start) / 4.;
        let rise = |values: &[f64]| {
            features.mean(values, section.end - quarter, section.end)
                - features.mean(values, section.start, section.start + quarter)
        };
        let energy = rise(&profile.curve);
        let onsets = rise(&features.onset_activity);
        let hats = rise(&features.high_onset_activity);
        if energy >= 0.12
            && onsets >= 0.10
            && hats >= 0.08
            && next.energy >= 0.65
            && next.energy - section.energy >= 0.10
            && !matches!(next.label, Some(Label::Outro | Label::End | Label::Start))
        {
            result.sections[i].annotation = Some(hint(
                Hint::Build,
                (energy / 0.30).min(onsets / 0.25).min(hats / 0.20),
                format!(
                    "Observed {} bars; rising energy {energy:.2}, onsets {onsets:.2}, high percussion {hats:.2} before a strong section",
                    bars
                ),
            ));
        }
    }
    for i in 1..profile.sections.len() {
        let section = &profile.sections[i];
        let previous = &profile.sections[i - 1];
        if result.sections[i].annotation.is_some() || section.source == Some(SectionSource::Manual)
        {
            continue;
        }
        let onsets = features.mean(&features.onset_activity, section.start, section.end);
        let edge = profile
            .step
            .min(2.)
            .min(previous.end - previous.start)
            .min(section.end - section.start);
        let opening = features.mean(&profile.curve, section.start, section.start + edge);
        let jump = opening - features.mean(&profile.curve, previous.end - edge, previous.end);
        let hold_end = (section.start + 4.).min(section.end);
        let low = features.mean(&features.low_weight, section.start, hold_end);
        let drop_onsets = features.mean(&features.onset_activity, section.start, hold_end);
        let sustained = features.mean(&profile.curve, section.start, hold_end);
        let follows_build = result.sections[i - 1]
            .annotation
            .as_ref()
            .is_some_and(|a| a.label == Hint::Build);
        if (previous.label == Some(Label::Break) || follows_build)
            && !matches!(
                section.label,
                Some(Label::Outro | Label::End | Label::Start)
            )
            && section.end - section.start >= 4.
            && profile.step <= 2.
            && jump >= 0.18
            && opening >= 0.55
            && sustained >= 0.55
            && low >= 0.18
            && drop_onsets >= 0.25
        {
            result.sections[i].annotation = Some(hint(
                Hint::Drop,
                (jump / 0.40).min(low / 0.40).min(drop_onsets / 0.50),
                format!(
                    "Boundary energy jump {jump:.2} after break/build; first four seconds sustain low-band weight {low:.2}, onset activity {drop_onsets:.2}"
                ),
            ));
            continue;
        }
        let Some(next) = profile.sections.get(i + 1) else {
            continue;
        };
        if previous.label != Some(Label::Verse)
            || next.label != Some(Label::Chorus)
            || matches!(
                section.label,
                Some(Label::Chorus | Label::Verse | Label::Start | Label::End)
            )
        {
            continue;
        }
        let Some(bars @ 2..=8) = section.bars else {
            continue;
        };
        let change = (section.energy - previous.energy).abs();
        let onset_change =
            (onsets - features.mean(&features.onset_activity, previous.start, previous.end)).abs();
        if change >= 0.10 || onset_change >= 0.12 {
            result.sections[i].annotation = Some(hint(
                Hint::PreChorus,
                (change / 0.30).max(onset_change / 0.30),
                format!(
                    "Observed {} bars between verse and chorus; energy difference {change:.2}, onset difference {onset_change:.2}",
                    bars
                ),
            ));
        }
    }
    result.validate()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy_profile::Section;
    use serde_json::{Value, json};

    fn profile(labels: &[Label], levels: &[f64]) -> Profile {
        Profile {
            version: 3,
            duration: labels.len() as f64 * 16.,
            step: 1.,
            curve: levels.iter().flat_map(|value| vec![*value; 16]).collect(),
            sections: labels
                .iter()
                .zip(levels)
                .enumerate()
                .map(|(i, (label, level))| Section {
                    id: format!("section-{i}"),
                    name: format!("{label:?}"),
                    start: i as f64 * 16.,
                    end: (i + 1) as f64 * 16.,
                    energy: *level,
                    label: Some(*label),
                    bars: Some(8),
                    start_bar: Some(1 + i as u32 * 8),
                    confidence: Some(0.8),
                    source: Some(SectionSource::Model),
                    ..Default::default()
                })
                .collect(),
        }
    }
    fn features(profile: &Profile) -> Value {
        let count = profile.curve.len();
        json!({"method":energy_profile::ACTIVITY_METHOD,"step":profile.step,
            "onset_activity":vec![0.5;count],"high_onset_activity":vec![0.5;count],
            "low_weight":vec![0.4;count],"unrelated_debug_feature":true})
    }
    fn buildup() -> (Profile, Value) {
        let mut p = profile(&[Label::Break, Label::Chorus], &[0.3, 0.85]);
        p.sections[1].bars = Some(9); // Odd observed lengths must survive.
        let mut f = features(&p);
        for i in 0..16 {
            p.curve[i] = 0.05 + i as f64 * 0.035;
            f["onset_activity"][i] = json!(0.05 + i as f64 * 0.04);
            f["high_onset_activity"][i] = json!(0.05 + i as f64 * 0.035);
        }
        (p, f)
    }
    #[test]
    fn rising_build_and_strong_drop_keep_original_labels_energy_and_odd_bars() {
        let (p, f) = buildup();
        let before = p.clone();
        let mut result = annotate(&p, Some(&f)).unwrap();
        assert_eq!(
            result.sections[0].annotation.as_ref().unwrap().label,
            Hint::Build
        );
        assert_eq!(
            result.sections[1].annotation.as_ref().unwrap().label,
            Hint::Drop
        );
        assert_eq!(result.sections[1].bars, Some(9));
        assert_eq!(result.sections[1].label, Some(Label::Chorus));
        assert_eq!(result.sections[1].display_name(), "Drop · Chorus");
        for section in &mut result.sections {
            section.annotation = None;
        }
        assert_eq!(result, before);
        assert_eq!(p, before);
    }
    #[test]
    fn sustained_bass_without_percussion_does_not_get_a_drop_hint() {
        let p = profile(&[Label::Break, Label::Inst], &[0.2, 0.9]);
        let mut f = features(&p);
        f["onset_activity"] = json!(vec![0.; p.curve.len()]);
        assert!(
            annotate(&p, Some(&f))
                .unwrap()
                .sections
                .iter()
                .all(|s| s.annotation.is_none())
        );
    }
    #[test]
    fn a_delayed_rise_does_not_label_the_quiet_section_start_as_a_drop() {
        let mut p = profile(&[Label::Break, Label::Chorus], &[0.2, 0.55]);
        let mut f = features(&p);
        for i in 16..32 {
            let value = if i < 24 { 0.2 } else { 0.9 };
            p.curve[i] = value;
            f["low_weight"][i] = json!(value);
            f["onset_activity"][i] = json!(value);
        }
        assert!(
            annotate(&p, Some(&f)).unwrap().sections[1]
                .annotation
                .is_none()
        );
    }
    #[test]
    fn short_distinct_bridge_between_verse_and_chorus_gets_prechorus_hint() {
        let mut p = profile(
            &[Label::Verse, Label::Bridge, Label::Chorus],
            &[0.3, 0.5, 0.8],
        );
        p.sections[1].bars = Some(4);
        let f = features(&p);
        let result = annotate(&p, Some(&f)).unwrap();
        assert_eq!(
            result.sections[1].annotation.as_ref().unwrap().label,
            Hint::PreChorus
        );
        assert_eq!(result.sections[1].label, Some(Label::Bridge));
    }
    #[test]
    fn no_chorus_and_unknown_bars_are_not_filled_in() {
        let mut p = profile(
            &[Label::Verse, Label::Bridge, Label::Verse],
            &[0.3, 0.5, 0.8],
        );
        let f = features(&p);
        assert!(
            annotate(&p, Some(&f))
                .unwrap()
                .sections
                .iter()
                .all(|s| s.annotation.is_none())
        );
        let (mut build, f) = buildup();
        for s in &mut build.sections {
            s.bars = None;
            s.start_bar = None;
        }
        assert!(
            annotate(&build, Some(&f)).unwrap().sections[0]
                .annotation
                .is_none()
        );
        p.sections[0].label = Some(Label::Unknown);
        assert_eq!(annotate(&p, None).unwrap(), p);
    }
    #[test]
    fn manual_sections_and_existing_hints_are_preserved() {
        let (mut p, f) = buildup();
        p.sections[0].source = Some(SectionSource::Manual);
        let manual = p.sections[0].clone();
        assert_eq!(annotate(&p, Some(&f)).unwrap().sections[0], manual);
        p.sections[1].annotation = Some(hint(
            Hint::PreChorus,
            0.5,
            "Existing reviewed suggestion".into(),
        ));
        let existing = p.sections[1].clone();
        assert_eq!(annotate(&p, Some(&f)).unwrap().sections[1], existing);
    }
    #[test]
    fn incompatible_or_partial_features_fail_without_mutating_input() {
        let (p, mut f) = buildup();
        let before = p.clone();
        f["onset_activity"] = json!([0.5]);
        assert!(annotate(&p, Some(&f)).is_err());
        let mut f = features(&p);
        f["method"] = json!("unqualified-method");
        assert!(annotate(&p, Some(&f)).is_err());
        let mut f = features(&p);
        f["low_weight"][0] = json!(-0.1);
        assert!(annotate(&p, Some(&f)).is_err());
        assert_eq!(p, before);
    }
    #[test]
    fn serializes_hints_separately_without_extending_legacy_model_label_values() {
        let (p, f) = buildup();
        let result = annotate(&p, Some(&f)).unwrap();
        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(value["version"], 3);
        assert_eq!(value["sections"][1]["label"], "chorus");
        assert_eq!(value["sections"][1]["annotation"]["label"], "drop");
        let loaded: Profile = serde_json::from_value(value).unwrap();
        loaded.validate().unwrap();
        assert_eq!(loaded, result);
        assert!(
            serde_json::to_value(p).unwrap()["sections"][0]
                .get("annotation")
                .is_none()
        );
    }
    #[test]
    fn outro_and_invalid_hint_metadata_are_not_accepted_as_new_drops() {
        let p = profile(&[Label::Break, Label::Outro], &[0.2, 0.9]);
        let f = features(&p);
        assert!(
            annotate(&p, Some(&f)).unwrap().sections[1]
                .annotation
                .is_none()
        );
        let (p, f) = buildup();
        let mut result = annotate(&p, Some(&f)).unwrap();
        result.sections[0].annotation.as_mut().unwrap().confidence = f64::NAN;
        assert!(result.validate().is_err());
    }
}
