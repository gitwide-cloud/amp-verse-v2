//! Shared bounded UI/control snapshot. No file IO or parsing on unchanged updates.
use crate::{
    Preparation,
    beat_timeline::{self, Timeline},
};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct Cache {
    key: Option<Key>,
    present: bool,
    grid: Option<Arc<Timeline>>,
    pub error: Option<String>,
}
#[derive(Clone)]
enum Key {
    Rejected(&'static str),
    Events {
        source: String,
        duration: f64,
        beats: Vec<f64>,
        downbeats: Vec<f64>,
    },
}
struct Candidate<'a> {
    source: &'a str,
    duration: f64,
    beats: &'a [serde_json::Value],
    downbeats: &'a [serde_json::Value],
}
impl Candidate<'_> {
    fn matches(&self, key: &Key) -> bool {
        let Key::Events {
            source,
            duration,
            beats,
            downbeats,
        } = key
        else {
            return false;
        };
        let equal = |raw: &[serde_json::Value], saved: &[f64]| {
            raw.len() == saved.len()
                && raw
                    .iter()
                    .zip(saved)
                    .all(|(raw, saved)| raw.as_f64() == Some(*saved))
        };
        self.source == source
            && self.duration == *duration
            && equal(self.beats, beats)
            && equal(self.downbeats, downbeats)
    }
    fn key(&self) -> Result<Key, String> {
        let numbers = |raw: &[serde_json::Value]| {
            raw.iter()
                .map(|value| {
                    value
                        .as_f64()
                        .ok_or_else(|| "Beat grid contains a nonnumeric event".to_string())
                })
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Key::Events {
            source: self.source.into(),
            duration: self.duration,
            beats: numbers(self.beats)?,
            downbeats: numbers(self.downbeats)?,
        })
    }
}
// Admission reads only the version1 contract. Unknown fields are never walked,
// retained or cloned. Even rejected/future records have bounded cache-check work.
fn admit(preparation: Option<&Preparation>) -> Result<Option<Candidate<'_>>, &'static str> {
    let Some(p) = preparation else {
        return Ok(None);
    };
    let Some(record) = p.extensions.get(beat_timeline::FIELD) else {
        return Ok(None);
    };
    if p.extensions.get("sync_source_changed") == Some(&serde_json::Value::Bool(true)) {
        return Err("Saved timing belongs to changed audio");
    }
    if record["version"] != 1 || record["reviewed"] != true {
        return Err("Saved timing is not a supported reviewed grid");
    }
    let source = record["source_sha256"]
        .as_str()
        .filter(|source| {
            source.len() == 64
                && source
                    .bytes()
                    .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
        })
        .ok_or("Saved timing has no valid audio identity")?;
    if p.source_sha256.as_deref() != Some(source) {
        return Err("Saved timing belongs to different audio");
    }
    let grid = &record["grid"];
    let duration = grid["duration"]
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0. && *v <= 600.)
        .ok_or("Saved timing has an invalid duration")?;
    let events = |name: &str| {
        grid[name]
            .as_array()
            .filter(|events| events.len() <= 30_000)
            .map(Vec::as_slice)
            .ok_or("Saved timing is missing events or exceeds the display budget")
    };
    let beats = events("beats")?;
    let downbeats = events("downbeats")?;
    if !beats
        .iter()
        .chain(downbeats)
        .all(|value| value.as_f64().is_some())
    {
        return Err("Saved timing contains nonnumeric events");
    }
    Ok(Some(Candidate {
        source,
        duration,
        beats,
        downbeats,
    }))
}
impl Cache {
    pub fn read(&mut self, preparation: &Preparation) -> Result<Option<Arc<Timeline>>, String> {
        self.update(Some(preparation));
        match &self.error {
            Some(error) => Err(error.clone()),
            None => Ok(self.grid.clone()),
        }
    }
    pub fn update(&mut self, preparation: Option<&Preparation>) {
        let admission = admit(preparation);
        match (&admission, &self.key) {
            (Ok(None), None) => return,
            (Err(reason), Some(Key::Rejected(previous))) if reason == previous => return,
            (Ok(Some(candidate)), Some(key)) if candidate.matches(key) => return,
            _ => {}
        }
        self.present = !matches!(admission, Ok(None));
        self.key = None;
        self.grid = None;
        self.error = None;
        match admission {
            Ok(None) => {}
            Err(reason) => {
                self.key = Some(Key::Rejected(reason));
                self.error = Some(reason.into());
            }
            Ok(Some(candidate)) => {
                match candidate.key() {
                    Ok(key) => self.key = Some(key),
                    Err(error) => {
                        self.error = Some(error);
                        return;
                    }
                }
                match preparation.map(Timeline::read).transpose() {
                    Ok(grid) => self.grid = grid.flatten().map(Arc::new),
                    Err(error) => self.error = Some(error),
                }
            }
        }
    }
    pub fn present(&self) -> bool {
        self.present
    }
    pub fn beats(&self, start: f64, end: f64) -> &[f64] {
        self.grid
            .as_ref()
            .map_or(&[], |grid| visible(grid.beats(), start, end))
    }
    pub fn downbeats(&self, start: f64, end: f64) -> &[f64] {
        self.grid
            .as_ref()
            .map_or(&[], |grid| visible(grid.downbeats(), start, end))
    }
}
fn visible(events: &[f64], start: f64, end: f64) -> &[f64] {
    if !start.is_finite() || !end.is_finite() || end < start {
        return &[];
    }
    &events
        [events.partition_point(|time| *time < start)..events.partition_point(|time| *time <= end)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    pub(super) fn preparation() -> Preparation {
        let source = "a".repeat(64);
        let mut p = Preparation {
            source_sha256: Some(source.clone()),
            bpm: Some(120.),
            beat_offset: Some(0.),
            ..Preparation::default()
        };
        p.extensions.insert(
            beat_timeline::FIELD.into(),
            json!({"version":1,"reviewed":true,"source_sha256":source,
            "grid":{"duration":8.,"beats":[0.5,1.03,1.61,2.25,2.96,4.5],"downbeats":[2.25]}}),
        );
        p
    }
    #[test]
    fn unchanged_and_cue_only_frames_reuse_the_parsed_events() {
        let mut p = preparation();
        let mut cache = Cache::default();
        cache.update(Some(&p));
        let parsed = cache.grid.clone().unwrap();
        for _ in 0..100 {
            cache.update(Some(&p));
            assert!(Arc::ptr_eq(&parsed, cache.grid.as_ref().unwrap()));
        }
        p.cue_in = 2.;
        cache.update(Some(&p));
        assert!(Arc::ptr_eq(&parsed, cache.grid.as_ref().unwrap()));
        assert_eq!(cache.beats(0., 3.), &[0.5, 1.03, 1.61, 2.25, 2.96]);
        assert!(cache.beats(-1., 0.4).is_empty());
        assert!(cache.beats(5., 8.).is_empty());
        assert_eq!(cache.downbeats(0., 8.), &[2.25]);
    }
    #[test]
    fn full_size_grid_reuses_the_snapshot_without_event_reconstruction() {
        let mut p = preparation();
        let beats: Vec<_> = (0..30000).map(|i| i as f64 * 0.02).collect();
        p.extensions.get_mut(beat_timeline::FIELD).unwrap()["grid"] = json!({
            "duration":600.,"beats":beats,"downbeats":[0.,2.,4.]
        });
        let mut cache = Cache::default();
        cache.update(Some(&p));
        let parsed = cache.grid.clone().unwrap();
        for _ in 0..100 {
            cache.update(Some(&p));
            assert!(Arc::ptr_eq(&parsed, cache.grid.as_ref().unwrap()));
        }
        assert_eq!(cache.beats(0., 600.).len(), 30000);
    }
    #[test]
    fn unknown_payloads_and_oversized_arrays_are_not_retained_by_the_cache() {
        let mut p = preparation();
        let mut cache = Cache::default();
        cache.update(Some(&p));
        let parsed = cache.grid.clone().unwrap();
        p.extensions.get_mut(beat_timeline::FIELD).unwrap()["unknown"] =
            json!(vec!["uninterpreted"; 100_000]);
        cache.update(Some(&p));
        assert!(
            Arc::ptr_eq(&parsed, cache.grid.as_ref().unwrap()),
            "Unknown data does not change interpreted timing"
        );
        let Some(Key::Events {
            beats, downbeats, ..
        }) = &cache.key
        else {
            panic!("Expected bounded timing key")
        };
        assert_eq!(beats.len() + downbeats.len(), 7);
        p.extensions.get_mut(beat_timeline::FIELD).unwrap()["grid"]["beats"] =
            json!(vec![0.; 30_001]);
        cache.update(Some(&p));
        assert!(matches!(cache.key, Some(Key::Rejected(_))));
        assert!(cache.error.is_some());
        assert!(cache.grid.is_none());
        p.extensions.get_mut(beat_timeline::FIELD).unwrap()["grid"]["beats"] =
            json!([0.5, 1.3, 2.2]);
        cache.update(Some(&p));
        assert!(cache.error.is_none());
        assert_eq!(cache.beats(0., 3.), &[0.5, 1.3, 2.2]);
    }
    #[test]
    fn source_record_and_removal_changes_invalidate_the_snapshot() {
        let mut p = preparation();
        let mut cache = Cache::default();
        cache.update(Some(&p));
        p.extensions.get_mut(beat_timeline::FIELD).unwrap()["grid"]["beats"][1] = json!(1.1);
        cache.update(Some(&p));
        assert_eq!(cache.beats(1., 1.2), &[1.1]);
        p.source_sha256 = Some("b".repeat(64));
        cache.update(Some(&p));
        assert!(cache.present());
        assert!(cache.error.is_some());
        assert!(cache.beats(0., 8.).is_empty());
        p.extensions.remove(beat_timeline::FIELD);
        cache.update(Some(&p));
        assert!(!cache.present());
        assert!(cache.error.is_none());
    }
    #[test]
    fn future_stale_and_changed_source_records_never_become_scalar_grids() {
        for change in ["version", "reviewed", "sync_source_changed"] {
            let mut p = preparation();
            match change {
                "version" => {
                    p.extensions.get_mut(beat_timeline::FIELD).unwrap()["version"] = json!(99)
                }
                "reviewed" => {
                    p.extensions.get_mut(beat_timeline::FIELD).unwrap()["reviewed"] = json!(false)
                }
                _ => {
                    p.extensions.insert(change.into(), json!(true));
                }
            }
            let mut cache = Cache::default();
            cache.update(Some(&p));
            assert!(cache.present());
            assert!(cache.error.is_some());
            assert!(cache.beats(0., 8.).is_empty());
            cache.update(None);
            assert!(!cache.present());
            assert!(cache.error.is_none());
        }
    }
}
