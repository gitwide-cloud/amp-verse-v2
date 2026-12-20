//! Source-bound generated harmonic observations. Read/lookup never changes preparation.
use crate::Preparation;
use serde::{Deserialize, Serialize};
pub const FIELD: &str = "key_timeline";
pub const METHOD: &str = "amp-chroma-viterbi-1";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub key: Option<String>,
    pub harmonic_key: Option<String>,
    pub confidence: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Timeline {
    pub version: u32,
    pub method: String,
    pub source_sha256: String,
    pub duration: f64,
    #[serde(default)]
    pub reviewed: bool,
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub section_keys: Vec<Segment>,
}
impl Timeline {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || self.method != METHOD
            || self.source_sha256.len() != 64
            || !self.source_sha256.bytes().all(|v| v.is_ascii_hexdigit())
            || !self.duration.is_finite()
            || self.duration <= 0.
            || self.duration > 21600.
            || self.segments.is_empty()
            || self.segments.len().saturating_add(self.section_keys.len()) > 8192
        {
            return Err("Invalid key timeline identity, version or bounds".into());
        }
        for series in [&self.segments, &self.section_keys] {
            if series.is_empty() {
                continue;
            }
            let mut previous = 0.;
            for s in series {
                if !s.start.is_finite()
                    || s.start < 0.
                    || !s.end.is_finite()
                    || (s.start - previous).abs() > 1e-6
                    || s.end <= s.start
                    || s.end > self.duration
                    || !s.confidence.is_finite()
                    || !(0. ..=1.).contains(&s.confidence)
                {
                    return Err("Invalid key timeline segment".into());
                }
                match (&s.key, &s.harmonic_key) {
                    (None, None) if s.confidence == 0. => (),
                    (Some(key), Some(code))
                        if !key.is_empty()
                            && key.len() <= 16
                            && !key.chars().any(char::is_control)
                            && s.confidence >= 0.06 =>
                    {
                        let id = amp_dj_policy::key_code(code);
                        if id == 0
                            || code
                                != &format!(
                                    "{}{}",
                                    if id > 12 { id - 12 } else { id },
                                    if id > 12 { "B" } else { "A" }
                                )
                        {
                            return Err("Invalid timeline harmonic code".into());
                        }
                    }
                    _ => return Err("Incomplete key timeline evidence".into()),
                }
                previous = s.end;
            }
            if (previous - self.duration).abs() > 1e-6 {
                return Err("Incomplete key timeline duration".into());
            }
        }
        Ok(())
    }
    pub fn read(p: &Preparation) -> Result<Option<Self>, String> {
        let Some(value) = p.extensions.get(FIELD) else {
            return Ok(None);
        };
        if value["segments"].as_array().is_none_or(|v| v.len() > 8192) {
            return Err("Invalid key timeline segment count".into());
        }
        if value
            .get("section_keys")
            .is_some_and(|v| v.as_array().is_none_or(|v| v.len() > 8192))
        {
            return Err("Invalid section-key count".into());
        }
        let timeline: Self = serde_json::from_value(value.clone())
            .map_err(|e| format!("Invalid key timeline: {e}"))?;
        timeline.validate()?;
        if (p.analysis.is_none() && !timeline.reviewed)
            || p.source_sha256.as_deref() != Some(timeline.source_sha256.as_str())
            || p.analysis.as_ref().is_some_and(|a| {
                !a.duration.is_finite() || (a.duration - timeline.duration).abs() > 1e-6
            })
        {
            return Err("Key timeline does not match its source".into());
        }
        Ok(Some(timeline))
    }
    pub fn at(&self, seconds: f64) -> Option<&Segment> {
        if !seconds.is_finite() || seconds < 0. || seconds > self.duration {
            return None;
        }
        let i = self
            .segments
            .partition_point(|s| s.start <= seconds)
            .saturating_sub(1);
        self.segments.get(i)
    }
    pub fn dominant(&self) -> Option<&Segment> {
        self.segments
            .iter()
            .filter(|s| s.harmonic_key.is_some())
            .max_by(|a, b| {
                (a.end - a.start)
                    .total_cmp(&(b.end - b.start))
                    .then_with(|| b.start.total_cmp(&a.start))
            })
    }
}
fn scalar(p: &Preparation) -> (i32, f64) {
    (
        amp_dj_policy::key_code(p.harmonic_key.as_deref().unwrap_or("")),
        if p.manual_override
            || p.extensions.get("key_source").and_then(|v| v.as_str()) == Some("manual")
            || p.analysis.as_ref().is_some_and(|a| a.reviewed)
        {
            1.
        } else {
            p.analysis.as_ref().map_or(0., |a| a.key_confidence)
        },
    )
}
fn manual(p: &Preparation) -> bool {
    p.extensions.get("key_source").and_then(|v| v.as_str()) == Some("manual")
}
fn observation(
    p: &Preparation,
    timeline: Option<&Timeline>,
    seconds: f64,
) -> Result<(i32, f64), String> {
    if manual(p) {
        return Ok(scalar(p));
    }
    let Some(timeline) = timeline else {
        return Ok(scalar(p));
    };
    if !timeline.reviewed && (p.manual_override || p.analysis.as_ref().is_some_and(|a| a.reviewed))
    {
        return Ok(scalar(p));
    }
    let s = timeline
        .at(seconds)
        .ok_or("Key lookup outside source duration")?;
    Ok((
        amp_dj_policy::key_code(s.harmonic_key.as_deref().unwrap_or("")),
        s.confidence,
    ))
}
/// Missing timeline means legacy scalar evidence. An explicit manual key wins;
/// invalid active generated records error; unknown measured passages stay unknown.
/// Key immediately before an exclusive outgoing cut. Entry/current lookups use `harmonic_at`.
pub fn harmonic_before(p: &Preparation, seconds: f64) -> Result<(i32, f64), String> {
    harmonic_at(
        p,
        if seconds > 0. {
            seconds.next_down()
        } else {
            seconds
        },
    )
}
pub fn harmonic_at(p: &Preparation, seconds: f64) -> Result<(i32, f64), String> {
    if manual(p) {
        return Ok(scalar(p));
    }
    observation(p, Timeline::read(p)?.as_ref(), seconds)
}
/// One control/UI owner's parsed timeline. Never use this allocating refresh on
/// an audio callback. Equality also detects edits without a revision stamp.
#[derive(Clone, Default)]
pub struct Cache {
    record: Option<serde_json::Value>,
    source: Option<String>,
    duration: Option<f64>,
    parsed: Option<Timeline>,
}
impl Cache {
    pub fn at(&mut self, p: &Preparation, seconds: f64) -> Result<(i32, f64), String> {
        if manual(p) || !p.extensions.contains_key(FIELD) {
            return harmonic_at(p, seconds);
        }
        let record = p.extensions.get(FIELD);
        let duration = p.analysis.as_ref().map(|a| a.duration);
        if self.record.as_ref() != record
            || self.source != p.source_sha256
            || self.duration != duration
        {
            let parsed = Timeline::read(p)?;
            self.record = record.cloned();
            self.source = p.source_sha256.clone();
            self.duration = duration;
            self.parsed = parsed;
        }
        observation(p, self.parsed.as_ref(), seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn prepared() -> Preparation {
        serde_json::from_str(include_str!("../tests/fixtures/key-timeline-v1.json")).unwrap()
    }

    #[test]
    fn review_of_timeline_is_explicit_and_keeps_cues() {
        let proposal = prepared();
        let mut current = proposal.clone();
        current.extensions.remove(FIELD);
        current.manual_override = true;
        current.cue_in = 4.;
        current.cue_out = Some(28.);
        current.extensions.insert(
            "analysis_recommendation".into(),
            serde_json::to_value(&proposal).unwrap(),
        );
        let accepted = crate::review::decide(&current, &[FIELD.into()], true).unwrap();
        assert_eq!(accepted.cue_in, 4.);
        assert_eq!(accepted.cue_out, Some(28.));
        assert_eq!(harmonic_at(&accepted, 24.).unwrap(), (15, 0.9));
        let rejected = crate::review::decide(&current, &[FIELD.into()], false).unwrap();
        assert!(Timeline::read(&rejected).unwrap().is_none());
        assert_eq!(rejected.cue_in, 4.);
    }

    #[test]
    fn legacy_timeline_approval_and_later_scalar_approval_work() {
        let proposal = prepared();
        let mut current = proposal.clone();
        current.analysis = None;
        current.manual_override = true;
        current.extensions.remove(FIELD);
        current.extensions.insert(
            "analysis_recommendation".into(),
            serde_json::to_value(&proposal).unwrap(),
        );
        let mut accepted = crate::review::decide(&current, &[FIELD.into()], true).unwrap();
        assert!(accepted.analysis.is_none());
        assert_eq!(harmonic_at(&accepted, 24.).unwrap(), (15, 0.9));
        let mut scalar = proposal;
        scalar.harmonic_key = Some("3A".into());
        accepted.extensions.insert(
            "analysis_recommendation".into(),
            serde_json::to_value(scalar).unwrap(),
        );
        let accepted = crate::review::decide(&accepted, &["harmonic_key".into()], true).unwrap();
        assert_eq!(harmonic_at(&accepted, 8.).unwrap(), (3, 1.));
    }
    #[test]
    fn longest_stretch_is_not_the_average_or_first_segment() {
        let mut p = prepared();
        p.extensions.get_mut(FIELD).unwrap()["segments"][0]["end"] = 8.into();
        p.extensions.get_mut(FIELD).unwrap()["segments"][1]["start"] = 8.into();
        let timeline = Timeline::read(&p).unwrap().unwrap();
        assert_eq!(
            timeline.dominant().unwrap().harmonic_key.as_deref(),
            Some("3B")
        );
    }

    #[test]
    fn transition_point_cost_changes_with_the_audible_keys() {
        let outgoing = prepared();
        let mut matching = prepared();
        matching.source_sha256 = Some("b".repeat(64));
        matching.extensions.get_mut(FIELD).unwrap()["source_sha256"] = "b".repeat(64).into();
        matching.extensions.get_mut(FIELD).unwrap()["segments"][0]["key"] = "C# major".into();
        matching.extensions.get_mut(FIELD).unwrap()["segments"][0]["harmonic_key"] = "3B".into();
        let mut clashing = prepared();
        clashing.source_sha256 = Some("c".repeat(64));
        clashing.extensions.get_mut(FIELD).unwrap()["source_sha256"] = "c".repeat(64).into();
        let matched =
            crate::smart::cost_with_points(&outgoing, &matching, None, None, None, [24., 0.])
                .unwrap();
        let clash =
            crate::smart::cost_with_points(&outgoing, &clashing, None, None, None, [24., 0.])
                .unwrap();
        assert!(matched < clash);
        matching.extensions.get_mut(FIELD).unwrap()["version"] = 2.into();
        assert!(
            crate::smart::cost_with_points(&outgoing, &matching, None, None, None, [24., 0.])
                .is_err()
        );
    }

    #[test]
    fn playback_entry_plan_controls_harmony_across_a_modulation() {
        let make = |name: &str, hash: &str, reverse: bool| {
            let mut preparation = prepared();
            preparation.source_sha256 = Some(hash.repeat(64));
            preparation.extensions.get_mut(FIELD).unwrap()["source_sha256"] =
                hash.repeat(64).into();
            if reverse {
                preparation.extensions.get_mut(FIELD).unwrap()["segments"][0]["harmonic_key"] =
                    "3B".into();
                preparation.extensions.get_mut(FIELD).unwrap()["segments"][1]["harmonic_key"] =
                    "8B".into();
            }
            crate::Track {
                path: name.into(),
                title: name.into(),
                preparation,
            }
        };
        let tracks = [
            make("out.wav", "a", false),
            make("landing.wav", "b", false),
            make("preroll.wav", "c", true),
        ];
        let rules = crate::show::Settings::default().playlists.remove(0);
        let rank = |entry: f64| {
            let plan = |_: &crate::Track| Ok((entry, None));
            crate::show::ranked_candidates(
                &rules,
                &tracks,
                Some(0),
                &[],
                None,
                crate::show::RankingContext {
                    preparation: Some(&tracks[0].preparation),
                    outgoing_position: Some(24.),
                    entry_plan: Some(&plan),
                    ..Default::default()
                },
            )
        };
        assert_eq!(rank(24.)[0].1, 1, "the landing belongs to the later key");
        assert_eq!(
            rank(14.)[0].1,
            2,
            "ten-second pre-roll starts in the earlier key"
        );
        assert_eq!(
            tracks[1].preparation.cue_in, 0.,
            "ranking never moves saved cues"
        );
    }

    #[test]
    fn cached_lookup_detects_record_changes_even_without_revision() {
        let mut p = prepared();
        let mut cache = Cache::default();
        assert_eq!(cache.at(&p, 24.).unwrap().0, 15);
        p.extensions.get_mut(FIELD).unwrap()["segments"][1]["harmonic_key"] = "8B".into();
        assert_eq!(cache.at(&p, 24.).unwrap().0, 20);
        p.extensions.get_mut(FIELD).unwrap()["version"] = 2.into();
        assert!(cache.at(&p, 24.).is_err());
        p.extensions.insert("key_source".into(), "manual".into());
        assert_eq!(cache.at(&p, 24.).unwrap(), (20, 1.));
    }

    #[test]
    fn exclusive_exit_uses_the_last_audible_passage() {
        let mut p = prepared();
        assert_eq!(harmonic_at(&p, 16.).unwrap().0, 15);
        assert_eq!(harmonic_before(&p, 16.).unwrap().0, 20);
        assert_eq!(harmonic_before(&p, 0.).unwrap().0, 20);
        p.extensions.insert("key_source".into(), "manual".into());
        assert_eq!(harmonic_before(&p, 16.).unwrap(), (20, 1.));
    }

    #[test]
    fn source_time_and_roundtrip_choose_actual_key() {
        let p = prepared();
        let saved = serde_json::to_vec(&p).unwrap();
        let p: Preparation = serde_json::from_slice(&saved).unwrap();
        assert_eq!(harmonic_at(&p, 8.).unwrap(), (20, 0.8));
        assert_eq!(harmonic_at(&p, 16.).unwrap(), (15, 0.9));
        assert_eq!(harmonic_at(&p, 32.).unwrap(), (15, 0.9));
        assert!(harmonic_at(&p, 33.).is_err());
        assert_eq!(serde_json::to_vec(&p).unwrap(), saved);
    }
    #[test]
    fn invalid_present_is_error_and_manual_key_wins() {
        let mut p = prepared();
        p.source_sha256 = Some("b".repeat(64));
        assert!(harmonic_at(&p, 8.).is_err());
        p = prepared();
        p.extensions.get_mut(FIELD).unwrap()["version"] = 2.into();
        assert!(harmonic_at(&p, 8.).is_err());
        p = prepared();
        p.manual_override = true;
        assert_eq!(harmonic_at(&p, 24.).unwrap(), (20, 1.));
        p.extensions.get_mut(FIELD).unwrap()["reviewed"] = true.into();
        assert_eq!(harmonic_at(&p, 24.).unwrap(), (15, 0.9));
        p.extensions.insert("key_source".into(), "manual".into());
        assert_eq!(harmonic_at(&p, 24.).unwrap(), (20, 1.));
    }
    #[test]
    fn unknown_interval_does_not_use_track_key_and_bounds_are_checked() {
        let mut p = prepared();
        let value = &mut p.extensions.get_mut(FIELD).unwrap()["segments"][1];
        value["key"] = serde_json::Value::Null;
        value["harmonic_key"] = serde_json::Value::Null;
        value["confidence"] = 0.into();
        assert_eq!(harmonic_at(&p, 24.).unwrap(), (0, 0.));
        p.extensions.get_mut(FIELD).unwrap()["segments"][1]["start"] = 15.into();
        assert!(Timeline::read(&p).is_err());
        p = prepared();
        p.extensions.get_mut(FIELD).unwrap()["segments"] =
            serde_json::json!(vec![serde_json::Value::Null; 8193]);
        assert!(Timeline::read(&p).is_err());
    }
}
