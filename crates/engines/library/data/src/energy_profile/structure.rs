//! Pure functional metadata projection, preserving the existing normalized energy scale.
use super::{Profile, Section, mean_between};
use crate::functional_sections::{self, Label};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionSource {
    Model,
    Heuristic,
    Manual,
}
pub(super) fn valid_metadata(section: &Section, version: u32) -> bool {
    section.bars != Some(0)
        && section.start_bar != Some(0)
        && section
            .confidence
            .is_none_or(|value| value.is_finite() && (0. ..=1.).contains(&value))
        && (version != 3
            || section.label.is_some() && section.confidence.is_some() && section.source.is_some())
}
fn title(label: Label) -> &'static str {
    match label {
        Label::Unknown => "Unknown",
        Label::Start => "Start",
        Label::End => "End",
        Label::Intro => "Intro",
        Label::Outro => "Outro",
        Label::Break => "Break",
        Label::Bridge => "Bridge",
        Label::Inst => "Instrumental",
        Label::Solo => "Solo",
        Label::Verse => "Verse",
        Label::Chorus => "Chorus",
    }
}
fn energy(base: &Profile, start: f64, end: f64) -> f64 {
    if base.covered() {
        base.sections
            .iter()
            .map(|section| {
                section.energy * (end.min(section.end) - start.max(section.start)).max(0.)
            })
            .sum::<f64>()
            / (end - start)
    } else {
        mean_between(&base.curve, base.step, start, end)
    }
}
/// Build a separate candidate. Never changes the source profile or any preparation.
pub fn with_sections(
    base: &Profile,
    sections: &[functional_sections::Section],
) -> Result<Profile, String> {
    base.validate()?;
    if !base.normalized()
        || base.mean_energy().is_none()
        || !base.sections.is_empty() && !base.covered()
        || sections.is_empty()
        || sections.len() > 4096
        || sections.first().is_none_or(|section| section.start != 0.)
        || sections.last().is_none_or(|section| {
            !section.end.is_finite() || (section.end - base.duration).abs() >= 1e-6
        })
    {
        return Err(
            "Functional candidate requires the same complete normalized energy source".into(),
        );
    }
    let sections = sections
        .iter()
        .enumerate()
        .map(|(index, section)| {
            if !section.start.is_finite()
                || !section.end.is_finite()
                || section.end <= section.start
            {
                return Err("Functional candidate boundary differs".into());
            }
            let source = match section.source.as_str() {
                "model" => SectionSource::Model,
                "heuristic" => SectionSource::Heuristic,
                "manual" => SectionSource::Manual,
                _ => return Err("Functional section source is unknown".into()),
            };
            Ok(Section {
                id: format!("structure-section-{}", index + 1),
                name: title(section.label).into(),
                start: section.start,
                end: section.end,
                energy: energy(base, section.start, section.end),
                label: Some(section.label),
                bars: section.bars,
                start_bar: section.start_bar,
                confidence: Some(section.confidence),
                source: Some(source),
                annotation: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let result = Profile {
        version: 3,
        duration: base.duration,
        step: base.step,
        curve: base.curve.clone(),
        sections,
    };
    result.validate()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> Profile {
        Profile {
            version: 2,
            duration: 10.,
            step: 1.,
            curve: vec![0.1; 10],
            sections: vec![
                Section {
                    id: "one".into(),
                    name: "First".into(),
                    start: 0.,
                    end: 2.,
                    energy: 0.2,
                    ..Default::default()
                },
                Section {
                    id: "two".into(),
                    name: "Second".into(),
                    start: 2.,
                    end: 10.,
                    energy: 0.8,
                    ..Default::default()
                },
            ],
        }
    }
    fn labels() -> Vec<functional_sections::Section> {
        vec![
            functional_sections::Section {
                start: 0.,
                end: 5.,
                label: Label::Verse,
                bars: Some(9),
                start_bar: Some(1),
                confidence: 0.9,
                source: "model".into(),
            },
            functional_sections::Section {
                start: 5.,
                end: 10.,
                label: Label::Chorus,
                bars: None,
                start_bar: None,
                confidence: 0.8,
                source: "model".into(),
            },
        ]
    }
    #[test]
    fn semantic_boundaries_preserve_normalized_mean_and_old_profile() {
        let original = base();
        let before = original.clone();
        let candidate = with_sections(&original, &labels()).unwrap();
        assert_eq!(original, before);
        assert!((candidate.mean_energy().unwrap() - original.mean_energy().unwrap()).abs() < 1e-12);
        assert!((candidate.sections[0].energy - 0.56).abs() < 1e-12);
        assert_eq!(candidate.sections[0].bars, Some(9));
        assert_eq!(candidate.sections[1].bars, None);
        let bytes = serde_json::to_vec(&candidate).unwrap();
        let loaded: Profile = serde_json::from_slice(&bytes).unwrap();
        loaded.validate().unwrap();
        assert_eq!(loaded, candidate);
        let mut preparation = crate::Preparation::default();
        preparation.extensions.insert(
            super::super::FIELD.into(),
            serde_json::to_value(&candidate).unwrap(),
        );
        assert_eq!(
            super::super::mixing_profile(&preparation).unwrap(),
            candidate
        );
        let legacy = serde_json::to_value(original).unwrap();
        assert!(legacy["sections"][0].get("label").is_none());
        assert!(legacy["sections"][0].get("bars").is_none());
    }
    #[test]
    fn legacy_energy_and_partial_or_malformed_semantics_are_not_promoted() {
        let mut old = base();
        old.version = 1;
        assert!(with_sections(&old, &labels()).is_err());
        let mut partial = base();
        partial.sections.pop();
        assert!(with_sections(&partial, &labels()).is_err());
        for change in 0..4 {
            let mut parts = labels();
            match change {
                0 => parts[0].confidence = f64::NAN,
                1 => parts[0].end = 4.,
                2 => parts[1].end = 11.,
                _ => parts[0].bars = Some(0),
            };
            assert!(with_sections(&base(), &parts).is_err());
        }
        let mut malformed = with_sections(&base(), &labels()).unwrap();
        malformed.sections[0].source = None;
        assert!(malformed.validate().is_err());
    }
    #[test]
    fn normalized_readers_and_review_keep_version3_scale_and_manual_cues() {
        let profile = with_sections(&base(), &labels()).unwrap();
        assert_eq!(
            crate::loudness::main_ranges(&profile).unwrap(),
            vec![[5., 10.]]
        );
        let mut current = crate::Preparation {
            cue_in: 1.,
            manual_override: true,
            manual_cues: vec![crate::preparation::Cue {
                id: "mine".into(),
                label: "My cue".into(),
                seconds: 2.,
                kind: "hotcue".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        current
            .extensions
            .insert("perceptual_energy".into(), serde_json::json!(0.1));
        let mut proposed = current.clone();
        proposed.extensions.remove("perceptual_energy");
        proposed.extensions.insert(
            super::super::FIELD.into(),
            serde_json::to_value(&profile).unwrap(),
        );
        current.extensions.insert(
            "analysis_recommendation".into(),
            serde_json::to_value(proposed).unwrap(),
        );
        let before = current.clone();
        let accepted = crate::review::decide(&current, &["energy_profile".into()], true).unwrap();
        assert!((accepted.extensions["perceptual_energy"].as_f64().unwrap() - 0.68).abs() < 1e-12);
        assert_eq!(accepted.manual_cues, current.manual_cues);
        assert_eq!(accepted.cue_in, current.cue_in);
        assert!(accepted.manual_override);
        assert_eq!(current, before);
    }
}
