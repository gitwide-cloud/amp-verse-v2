//! Explicitly reviewed variable timing. No inference, file IO or automatic approval.
use crate::{Preparation, beat_worker_protocol::Preview};
use amp_dj_policy::source_timing::{EventClock, SourceClock};
use serde_json::json;

pub const FIELD: &str = "reviewed_beat_timeline";
pub(crate) const HISTORY: &str = "superseded_beat_timelines";

/// Only an explicit constant-grid approval supersedes an active event grid.
/// Preserve the complete record, including future fields we cannot interpret.
pub(crate) fn archive_for_manual_grid(preparation: &mut Preparation) -> Result<(), String> {
    let Some(record) = preparation.extensions.get(FIELD).cloned() else {
        return Ok(());
    };
    preparation
        .extensions
        .entry(HISTORY.into())
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or("Previous beat-grid history is invalid; reload before saving a constant grid")?
        .push(record);
    preparation.extensions.remove(FIELD);
    Ok(())
}

/// Presence includes invalid/future records: it is never permission to use a
/// periodic grid. Consumers must separately validate with Timeline::read.
pub fn present(preparation: &Preparation) -> bool {
    preparation.extensions.contains_key(FIELD)
}

/// Even a future/invalid reviewed record must survive automatic reanalysis;
/// consumers still have to validate it through `Timeline::read` before use.
pub(crate) fn protected(preparation: &Preparation) -> bool {
    preparation
        .extensions
        .get(FIELD)
        .is_some_and(|value| value["reviewed"] == true)
}

/// Source-time events. Runtime owners parse once, outside the audio callback.
pub struct Timeline {
    grid: EventClock,
}
impl Timeline {
    /// Missing means a legacy scalar grid. Present-but-invalid is an error, not
    /// permission for a consumer to silently reinterpret it as constant tempo.
    pub fn read(preparation: &Preparation) -> Result<Option<Self>, String> {
        let Some(value) = preparation.extensions.get(FIELD) else {
            return Ok(None);
        };
        let source = value["source_sha256"]
            .as_str()
            .filter(|v| sha256(v))
            .ok_or("Reviewed beat timeline has no valid source identity")?;
        if value["version"] != 1
            || value["reviewed"] != true
            || preparation.source_sha256.as_deref() != Some(source)
        {
            return Err("Reviewed beat timeline identity or version differs".into());
        }
        let grid = Preview::from_proposal(&value["grid"])?;
        if grid.beat_count() < 2 {
            return Err("Reviewed beat timeline needs at least two beats".into());
        }
        Ok(Some(Self {
            grid: grid.into_event_clock()?,
        }))
    }
    pub fn duration(&self) -> f64 {
        self.grid.duration()
    }
    pub fn beats(&self) -> &[f64] {
        self.grid.beats()
    }
    pub fn downbeats(&self) -> &[f64] {
        self.grid.downbeats()
    }
    pub fn nearest_beat(&self, seconds: f64) -> Option<f64> {
        nearest(self.beats(), seconds)
    }
    pub fn nearest_downbeat(&self, seconds: f64) -> Option<f64> {
        nearest(self.downbeats(), seconds)
    }
    /// Fractional beat index from the actual surrounding events. No extrapolated
    /// beats before/after the observed grid, and no assumed meter or bar phase.
    pub fn beat_position(&self, seconds: f64) -> Option<f64> {
        self.grid.beat_position(seconds)
    }
    pub fn time_at_beat(&self, beat: f64) -> Option<f64> {
        self.grid.time_at_beat(beat)
    }
    pub fn advance_beats(&self, seconds: f64, beats: f64) -> Option<f64> {
        self.time_at_beat(self.beat_position(seconds)? + beats)
    }
    /// Zero-based position between supplied downbeats, not an inferred song bar
    /// number. A bar may contain any number of beats; fewer than two downbeats
    /// cannot establish an interval. Unobserved intros/tails remain unknown.
    pub fn bar_position(&self, seconds: f64) -> Option<f64> {
        self.grid.bar_position(seconds)
    }
    /// Source time within the supplied downbeat intervals. This does not infer
    /// meter, confidence, missing bars or the absolute position of song bar one.
    pub fn time_at_bar(&self, bar: f64) -> Option<f64> {
        self.grid.time_at_bar(bar)
    }
    pub fn advance_bars(&self, seconds: f64, bars: f64) -> Option<f64> {
        self.time_at_bar(self.bar_position(seconds)? + bars)
    }
}
impl SourceClock for Timeline {
    fn beat_position(&self, seconds: f64) -> Option<f64> {
        self.grid.beat_position(seconds)
    }
    fn time_at_beat(&self, beat: f64) -> Option<f64> {
        self.grid.time_at_beat(beat)
    }
    fn bar_position(&self, seconds: f64) -> Option<f64> {
        self.grid.bar_position(seconds)
    }
    fn time_at_bar(&self, bar: f64) -> Option<f64> {
        self.grid.time_at_bar(bar)
    }
    fn phrase_anchor(&self) -> Option<f64> {
        self.grid.phrase_anchor()
    }
}
#[path = "beat_timeline_cache.rs"]
mod cache;
pub use cache::Cache;

fn nearest(events: &[f64], seconds: f64) -> Option<f64> {
    // A long untracked intro/tail must not snap back to a distant known beat.
    if !seconds.is_finite() || seconds < *events.first()? || seconds > *events.last()? {
        return None;
    }
    let right = events.partition_point(|v| *v < seconds);
    match (
        right.checked_sub(1).and_then(|i| events.get(i)),
        events.get(right),
    ) {
        (Some(left), Some(right)) => Some(if seconds - left <= right - seconds {
            *left
        } else {
            *right
        }),
        (Some(value), None) | (None, Some(value)) => Some(*value),
        _ => None,
    }
}
fn sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}

/// Build an approval draft for one explicit user action. `current_source_sha256`
/// must be freshly measured by the caller, and the caller must still use the
/// preparation revision guard when saving. This function never writes anything.
pub fn review_proposal(
    original: &Preparation,
    proposal_key: &str,
    current_source_sha256: &str,
) -> Result<Preparation, String> {
    let record = original
        .extensions
        .get("analysis_proposals")
        .and_then(|records| records.get(proposal_key))
        .ok_or("Beat suggestion is no longer in this preparation snapshot")?;
    if record["analysis_type"] != "structure-proposal-1"
        || !sha256(current_source_sha256)
        || record["proposal"]["source_sha256"].as_str() != Some(current_source_sha256)
    {
        return Err("Beat suggestion does not belong to the current audio".into());
    }
    let grid = Preview::from_proposal(&record["proposal"]["structure_grid"])?;
    if grid.beat_count() < 2 {
        return Err("A silent or empty suggestion cannot become a reviewed grid".into());
    }
    let mut draft = original.clone();
    draft.source_sha256 = Some(current_source_sha256.into());
    draft.extensions.insert(
        FIELD.into(),
        json!({
            "version":1,"reviewed":true,"source_sha256":current_source_sha256,
            "grid":{"duration":grid.duration(),"beats":grid.visible_beats(0.,grid.duration()),
                "downbeats":grid.visible_downbeats(0.,grid.duration())}
        }),
    );
    // Scalar tempo/anchors stay unchanged until all consumers support variable
    // timing. No whole-analysis reviewed flag, cue, region or tag is rewritten.
    Timeline::read(&draft)?;
    Ok(draft)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    fn proposal() -> Value {
        json!({"analysis_type":"structure-proposal-1","proposal":{"source_sha256":"a".repeat(64),"structure_grid":{"duration":8.,"beats":[0.2,0.7,1.3,2.,2.8,3.7,4.7],"downbeats":[0.2,2.8]}}})
    }
    fn reviewed() -> Preparation {
        review_proposal(&unreviewed(), "one", &"a".repeat(64)).unwrap()
    }
    fn unreviewed() -> Preparation {
        let mut preparation = Preparation::default();
        preparation
            .extensions
            .insert("analysis_proposals".into(), json!({"one":proposal()}));
        preparation
    }
    #[test]
    fn drift_uses_actual_event_intervals_and_never_invents_a_meter() {
        let timeline = Timeline::read(&reviewed()).unwrap().unwrap();
        assert_eq!(timeline.nearest_beat(2.7), Some(2.8));
        assert_eq!(timeline.nearest_downbeat(1.9), Some(2.8));
        assert_eq!(timeline.beat_position(2.4), Some(3.5));
        assert_eq!(timeline.time_at_beat(5.5), Some(4.2));
        assert_eq!(timeline.advance_beats(0.7, 4.), Some(3.7));
        assert_eq!(timeline.advance_beats(0.7, 5.), Some(4.7));
        for time in [-0.1, 0., 5., f64::NAN, f64::INFINITY] {
            assert!(timeline.beat_position(time).is_none());
        }
        assert!(timeline.time_at_beat(-1.).is_none());
        assert!(timeline.time_at_beat(7.).is_none());
        assert!(timeline.advance_beats(2., f64::NAN).is_none());
        assert!(timeline.nearest_downbeat(9.).is_none());
        assert!(timeline.nearest_beat(0.).is_none());
        assert!(timeline.nearest_beat(8.).is_none());
        assert!(timeline.nearest_downbeat(4.).is_none());
    }
    #[test]
    fn every_beat_round_trips_without_flattening_tempo() {
        let timeline = Timeline::read(&reviewed()).unwrap().unwrap();
        for (index, time) in timeline.beats().iter().enumerate() {
            assert_eq!(timeline.beat_position(*time), Some(index as f64));
            assert_eq!(timeline.time_at_beat(index as f64), Some(*time));
        }
        for index in 0..60 {
            let beat = index as f64 / 10.;
            assert!(
                (timeline
                    .beat_position(timeline.time_at_beat(beat).unwrap())
                    .unwrap()
                    - beat)
                    .abs()
                    < 1e-10
            );
        }
    }
    #[test]
    fn bar_timing_preserves_a_nine_bar_phrase_with_changing_meter_and_tempo() {
        let mut beats = vec![0.2];
        let mut downbeats = beats.clone();
        for bar in 0..9 {
            let count = if bar % 2 == 0 { 3 } else { 5 };
            for _ in 0..count {
                beats.push(beats.last().unwrap() + 0.4 + bar as f64 * 0.02);
            }
            downbeats.push(*beats.last().unwrap());
        }
        let mut preparation = reviewed();
        preparation.extensions.get_mut(FIELD).unwrap()["grid"] = json!({
            "duration":downbeats.last().unwrap()+2.,"beats":beats,"downbeats":downbeats
        });
        let timeline = Timeline::read(&preparation).unwrap().unwrap();
        let first = timeline.downbeats()[0];
        let last = *timeline.downbeats().last().unwrap();
        assert_eq!(timeline.bar_position(first), Some(0.));
        assert_eq!(timeline.bar_position(last), Some(9.));
        let section = crate::section_navigation::Passage::new(first, last).unwrap();
        let countdown = crate::section_navigation::countdown(
            &timeline,
            section,
            timeline.time_at_bar(6.).unwrap(),
        )
        .unwrap();
        assert_eq!(countdown.total, 9.);
        assert_eq!(countdown.remaining, 3.);
        assert!(crate::section_navigation::countdown(&timeline, section, first - 0.01).is_none());
        assert_eq!(timeline.advance_bars(first, 9.), Some(last));
        // Nine bars are not nine groups of four beats (this fixture has35 beats).
        assert_eq!(timeline.beat_position(last), Some(35.));
        for (index, time) in timeline.downbeats().iter().enumerate() {
            assert_eq!(timeline.time_at_bar(index as f64), Some(*time));
        }
        for index in 0..90 {
            let bar = index as f64 / 10.;
            let time = timeline.time_at_bar(bar).unwrap();
            assert!((timeline.bar_position(time).unwrap() - bar).abs() < 1e-10);
        }
        assert_eq!(timeline.advance_bars(last, -9.), Some(first));
        assert!(timeline.bar_position(first - 0.001).is_none());
        assert!(timeline.bar_position(last + 0.001).is_none());
        assert!(timeline.advance_bars(last, 1.).is_none());
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(timeline.bar_position(invalid).is_none());
            assert!(timeline.time_at_bar(invalid).is_none());
            assert!(timeline.advance_bars(first, invalid).is_none());
        }
    }
    #[test]
    fn absent_or_single_downbeats_never_invent_a_four_beat_bar() {
        for downbeats in [json!([]), json!([0.2])] {
            let mut preparation = reviewed();
            preparation.extensions.get_mut(FIELD).unwrap()["grid"]["downbeats"] = downbeats;
            let timeline = Timeline::read(&preparation).unwrap().unwrap();
            assert_eq!(timeline.beat_position(0.2), Some(0.));
            assert!(timeline.bar_position(0.2).is_none());
            assert!(timeline.time_at_bar(0.).is_none());
            assert!(timeline.advance_bars(0.2, 0.).is_none());
        }
    }
    #[test]
    fn runtime_cache_revalidates_changed_source_or_record() {
        let mut p = reviewed();
        let mut cache = Cache::default();
        let first = cache.read(&p).unwrap().unwrap();
        assert!(std::sync::Arc::ptr_eq(
            &first,
            &cache.read(&p).unwrap().unwrap()
        ));
        p.extensions.get_mut(FIELD).unwrap()["version"] = json!(2);
        assert!(cache.read(&p).is_err());
        p = reviewed();
        p.source_sha256 = Some("b".repeat(64));
        assert!(cache.read(&p).is_err());
        p.extensions.remove(FIELD);
        assert!(cache.read(&p).unwrap().is_none());
    }
    #[test]
    fn proposal_review_is_a_draft_and_preserves_every_other_field() {
        let mut original = Preparation {
            bpm: Some(120.),
            beat_offset: Some(0.1),
            cue_in: 2.,
            cue_out: Some(7.),
            manual_override: true,
            ..Default::default()
        };
        original.extensions = unreviewed().extensions;
        original.extensions.insert(
            "owner_metadata".into(),
            json!({"cues":[2.,3.],"regions":[[2.,4.]],"genre":"R&B"}),
        );
        let before = original.clone();
        let mut draft = review_proposal(&original, "one", &"a".repeat(64)).unwrap();
        assert!(draft.extensions.remove(FIELD).is_some());
        draft.source_sha256 = original.source_sha256.clone();
        assert_eq!(draft, original);
        assert_eq!(original, before);
    }
    #[test]
    fn legacy_is_distinct_from_invalid_or_unreviewed_timing() {
        assert!(Timeline::read(&Preparation::default()).unwrap().is_none());
        for (field, value) in [
            ("reviewed", json!(false)),
            ("version", json!(2)),
            ("source_sha256", json!("b".repeat(64))),
        ] {
            let mut preparation = reviewed();
            preparation.extensions.get_mut(FIELD).unwrap()[field] = value;
            assert!(Timeline::read(&preparation).is_err());
        }
        let mut preparation = reviewed();
        preparation.source_sha256 = Some("b".repeat(64));
        assert!(Timeline::read(&preparation).is_err());
        assert!(review_proposal(&unreviewed(), "one", &"b".repeat(64)).is_err());
        assert!(review_proposal(&unreviewed(), "missing", &"a".repeat(64)).is_err());
        let mut empty = unreviewed();
        empty.extensions.get_mut("analysis_proposals").unwrap()["one"]["proposal"]["structure_grid"]
            ["beats"] = json!([]);
        assert!(review_proposal(&empty, "one", &"a".repeat(64)).is_err());
    }
    #[test]
    fn automatic_publication_cannot_replace_a_reviewed_variable_grid() {
        let root = tempfile::tempdir().unwrap();
        let relative = std::path::Path::new("generated.wav");
        let audio = root.path().join(relative);
        std::fs::write(&audio, b"Generated variable-grid ownership fixture").unwrap();
        let hash = crate::preparation::fingerprint(&audio).unwrap();
        let mut base = unreviewed();
        base.bpm = Some(120.);
        base.extensions.get_mut("analysis_proposals").unwrap()["one"]["proposal"]["source_sha256"] =
            json!(hash);
        let original = review_proposal(&base, "one", &hash).unwrap();
        crate::preparation::save(root.path(), relative, &original).unwrap();
        let (saved, revision) = crate::preparation::load_with_revision(&audio).unwrap();
        let lease = match crate::coordination::Lease::claim(
            root.path(),
            relative,
            crate::engine_api::JOB_TYPE,
            "generated-worker",
            std::time::Duration::from_secs(30),
        )
        .unwrap()
        {
            crate::coordination::Claimed::Owned(lease) => lease,
            _ => panic!("Fresh generated fixture must own its claim"),
        };
        let mut automatic = saved.clone();
        automatic.bpm = Some(128.);
        automatic.extensions.remove(FIELD);
        crate::preparation::publish_claimed(
            root.path(),
            relative,
            &automatic,
            revision.as_deref(),
            &lease,
        )
        .unwrap();
        let after = crate::preparation::load(&audio).unwrap();
        assert_eq!(after.extensions[FIELD], saved.extensions[FIELD]);
        assert_eq!(after.bpm, saved.bpm);
        assert!(Timeline::read(&after).unwrap().is_some());
        assert_eq!(
            std::fs::read(audio).unwrap(),
            b"Generated variable-grid ownership fixture"
        );
    }
}
