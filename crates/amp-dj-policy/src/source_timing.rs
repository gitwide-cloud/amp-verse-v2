//! Shared source-clock launch decisions. Hosts own identity, review and audio I/O.
use serde::{Deserialize, Serialize};
#[path = "event_clock.rs"]
mod events;
pub use events::EventClock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Timing {
    Immediate,
    #[default]
    Beat,
    Bar,
    Phrase8,
    Phrase16,
    Phrase32,
}
impl Timing {
    pub fn phrase_beats(self) -> Option<f64> {
        match self {
            Self::Phrase8 => Some(8.),
            Self::Phrase16 => Some(16.),
            Self::Phrase32 => Some(32.),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Immediate => "Immediately",
            Self::Beat => "Next beat",
            Self::Bar => "Next bar",
            Self::Phrase8 => "8-beat phrase",
            Self::Phrase16 => "16-beat phrase",
            Self::Phrase32 => "32-beat phrase",
        }
    }
}

/// Observed beat/bar coordinates, or a host-approved periodic partner. Unknown
/// intros, tails, bar phase or anchors return None; hosts must not extrapolate
/// variable events or substitute a display tempo. Source/review validation stays
/// in the host adapter, before crossing this interface.
pub trait SourceClock {
    fn beat_position(&self, seconds: f64) -> Option<f64>;
    fn time_at_beat(&self, beat: f64) -> Option<f64>;
    fn bar_position(&self, seconds: f64) -> Option<f64>;
    fn time_at_bar(&self, bar: f64) -> Option<f64>;
    fn phrase_anchor(&self) -> Option<f64>;
}

/// One source-time launch, not continuous tempo warping. No allocation or I/O on
/// a successful decision. Construct and call on the control path.
pub struct Alignment {
    entry: f64,
    desired: f64,
    timing: Timing,
    rates: [f64; 2],
}
impl Alignment {
    pub fn new(entry: f64, desired: f64, timing: Timing, rates: [f64; 2]) -> Result<Self, String> {
        if ![entry, desired, rates[0], rates[1]]
            .iter()
            .all(|v| v.is_finite())
            || entry < 0.
            || desired < 0.
            || rates.iter().any(|r| *r <= 0.)
        {
            return Err("Invalid source-time alignment position or playback rate".into());
        }
        Ok(Self {
            entry,
            desired,
            timing,
            rates,
        })
    }
    /// Last compatible boundary at/before the desired outgoing source time.
    /// Legacy half-time/periodic routing remains the host's existing policy.
    pub fn before(
        &self,
        outgoing: &impl SourceClock,
        incoming: &impl SourceClock,
    ) -> Result<Option<f64>, String> {
        if self.timing == Timing::Immediate {
            return Ok(None);
        }
        let phase = coordinate(incoming, self.entry, self.timing)
            .ok_or("Incoming entry is outside observed timing or lacks the requested anchor")?
            .rem_euclid(1.);
        let desired_coordinate = coordinate(outgoing, self.desired, self.timing)
            .ok_or("Outgoing exit is outside observed timing or lacks the requested anchor")?;
        let selected = (desired_coordinate - phase).floor() + phase;
        let at = at(outgoing, selected, self.timing)
            .filter(|at| at.is_finite() && *at >= 0. && *at <= self.desired + 1e-9)
            .ok_or("No observed outgoing boundary precedes the requested exit")?;
        let out_period = beat_seconds(outgoing, at)
            .filter(|v| *v > 0.)
            .ok_or("Outgoing boundary has no complete observed beat interval")?;
        let in_period = beat_seconds(incoming, self.entry)
            .filter(|v| *v > 0.)
            .ok_or("Incoming entry has no complete observed beat interval")?;
        let out_seconds = out_period / self.rates[0];
        let in_seconds = in_period / self.rates[1];
        if ![out_seconds, in_seconds]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
            || (out_seconds / in_seconds - 1.).abs() > 0.0005
        {
            return Err("Local beat intervals do not match at the selected playback rates".into());
        }
        let difference = (outgoing
            .beat_position(at)
            .ok_or("Outgoing beat phase is unknown")?
            - incoming
                .beat_position(self.entry)
                .ok_or("Incoming beat phase is unknown")?)
        .rem_euclid(1.);
        if !difference.is_finite() || difference.min(1. - difference) * out_seconds > 0.01 {
            return Err(
                "Requested bar or phrase boundary does not align the observed beat phases".into(),
            );
        }
        Ok(Some(at))
    }
}
fn coordinate(clock: &impl SourceClock, seconds: f64, timing: Timing) -> Option<f64> {
    if let Some(beats) = timing.phrase_beats() {
        return Some(
            (clock.beat_position(seconds)? - clock.beat_position(clock.phrase_anchor()?)?) / beats,
        );
    }
    if timing == Timing::Bar {
        return clock.bar_position(seconds);
    }
    clock.beat_position(seconds)
}
fn at(clock: &impl SourceClock, coordinate: f64, timing: Timing) -> Option<f64> {
    if let Some(beats) = timing.phrase_beats() {
        return clock
            .time_at_beat(clock.beat_position(clock.phrase_anchor()?)? + coordinate * beats);
    }
    if timing == Timing::Bar {
        return clock.time_at_bar(coordinate);
    }
    clock.time_at_beat(coordinate)
}
fn beat_seconds(clock: &impl SourceClock, seconds: f64) -> Option<f64> {
    let beat = clock.beat_position(seconds)?.floor();
    Some(clock.time_at_beat(beat + 1.)? - clock.time_at_beat(beat)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Clock {
        period: f64,
        beats_per_bar: f64,
        phrase: Option<f64>,
    }
    impl SourceClock for Clock {
        fn beat_position(&self, seconds: f64) -> Option<f64> {
            Some(seconds / self.period)
        }
        fn time_at_beat(&self, beat: f64) -> Option<f64> {
            Some(beat * self.period)
        }
        fn bar_position(&self, seconds: f64) -> Option<f64> {
            Some(seconds / self.period / self.beats_per_bar)
        }
        fn time_at_bar(&self, bar: f64) -> Option<f64> {
            Some(bar * self.beats_per_bar * self.period)
        }
        fn phrase_anchor(&self) -> Option<f64> {
            self.phrase
        }
    }
    fn clock(period: f64) -> Clock {
        Clock {
            period,
            beats_per_bar: 4.,
            phrase: None,
        }
    }
    #[test]
    fn clock_local_rates_and_bar_coordinates_decide_the_launch() {
        assert_eq!(
            Alignment::new(1., 4.3, Timing::Beat, [1., 2.])
                .unwrap()
                .before(&clock(0.5), &clock(1.))
                .unwrap(),
            Some(4.)
        );
        assert!(
            Alignment::new(1., 4.3, Timing::Beat, [1., 1.])
                .unwrap()
                .before(&clock(0.5), &clock(1.))
                .unwrap_err()
                .contains("Local beat intervals")
        );
        let outgoing = Clock {
            beats_per_bar: 5.,
            ..clock(0.5)
        };
        let incoming = Clock {
            beats_per_bar: 3.,
            ..clock(0.5)
        };
        assert_eq!(
            Alignment::new(1.5, 7.6, Timing::Bar, [1.; 2])
                .unwrap()
                .before(&outgoing, &incoming)
                .unwrap(),
            Some(7.5)
        );
    }
    #[test]
    fn phrase_requires_an_explicit_anchor_and_immediate_uses_no_clock() {
        let mut incoming = clock(0.5);
        let mut outgoing = clock(0.5);
        let request = Alignment::new(0., 8.1, Timing::Phrase8, [1.; 2]).unwrap();
        assert!(
            request
                .before(&outgoing, &incoming)
                .unwrap_err()
                .contains("Incoming entry")
        );
        incoming.phrase = Some(0.);
        outgoing.phrase = Some(0.);
        assert_eq!(request.before(&outgoing, &incoming).unwrap(), Some(8.));
        assert_eq!(
            Alignment::new(0., 8., Timing::Immediate, [1.; 2])
                .unwrap()
                .before(&clock(f64::NAN), &clock(f64::NAN))
                .unwrap(),
            None
        );
    }
    #[test]
    fn invalid_requests_and_unrepresentable_playback_intervals_are_errors() {
        for value in [f64::NAN, f64::INFINITY, -1.] {
            assert!(Alignment::new(value, 1., Timing::Beat, [1.; 2]).is_err());
            assert!(Alignment::new(0., value, Timing::Beat, [1.; 2]).is_err());
            assert!(Alignment::new(0., 1., Timing::Beat, [value, 1.]).is_err());
        }
        assert!(Alignment::new(0., 1., Timing::Beat, [0., 1.]).is_err());
        assert!(
            Alignment::new(0., 1., Timing::Beat, [1e-308; 2])
                .unwrap()
                .before(&clock(1e308), &clock(1e308))
                .is_err()
        );
    }
}
