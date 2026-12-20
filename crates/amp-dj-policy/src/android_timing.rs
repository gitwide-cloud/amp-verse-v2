//! Bounded synchronous JNI copies. Never runs on the PCM/render callback.
use crate::source_timing::{Alignment, EventClock, SourceClock, Timing};
use jni::{
    Env, EnvUnowned,
    errors::ThrowRuntimeExAndDefault,
    objects::{JClass, JDoubleArray},
    sys::{jboolean, jdouble, jint},
};
use std::fmt;

#[derive(Debug)]
enum TimingError {
    Jni(jni::errors::Error),
    Refused(String),
}
impl From<jni::errors::Error> for TimingError {
    fn from(error: jni::errors::Error) -> Self {
        Self::Jni(error)
    }
}
impl fmt::Display for TimingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Jni(error) => error.fmt(f),
            Self::Refused(message) => message.fmt(f),
        }
    }
}
impl std::error::Error for TimingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Jni(error) => Some(error),
            Self::Refused(_) => None,
        }
    }
}
fn refused(message: &str) -> TimingError {
    TimingError::Refused(message.into())
}
fn anchor(value: f64) -> Result<Option<f64>, TimingError> {
    if value.is_nan() {
        return Ok(None);
    }
    if !value.is_finite() || value < 0. {
        return Err(refused("Source clock anchor is invalid"));
    }
    Ok(Some(value))
}
struct ClockSpec {
    variable: jboolean,
    duration: f64,
    bpm: f64,
    offset: f64,
    bar: f64,
    phrase: f64,
}
enum Clock {
    Events(EventClock),
    Periodic {
        bpm: f64,
        offset: f64,
        bar: Option<f64>,
        phrase: Option<f64>,
    },
}
impl Clock {
    fn new(spec: ClockSpec, beats: Vec<f64>, bars: Vec<f64>) -> Result<Self, TimingError> {
        let phrase = anchor(spec.phrase)?;
        match spec.variable {
            true => EventClock::new(spec.duration, beats, bars, phrase)
                .map(Self::Events)
                .map_err(TimingError::Refused),
            false => {
                if !beats.is_empty()
                    || !bars.is_empty()
                    || !spec.bpm.is_finite()
                    || !(40. ..=300.).contains(&spec.bpm)
                    || !spec.offset.is_finite()
                    || spec.offset < 0.
                {
                    return Err(refused("Approved scalar source clock is invalid"));
                }
                Ok(Self::Periodic {
                    bpm: spec.bpm,
                    offset: spec.offset,
                    bar: anchor(spec.bar)?,
                    phrase,
                })
            }
        }
    }
}
impl SourceClock for Clock {
    fn beat_position(&self, seconds: f64) -> Option<f64> {
        match self {
            Self::Events(clock) => clock.beat_position(seconds),
            Self::Periodic { bpm, offset, .. } => Some((seconds - offset) * bpm / 60.),
        }
    }
    fn time_at_beat(&self, beat: f64) -> Option<f64> {
        match self {
            Self::Events(clock) => clock.time_at_beat(beat),
            Self::Periodic { bpm, offset, .. } => Some(offset + beat * 60. / bpm),
        }
    }
    fn bar_position(&self, seconds: f64) -> Option<f64> {
        match self {
            Self::Events(clock) => clock.bar_position(seconds),
            Self::Periodic { bpm, bar, .. } => Some((seconds - (*bar)?) * bpm / 240.),
        }
    }
    fn time_at_bar(&self, value: f64) -> Option<f64> {
        match self {
            Self::Events(clock) => clock.time_at_bar(value),
            Self::Periodic { bpm, bar, .. } => Some((*bar)? + value * 240. / bpm),
        }
    }
    fn phrase_anchor(&self) -> Option<f64> {
        match self {
            Self::Events(clock) => clock.phrase_anchor(),
            Self::Periodic { phrase, .. } => *phrase,
        }
    }
}
fn copy(env: &Env<'_>, array: &JDoubleArray<'_>, length: usize) -> Result<Vec<f64>, TimingError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(length)
        .map_err(|_| refused("Not enough memory for source event arrays"))?;
    values.resize(length, 0.);
    array.get_region(env, 0, &mut values)?;
    Ok(values)
}

/// Identity/review authority is checked by the Java host before this call.
/// Null arrays and all errors throw; the JNI numeric default is never success.
#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_SharedDjLogic_sourceBoundary<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    out_beats: JDoubleArray<'caller>,
    out_bars: JDoubleArray<'caller>,
    in_beats: JDoubleArray<'caller>,
    in_bars: JDoubleArray<'caller>,
    outgoing_variable: jboolean,
    incoming_variable: jboolean,
    outgoing_duration: jdouble,
    incoming_duration: jdouble,
    outgoing_bpm: jdouble,
    outgoing_offset: jdouble,
    outgoing_bar: jdouble,
    outgoing_phrase: jdouble,
    incoming_bpm: jdouble,
    incoming_offset: jdouble,
    incoming_bar: jdouble,
    incoming_phrase: jdouble,
    entry: jdouble,
    desired: jdouble,
    timing: jint,
    outgoing_rate: jdouble,
    incoming_rate: jdouble,
) -> jdouble {
    env.with_env(|env| -> Result<f64, TimingError> {
        let mut lengths = [0usize; 4];
        let mut total = 0usize;
        // Inspect ALL lengths before allocating or copying ANY input.
        for (index, array) in [&out_beats, &out_bars, &in_beats, &in_bars]
            .into_iter()
            .enumerate()
        {
            if array.is_null() {
                return Err(refused("Source event arrays are required"));
            }
            let length = array.len(env)?;
            if length > 30_000 {
                return Err(refused("Source event array exceeds 30,000 events"));
            }
            total = total
                .checked_add(length)
                .filter(|n| *n <= 120_000)
                .ok_or_else(|| refused("Combined source event arrays exceed 120,000 events"))?;
            lengths[index] = length;
        }
        let mode = match timing {
            1 => Timing::Beat,
            2 => Timing::Bar,
            3 => Timing::Phrase8,
            4 => Timing::Phrase16,
            5 => Timing::Phrase32,
            _ => return Err(refused("Scheduled source timing mode is invalid")),
        };
        if !outgoing_variable && !incoming_variable {
            return Err(refused(
                "Legacy source pairs must use the existing scalar scheduler",
            ));
        }
        let request = Alignment::new(entry, desired, mode, [outgoing_rate, incoming_rate])
            .map_err(TimingError::Refused)?;
        let outgoing = Clock::new(
            ClockSpec {
                variable: outgoing_variable,
                duration: outgoing_duration,
                bpm: outgoing_bpm,
                offset: outgoing_offset,
                bar: outgoing_bar,
                phrase: outgoing_phrase,
            },
            copy(env, &out_beats, lengths[0])?,
            copy(env, &out_bars, lengths[1])?,
        )?;
        let incoming = Clock::new(
            ClockSpec {
                variable: incoming_variable,
                duration: incoming_duration,
                bpm: incoming_bpm,
                offset: incoming_offset,
                bar: incoming_bar,
                phrase: incoming_phrase,
            },
            copy(env, &in_beats, lengths[2])?,
            copy(env, &in_bars, lengths[3])?,
        )?;
        request
            .before(&outgoing, &incoming)
            .map_err(TimingError::Refused)?
            .ok_or_else(|| refused("No scheduled source launch was selected"))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
