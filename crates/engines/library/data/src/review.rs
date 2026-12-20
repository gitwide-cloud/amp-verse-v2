//! Explicit field-level review; analysis never grants itself permission to replace approved data.
use crate::Preparation;
const ENERGY_COMPANIONS: [&str; 5] = [
    "structure_sections",
    "perceptual_energy",
    "energy_profile_method",
    "section_activity",
    "auto_mix_sections",
];
const FIELDS: [&str; 11] = [
    "energy_profile",
    "key_timeline",
    "cue_in",
    "cue_out",
    "bpm",
    "beat_offset",
    "key",
    "harmonic_key",
    "cues",
    "energy",
    "analysis",
];
pub fn proposal(p: &Preparation) -> Option<Preparation> {
    p.extensions
        .get("analysis_recommendation")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}
fn value(p: &Preparation, field: &str) -> serde_json::Value {
    let mut v = serde_json::to_value(p).unwrap_or_default()[field].clone();
    if field == "energy_profile"
        && crate::energy_profile::read(p).is_some_and(|profile| profile.normalized())
    {
        let mut group = serde_json::Map::new();
        group.insert("profile".into(), v);
        for companion in ENERGY_COMPANIONS {
            group.insert(
                companion.into(),
                p.extensions.get(companion).cloned().unwrap_or_default(),
            );
        }
        v = serde_json::Value::Object(group);
    }
    if field == "analysis"
        && let Some(o) = v.as_object_mut()
    {
        o.remove("reviewed");
    }
    v
}
pub fn changes(p: &Preparation) -> Vec<(String, serde_json::Value, serde_json::Value)> {
    let Some(candidate) = proposal(p) else {
        return vec![];
    };
    FIELDS
        .iter()
        .filter_map(|f| {
            let a = value(p, f);
            let b = value(&candidate, f);
            (a != b).then(|| (f.to_string(), a, b))
        })
        .collect()
}
pub fn decide(p: &Preparation, fields: &[String], accept: bool) -> Result<Preparation, String> {
    for field in fields {
        if !FIELDS.contains(&field.as_str()) {
            return Err("Unsupported review field".into());
        }
    }
    let mut selected = fields.to_vec();
    let mut candidate = proposal(p).ok_or("No pending recommendation")?;
    if fields.iter().any(|field| field == "energy_profile")
        && crate::energy_profile::read(&candidate).is_some_and(|profile| profile.normalized())
    {
        // Approval/rejection of section measurements is atomic with its scale,
        // normalized track aggregate and provenance; cues are never included.
        selected.extend(ENERGY_COMPANIONS.into_iter().map(str::to_owned));
        if !candidate
            .extensions
            .get("perceptual_energy")
            .is_some_and(|v| v.is_number())
        {
            let energy = crate::energy_profile::read(&candidate)
                .and_then(|profile| profile.mean_energy())
                .ok_or("Proposed sections have no complete normalized energy measurement")?;
            candidate
                .extensions
                .insert("perceptual_energy".into(), serde_json::json!(energy));
        }
    }
    if fields.iter().any(|f| f == crate::key_timeline::FIELD) {
        selected.extend(
            ["key", "harmonic_key", "key_source"]
                .into_iter()
                .map(str::to_owned),
        );
        if accept {
            let mut timeline = crate::key_timeline::Timeline::read(&candidate)?
                .ok_or("Missing proposed key timeline")?;
            timeline.reviewed = true;
            candidate.extensions.insert(
                crate::key_timeline::FIELD.into(),
                serde_json::to_value(timeline).map_err(|e| e.to_string())?,
            );
            candidate
                .extensions
                .insert("key_source".into(), "timeline".into());
        }
    }
    if accept
        && !fields.iter().any(|f| f == crate::key_timeline::FIELD)
        && fields.iter().any(|f| f == "key" || f == "harmonic_key")
    {
        selected.push("key_source".into());
        candidate
            .extensions
            .insert("key_source".into(), "manual".into());
    }
    candidate.validate()?;
    let mut current = p.clone();
    current.extensions.remove("analysis_recommendation");
    let mut a = serde_json::to_value(&current).map_err(|e| e.to_string())?;
    let mut b = serde_json::to_value(&candidate).map_err(|e| e.to_string())?;
    for f in &selected {
        if accept {
            a[f] = b[f].clone();
        } else {
            b[f] = a[f].clone();
        }
    }
    current = serde_json::from_value(a).map_err(|e| e.to_string())?;
    if accept && fields.iter().any(|f| f == crate::key_timeline::FIELD) {
        crate::key_timeline::Timeline::read(&current)?.ok_or("Approved key timeline is missing")?;
    }

    if accept && !fields.is_empty() {
        current.manual_override = true;
        if let Some(a) = &mut current.analysis {
            a.reviewed = true;
        }
    }
    candidate = serde_json::from_value(b).map_err(|e| e.to_string())?;
    if accept {
        let a = serde_json::to_value(&current).map_err(|e| e.to_string())?;
        let mut b = serde_json::to_value(&candidate).map_err(|e| e.to_string())?;
        for f in &selected {
            b[f] = a[f].clone();
        }
        candidate = serde_json::from_value(b).map_err(|e| e.to_string())?;
    }
    current.extensions.insert(
        "analysis_recommendation".into(),
        serde_json::to_value(candidate).map_err(|e| e.to_string())?,
    );
    if changes(&current).is_empty() {
        current.extensions.remove("analysis_recommendation");
    }
    current.validate()?;
    Ok(current)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_normalized_companion_is_reviewable_even_with_identical_sections() {
        let mut p: Preparation =
            serde_json::from_str(include_str!("../tests/fixtures/mix-sections-v1.json")).unwrap();
        p.extensions
            .insert("perceptual_energy".into(), serde_json::json!(0.2));
        let mut candidate = p.clone();
        candidate
            .extensions
            .insert("perceptual_energy".into(), serde_json::json!(0.6));
        p.extensions.insert(
            "analysis_recommendation".into(),
            serde_json::to_value(candidate).unwrap(),
        );
        assert!(
            changes(&p)
                .iter()
                .any(|(field, _, _)| field == "energy_profile")
        );
        let accepted = decide(&p, &["energy_profile".into()], true).unwrap();
        assert_eq!(
            accepted.extensions["perceptual_energy"],
            serde_json::json!(0.6)
        );
        assert!(proposal(&accepted).is_none());
    }
    #[test]
    fn normalized_section_review_keeps_scale_atomic_and_manual_cues_untouched() {
        let mut p = Preparation {
            cue_in: 3.,
            manual_override: true,
            ..Default::default()
        };
        p.manual_cues.push(crate::preparation::Cue {
            id: "mine".into(),
            label: "My cue".into(),
            seconds: 4.,
            kind: "hotcue".into(),
            ..Default::default()
        });
        p.extensions
            .insert("perceptual_energy".into(), serde_json::json!(0.1));
        let mut candidate: Preparation =
            serde_json::from_str(include_str!("../tests/fixtures/mix-sections-v1.json")).unwrap();
        candidate
            .extensions
            .insert("perceptual_energy".into(), serde_json::json!(0.6));
        p.extensions.insert(
            "analysis_recommendation".into(),
            serde_json::to_value(candidate).unwrap(),
        );
        let before = p.clone();
        let accepted = decide(&p, &["energy_profile".into()], true).unwrap();
        assert_eq!(accepted.cue_in, 3.);
        assert_eq!(accepted.manual_cues, before.manual_cues);
        assert_eq!(
            accepted.extensions["perceptual_energy"],
            serde_json::json!(0.6)
        );
        assert_eq!(crate::energy_profile::read(&accepted).unwrap().version, 2);
        assert_eq!(p, before);
        let rejected = decide(&p, &["energy_profile".into()], false).unwrap();
        assert_eq!(
            rejected.extensions["perceptual_energy"],
            serde_json::json!(0.1)
        );
        assert_eq!(rejected.manual_cues, before.manual_cues);
    }
    #[test]
    fn rejecting_grid_and_accepting_cue_are_independent() {
        let mut p = Preparation {
            cue_in: 12.,
            beat_offset: Some(0.2),
            manual_override: true,
            ..Default::default()
        };
        let mut candidate = p.clone();
        candidate.cue_in = 11.84;
        candidate.beat_offset = Some(0.1);
        p.extensions.insert(
            "analysis_recommendation".into(),
            serde_json::to_value(candidate).unwrap(),
        );
        let kept = decide(&p, &["beat_offset".into()], false).unwrap();
        assert_eq!(kept.beat_offset, Some(0.2));
        assert_eq!(kept.cue_in, 12.);
        let accepted = decide(&kept, &["cue_in".into()], true).unwrap();
        assert_eq!(accepted.cue_in, 11.84);
        assert_eq!(accepted.beat_offset, Some(0.2));
        assert!(proposal(&accepted).is_none());
    }
}
