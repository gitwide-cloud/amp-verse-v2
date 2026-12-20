//! Bounded observed coordinates. Geometry alone grants no source/review authority.
use super::SourceClock;

pub struct EventClock {
    duration: f64,
    beats: Vec<f64>,
    downbeats: Vec<f64>,
    phrase_anchor: Option<f64>,
}
impl EventClock {
    pub fn new(
        duration: f64,
        beats: Vec<f64>,
        downbeats: Vec<f64>,
        phrase_anchor: Option<f64>,
    ) -> Result<Self, String> {
        if !duration.is_finite() || duration <= 0. || duration > 600. {
            return Err("Observed grid duration is outside the supported range".into());
        }
        let sequence = |values: &[f64]| {
            values.len() <= 30_000
                && values
                    .iter()
                    .all(|v| v.is_finite() && *v >= 0. && *v <= duration)
                && values.windows(2).all(|pair| pair[1] > pair[0])
        };
        if beats.len() < 2 || !sequence(&beats) || !sequence(&downbeats) {
            return Err("Observed grid events are missing, unordered or outside the song".into());
        }
        if phrase_anchor.is_some_and(|v| !v.is_finite() || v < 0.) {
            return Err("Observed grid phrase anchor is invalid".into());
        }
        Ok(Self {
            duration,
            beats,
            downbeats,
            phrase_anchor,
        })
    }
    pub fn duration(&self) -> f64 {
        self.duration
    }
    pub fn beats(&self) -> &[f64] {
        &self.beats
    }
    pub fn downbeats(&self) -> &[f64] {
        &self.downbeats
    }
}
impl SourceClock for EventClock {
    fn beat_position(&self, seconds: f64) -> Option<f64> {
        position(&self.beats, seconds)
    }
    fn time_at_beat(&self, beat: f64) -> Option<f64> {
        event_time(&self.beats, beat)
    }
    fn bar_position(&self, seconds: f64) -> Option<f64> {
        position(&self.downbeats, seconds)
    }
    fn time_at_bar(&self, bar: f64) -> Option<f64> {
        event_time(&self.downbeats, bar)
    }
    fn phrase_anchor(&self) -> Option<f64> {
        self.phrase_anchor
    }
}
fn position(events: &[f64], seconds: f64) -> Option<f64> {
    if events.len() < 2 || !seconds.is_finite() {
        return None;
    }
    let right = events.partition_point(|v| *v <= seconds);
    let left = right.checked_sub(1)?;
    if events[left] == seconds {
        return Some(left as f64);
    }
    let end = *events.get(right)?;
    Some(left as f64 + (seconds - events[left]) / (end - events[left]))
}
fn event_time(events: &[f64], index: f64) -> Option<f64> {
    if events.len() < 2 || !index.is_finite() || index < 0. || index > (events.len() - 1) as f64 {
        return None;
    }
    let left = index.floor() as usize;
    let fraction = index.fract();
    if fraction == 0. {
        Some(events[left])
    } else {
        Some(events[left] + fraction * (events[left + 1] - events[left]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_drift_and_supplied_bar_intervals_without_extrapolation() {
        let clock = EventClock::new(
            8.,
            vec![0.2, 0.7, 1.3, 2., 2.8, 3.7, 4.7],
            vec![0.2, 2.8],
            None,
        )
        .unwrap();
        assert_eq!(clock.beat_position(2.4), Some(3.5));
        assert_eq!(clock.time_at_beat(5.5), Some(4.2));
        assert!((clock.bar_position(1.5).unwrap() - 0.5).abs() < 1e-12);
        assert!((clock.time_at_bar(0.5).unwrap() - 1.5).abs() < 1e-12);
        for seconds in [0., 5., f64::NAN, f64::INFINITY] {
            assert_eq!(clock.beat_position(seconds), None);
        }
        for beat in [-1., 7., f64::NAN] {
            assert_eq!(clock.time_at_beat(beat), None);
        }
    }
    #[test]
    fn requires_real_ordered_bounded_events_and_keeps_unknown_bars_unknown() {
        for beats in [
            vec![],
            vec![0.],
            vec![1., 0.],
            vec![0., 9.],
            vec![0., f64::NAN],
            vec![0.; 30001],
        ] {
            assert!(EventClock::new(8., beats, vec![], None).is_err());
        }
        let clock = EventClock::new(8., vec![0., 0.5], vec![], None).unwrap();
        assert_eq!(clock.bar_position(0.2), None);
        assert_eq!(clock.time_at_bar(0.), None);
        assert!(EventClock::new(601., vec![0., 0.5], vec![], None).is_err());
        assert!(EventClock::new(8., vec![0., 0.5], vec![], Some(f64::INFINITY)).is_err());
    }
}
