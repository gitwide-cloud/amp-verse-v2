//! Pure section navigation over host-validated source clocks. No I/O or allocation.
//! Hosts retain source identity, generation guards and explicit user approval.
use crate::source_timing::SourceClock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passage {
    start: f64,
    end: f64,
}
impl Passage {
    pub fn new(start: f64, end: f64) -> Option<Self> {
        (start.is_finite() && end.is_finite() && start >= 0. && end > start)
            .then_some(Self { start, end })
    }
    pub fn start(self) -> f64 {
        self.start
    }
    pub fn end(self) -> f64 {
        self.end
    }
    fn contains(self, position: f64) -> bool {
        position.is_finite() && position >= self.start && position < self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarCountdown {
    pub total: f64,
    pub remaining: f64,
}
/// Preserve odd bars and partial bars. Unknown observed coverage stays unknown.
pub fn countdown(
    clock: &impl SourceClock,
    section: Passage,
    position: f64,
) -> Option<BarCountdown> {
    if !section.contains(position) {
        return None;
    }
    let start = clock.bar_position(section.start)?;
    let end = clock.bar_position(section.end)?;
    let now = clock.bar_position(position)?;
    if ![start, end, now].iter().all(|v| v.is_finite()) || end <= start || now < start || now > end
    {
        return None;
    }
    Some(BarCountdown {
        total: end - start,
        remaining: end - now,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhraseSync {
    pub source_position: f64,
    pub beat_shift: i64,
    pub error_seconds: f64,
}
/// Move only the incoming source by whole observed beats, inside its current
/// section. Never extrapolate missing events or move more than one section.
/// Rates convert source seconds to wall seconds; the outgoing deck is untouched.
pub fn phrase_sync(
    incoming: &impl SourceClock,
    section: Passage,
    incoming_position: f64,
    outgoing_remaining: f64,
    incoming_rate: f64,
) -> Option<PhraseSync> {
    if !section.contains(incoming_position)
        || !outgoing_remaining.is_finite()
        || outgoing_remaining <= 0.
        || !incoming_rate.is_finite()
        || incoming_rate <= 0.
    {
        return None;
    }
    let desired = section.end - outgoing_remaining * incoming_rate;
    if !section.contains(desired) {
        return None;
    }
    let current_beat = incoming.beat_position(incoming_position)?;
    let desired_beat = incoming.beat_position(desired)?;
    if ![current_beat, desired_beat].iter().all(|v| v.is_finite()) {
        return None;
    }
    let delta = desired_beat - current_beat;
    // Source clocks are bounded by the host, but don't trust an unbounded float
    // conversion or a malformed adapter. No beat-index-sized loop is needed.
    if delta.abs() > 1_000_000. {
        return None;
    }
    [delta.floor() as i64, delta.ceil() as i64]
        .into_iter()
        .filter_map(|shift| {
            let at = incoming.time_at_beat(current_beat + shift as f64)?;
            if !section.contains(at) || (at - incoming_position).abs() > section.end - section.start
            {
                return None;
            }
            let error = ((section.end - at) / incoming_rate - outgoing_remaining).abs();
            error.is_finite().then_some(PhraseSync {
                source_position: at,
                beat_shift: shift,
                error_seconds: error,
            })
        })
        .min_by(|a, b| {
            a.error_seconds
                .total_cmp(&b.error_seconds)
                .then_with(|| a.beat_shift.abs().cmp(&b.beat_shift.abs()))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpDecision {
    Wait,
    Fire,
    Expired,
    Cancelled,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueuedJump {
    boundary: f64,
    target: f64,
    generation: u64,
}
impl QueuedJump {
    pub fn boundary(self) -> f64 {
        self.boundary
    }
    pub fn target(self) -> f64 {
        self.target
    }

    /// Fix the boundary before preparation starts; loading never rolls it forward.
    pub fn new(section: Passage, position: f64, target: f64, generation: u64) -> Option<Self> {
        (section.contains(position) && target.is_finite() && target >= 0.).then_some(Self {
            boundary: section.end,
            target,
            generation,
        })
    }
    /// Called against the renderer's source clock. The owner consumes this plan
    /// on every terminal result, so Fire cannot be replayed. `source_step` is the
    /// actual preceding advancement, retained across callback rate changes. No timer.
    pub fn decision(
        self,
        position: f64,
        ready: bool,
        generation: u64,
        source_step: f64,
    ) -> JumpDecision {
        if generation != self.generation {
            return JumpDecision::Cancelled;
        }
        if !position.is_finite() || !source_step.is_finite() || source_step <= 0. {
            return JumpDecision::Cancelled;
        }
        if position < self.boundary {
            return JumpDecision::Wait;
        }
        let tolerance = 4. * f64::EPSILON * position.abs().max(self.boundary.abs()).max(1.);
        if !ready || position - self.boundary >= source_step - tolerance {
            return JumpDecision::Expired;
        }
        JumpDecision::Fire
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Clock {
        beats: Vec<f64>,
        bars: Vec<f64>,
    }
    fn position(values: &[f64], at: f64) -> Option<f64> {
        if !at.is_finite() || at < *values.first()? || at > *values.last()? {
            return None;
        }
        let right = values.partition_point(|v| *v <= at).min(values.len() - 1);
        if right == 0 {
            return Some(0.);
        }
        let left = right - 1;
        Some(left as f64 + (at - values[left]) / (values[right] - values[left]))
    }
    fn time(values: &[f64], at: f64) -> Option<f64> {
        if !at.is_finite() || at < 0. || at > (values.len() - 1) as f64 {
            return None;
        }
        let i = at.floor() as usize;
        Some(if i + 1 == values.len() {
            values[i]
        } else {
            values[i] + at.fract() * (values[i + 1] - values[i])
        })
    }
    impl SourceClock for Clock {
        fn beat_position(&self, at: f64) -> Option<f64> {
            position(&self.beats, at)
        }
        fn time_at_beat(&self, at: f64) -> Option<f64> {
            time(&self.beats, at)
        }
        fn bar_position(&self, at: f64) -> Option<f64> {
            position(&self.bars, at)
        }
        fn time_at_bar(&self, at: f64) -> Option<f64> {
            time(&self.bars, at)
        }
        fn phrase_anchor(&self) -> Option<f64> {
            None
        }
    }
    fn clock(bpm: f64) -> Clock {
        Clock {
            beats: (0..=160).map(|b| b as f64 * 60. / bpm).collect(),
            bars: (0..=40).map(|b| b as f64 * 240. / bpm).collect(),
        }
    }
    #[test]
    fn malformed_navigation_is_refused_before_scheduling() {
        for (start, end) in [(0., 0.), (-1., 2.), (0., f64::INFINITY), (f64::NAN, 2.)] {
            assert!(Passage::new(start, end).is_none());
        }
        let s = Passage::new(2., 10.).unwrap();
        assert_eq!((s.start(), s.end()), (2., 10.));
        assert!(QueuedJump::new(s, 10., 0., 1).is_none());
        assert!(QueuedJump::new(s, 4., f64::NAN, 1).is_none());
        let jump = QueuedJump::new(s, 4., 20., 1).unwrap();
        assert_eq!((jump.boundary(), jump.target()), (10., 20.));
        assert_eq!(
            jump.decision(f64::NAN, true, 1, 1. / 48000.),
            JumpDecision::Cancelled
        );
        assert_eq!(jump.decision(10., true, 1, 0.), JumpDecision::Cancelled);
    }

    #[test]
    fn odd_bars_and_partial_remaining_are_not_rounded() {
        let c = clock(120.);
        let s = Passage::new(4., 22.).unwrap();
        assert_eq!(
            countdown(&c, s, 9.),
            Some(BarCountdown {
                total: 9.,
                remaining: 6.5
            })
        );
        assert!(countdown(&c, s, 22.).is_none());
        assert!(countdown(&c, Passage::new(0., 1000.).unwrap(), 2.).is_none());
    }
    #[test]
    fn sync_uses_whole_beats_and_retains_fractional_phase() {
        for bpm in [90., 128., 174.] {
            let c = clock(bpm);
            let end = 32. * 60. / bpm;
            let current = 7.25 * 60. / bpm;
            let s = Passage::new(0., end).unwrap();
            let before = c.beat_position(current).unwrap();
            for rate in [0.9, 1., 1.1] {
                let plan = phrase_sync(&c, s, current, 6., rate).unwrap();
                assert!(
                    (c.beat_position(plan.source_position).unwrap()
                        - before
                        - plan.beat_shift as f64)
                        .abs()
                        < 1e-10
                );
                assert!(plan.error_seconds <= 60. / bpm / rate);
                assert!((plan.source_position - current).abs() <= end);
            }
        }
    }
    #[test]
    fn sync_follows_variable_events_and_refuses_unobserved_positions() {
        let c = Clock {
            beats: vec![0., 0.5, 1.1, 1.8, 2.6, 3.5, 4.5, 5.6, 6.8],
            bars: vec![0., 2.6, 6.8],
        };
        let s = Passage::new(0., 6.8).unwrap();
        let plan = phrase_sync(&c, s, 1.1, 2.3, 1.).unwrap();
        assert_eq!(plan.source_position, 4.5);
        assert_eq!(plan.beat_shift, 4);
        assert!(phrase_sync(&c, s, 1.1, 20., 1.).is_none());
        assert!(phrase_sync(&c, s, 1.1, 2., 0.).is_none());
    }
    #[test]
    fn a_full_sample_late_is_expired_even_with_float_rounding() {
        for boundary in [0.5, 1000.] {
            let plan = QueuedJump::new(Passage::new(0., boundary).unwrap(), 0., 0., 1).unwrap();
            assert_eq!(
                plan.decision(boundary + 0.001, true, 1, 0.001),
                JumpDecision::Expired
            );
            assert_eq!(
                plan.decision(boundary + 0.0005, true, 1, 0.001),
                JumpDecision::Fire
            );
        }
    }

    #[test]
    fn fixed_jump_never_rolls_forward_when_decode_is_late() {
        for bpm in [90., 128., 174.] {
            let end = 32. * 60. / bpm;
            let plan = QueuedJump::new(Passage::new(0., end).unwrap(), end - 1., 4., 7).unwrap();
            let step = 1.1 / 48000.;
            assert_eq!(
                plan.decision(end - step, false, 7, step),
                JumpDecision::Wait
            );
            assert_eq!(plan.decision(end, false, 7, step), JumpDecision::Expired);
            assert_eq!(plan.decision(end, true, 7, step), JumpDecision::Fire);
            assert_eq!(
                plan.decision(end + 0.5 * step, true, 7, step),
                JumpDecision::Fire
            );
            assert_eq!(
                plan.decision(end + step, true, 7, step),
                JumpDecision::Expired
            );
            assert_eq!(plan.decision(end, true, 8, step), JumpDecision::Cancelled);
        }
    }
}
