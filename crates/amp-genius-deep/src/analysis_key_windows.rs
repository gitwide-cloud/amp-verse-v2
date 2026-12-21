//! Bounded original 24-state Viterbi smoothing over normalized chroma windows.
//! No models, file IO, or learned parameters. Musical accuracy needs listening.
use super::keys;

pub(super) const MAX_WINDOWS: usize = 8192;
#[derive(Debug, Clone)]
pub(super) struct Segment {
    pub start: f64,
    pub end: f64,
    pub state: Option<usize>,
    pub confidence: f64,
}
struct Window {
    start: f64,
    end: f64,
    section_start: bool,
    chroma: [f64; 12],
    frames: usize,
}

/// Frames are ordered source-time chroma, normalized individually so a loud
/// chord cannot outweigh an entire quieter passage. Memory is bounded by time
/// windows, never sample count. Eight bars assumes 4/4 and is only a measurement
/// window, not a claim that the estimated grid has a verified downbeat.
pub(super) fn build(
    frames: impl IntoIterator<Item = (f64, [f64; 12])>,
    duration: f64,
    bpm: Option<f64>,
    section_starts: &[f64],
) -> Result<Vec<Segment>, String> {
    build_with_windows(frames, duration, bpm, section_starts, None)
}
pub(super) fn build_with_windows(
    frames: impl IntoIterator<Item = (f64, [f64; 12])>,
    duration: f64,
    bpm: Option<f64>,
    section_starts: &[f64],
    measured_starts: Option<&[f64]>,
) -> Result<Vec<Segment>, String> {
    if !duration.is_finite() || !(0. ..=21600.).contains(&duration) || duration == 0. {
        return Err("Invalid key-analysis duration".into());
    }
    let span = match bpm {
        Some(bpm) if bpm.is_finite() && (40. ..=240.).contains(&bpm) => 32. * 60. / bpm,
        Some(_) => return Err("Invalid key-analysis tempo".into()),
        None => 16.,
    };
    if section_starts.len() > MAX_WINDOWS {
        return Err("Too many key-analysis sections".into());
    }
    let mut bounds = vec![0., duration];
    if let Some(starts) = measured_starts {
        if starts.len() > MAX_WINDOWS {
            return Err("Too many measured key windows".into());
        }
        let mut previous = -1.;
        for &start in starts {
            if !start.is_finite() || start < 0. || start >= duration || start <= previous {
                return Err("Invalid measured key windows".into());
            }
            bounds.push(start);
            previous = start;
        }
    } else {
        let mut at = span;
        while at < duration {
            bounds.push(at);
            at += span;
        }
    }
    for &start in section_starts {
        if !start.is_finite() || start < 0. || start > duration {
            return Err("Invalid key-analysis section boundary".into());
        }
        bounds.push(start);
    }
    bounds.sort_by(f64::total_cmp);
    bounds.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    if bounds.len() > MAX_WINDOWS + 1 {
        return Err("Too many key-analysis windows".into());
    }
    let mut windows: Vec<_> = bounds
        .windows(2)
        .map(|b| Window {
            start: b[0],
            end: b[1],
            section_start: section_starts.iter().any(|s| (*s - b[0]).abs() < 1e-6),
            chroma: [0.; 12],
            frames: 0,
        })
        .collect();
    accumulate(&mut windows, frames, duration)?;
    let mut scores = [0.; 24];
    let mut paths = Vec::with_capacity(windows.len());
    for window in &windows {
        let emission = keys::correlations(&window.chroma);
        let weight = ((window.end - window.start) / span).min(1.);
        let change = if window.section_start { 0.35 } else { 0.65 };
        let mut next = [0.; 24];
        let mut back = [0u8; 24];
        for (state, (next_value, previous_state)) in next.iter_mut().zip(&mut back).enumerate() {
            let mut best = (scores[state], state);
            for (other, &score) in scores.iter().enumerate() {
                let cost = score - if other == state { 0. } else { change };
                if cost > best.0 {
                    best = (cost, other);
                }
            }
            *next_value = best.0 + emission[state] * weight;
            *previous_state = best.1 as u8;
        }
        let maximum = next.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        scores = next.map(|s| s - maximum);
        paths.push(back);
    }
    let mut state = (0..24)
        .max_by(|&a, &b| scores[a].total_cmp(&scores[b]))
        .unwrap_or(0);
    let mut states = vec![0; windows.len()];
    for i in (0..windows.len()).rev() {
        states[i] = state;
        state = paths[i][state] as usize;
    }
    let mut result: Vec<Segment> = Vec::new();
    for (window, state) in windows.iter().zip(states) {
        let evidence = keys::correlations(&window.chroma);
        let competitor = evidence
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != state)
            .map(|(_, v)| *v)
            .fold(f64::NEG_INFINITY, f64::max);
        let confidence = ((evidence[state] - competitor) * 4.).clamp(0., 1.);
        let known = window.frames > 0 && evidence[state] >= 0.45 && confidence >= 0.06;
        let segment = Segment {
            start: window.start,
            end: window.end,
            state: known.then_some(state),
            confidence: if known { confidence } else { 0. },
        };
        if let Some(last) = result.last_mut()
            && last.state == segment.state
        {
            let before = last.end - last.start;
            let added = segment.end - segment.start;
            last.confidence =
                (last.confidence * before + segment.confidence * added) / (before + added);
            last.end = segment.end;
        } else {
            result.push(segment);
        }
    }
    Ok(result)
}

fn accumulate(
    windows: &mut [Window],
    frames: impl IntoIterator<Item = (f64, [f64; 12])>,
    duration: f64,
) -> Result<(), String> {
    let mut index = 0;
    let mut previous = -1.;
    for (seconds, chroma) in frames {
        if !seconds.is_finite()
            || seconds < previous
            || seconds < 0.
            || seconds > duration
            || chroma.iter().any(|v| !v.is_finite() || *v < 0.)
        {
            return Err("Invalid or unordered key-analysis frame".into());
        }
        previous = seconds;
        if seconds == duration {
            continue;
        }
        while index + 1 < windows.len() && seconds >= windows[index].end {
            index += 1;
        }
        let total: f64 = chroma.iter().sum();
        if !total.is_finite() {
            return Err("Key-analysis frame overflow".into());
        }
        if total > 1e-12 {
            let window = &mut windows[index];
            for (sum, value) in window.chroma.iter_mut().zip(chroma) {
                *sum += value / total;
            }
            window.frames += 1;
        }
    }
    Ok(())
}
/// Independent full-section estimates, in addition to the smoothed timeline.
/// Original boundaries remain intact; no eight-bar fragmentation is substituted.
pub(super) fn sections(
    frames: impl IntoIterator<Item = (f64, [f64; 12])>,
    duration: f64,
    starts: &[f64],
) -> Result<Vec<Segment>, String> {
    if !duration.is_finite() || duration <= 0. || duration > 21600. || starts.len() > MAX_WINDOWS {
        return Err("Invalid key section bounds".into());
    }
    let mut bounds = vec![0.];
    for (i, &start) in starts.iter().enumerate() {
        if i == 0 && start == 0. {
            continue;
        }
        if !start.is_finite() || start <= *bounds.last().unwrap_or(&0.) || start >= duration {
            return Err("Unordered key section boundaries".into());
        }
        bounds.push(start);
    }
    bounds.push(duration);
    if bounds.len() > MAX_WINDOWS + 1 {
        return Err("Too many full-section key estimates".into());
    }
    let mut windows: Vec<_> = bounds
        .windows(2)
        .map(|b| Window {
            start: b[0],
            end: b[1],
            section_start: true,
            chroma: [0.; 12],
            frames: 0,
        })
        .collect();
    accumulate(&mut windows, frames, duration)?;
    Ok(windows
        .iter()
        .map(|w| {
            let scores = keys::correlations(&w.chroma);
            let mut ranked: Vec<_> = scores.into_iter().enumerate().collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            let (state, best) = ranked[0];
            let confidence = ((best - ranked[1].1) * 4.).clamp(0., 1.);
            let known = w.frames > 0 && best >= 0.45 && confidence >= 0.06;
            Segment {
                start: w.start,
                end: w.end,
                state: known.then_some(state),
                confidence: if known { confidence } else { 0. },
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chord(tonic: usize) -> [f64; 12] {
        let profile = [6., 0.1, 2., 0.1, 4., 2., 0.1, 4., 0.1, 2., 0.1, 1.5];
        std::array::from_fn(|i| profile[(i + 12 - tonic) % 12])
    }
    fn frames(duration: usize, change: impl Fn(usize) -> [f64; 12]) -> Vec<(f64, [f64; 12])> {
        (0..duration * 4)
            .map(|i| (i as f64 / 4., change(i / 4)))
            .collect()
    }
    #[test]
    fn semitone_change_at_bar33_and_steady_track() {
        let changed = build(
            frames(128, |s| chord(usize::from(s >= 64))),
            128.,
            Some(120.),
            &[0., 64.],
        )
        .unwrap();
        assert_eq!(changed.len(), 2);
        assert_eq!(changed[0].state, Some(0));
        assert_eq!(changed[1].state, Some(2));
        assert!((changed[1].start - 64.).abs() <= 2.);
        let steady = build(frames(128, |_| chord(0)), 128., Some(120.), &[]).unwrap();
        assert_eq!(steady.len(), 1);
        assert_eq!(steady[0].state, Some(0));
    }
    #[test]
    fn short_conflicting_fragment_does_not_invent_modulation() {
        let result = build(
            frames(128, |s| chord(usize::from((65..66).contains(&s)))),
            128.,
            Some(120.),
            &[],
        )
        .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].state, Some(0));
    }
    #[test]
    fn silence_stays_unknown_and_gain_does_not_change_timeline() {
        let silence = build(frames(32, |_| [0.; 12]), 32., None, &[]).unwrap();
        assert_eq!(silence.len(), 1);
        assert_eq!(silence[0].state, None);
        let run = |gain| {
            build(
                frames(128, |s| chord(usize::from(s >= 64)).map(|v| v * gain)),
                128.,
                Some(120.),
                &[64.],
            )
            .unwrap()
        };
        let a = run(0.01);
        let b = run(100.);
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            assert_eq!(a.state, b.state);
            assert_eq!(a.start, b.start);
            assert!((a.confidence - b.confidence).abs() < 1e-10);
        }
    }
    #[test]
    fn section_estimates_keep_full_original_sections_and_all_states() {
        let major = [6., 0.1, 2., 0.1, 4., 2., 0.1, 4., 0.1, 2., 0.1, 1.5];
        let minor = [6., 0.1, 2., 4., 0.1, 2., 0.1, 4., 2., 0.1, 1.5, 0.1];
        for tonic in 0..12 {
            for (mode, profile) in [(0, major), (1, minor)] {
                let chroma = std::array::from_fn(|i| profile[(i + 12 - tonic) % 12]);
                let timeline = build(frames(64, |_| chroma), 64., Some(120.), &[]).unwrap();
                assert_eq!(timeline.len(), 1);
                assert_eq!(timeline[0].state, Some(tonic * 2 + mode));
                let sections = sections(frames(64, |_| chroma), 64., &[0., 24.]).unwrap();
                assert_eq!(sections.len(), 2);
                assert_eq!((sections[0].start, sections[0].end), (0., 24.));
                assert_eq!(sections[1].state, Some(tonic * 2 + mode));
            }
        }
        assert!(
            build(frames(64, |_| [1.; 12]), 64., Some(120.), &[])
                .unwrap()
                .iter()
                .all(|s| s.state.is_none())
        );
    }

    #[test]
    fn measured_windows_follow_variable_source_bars_without_periodic_resnapping() {
        let result = build_with_windows(
            frames(100, |s| chord(usize::from(s >= 44))),
            100.,
            Some(120.),
            &[],
            Some(&[0., 20., 44., 70.]),
        )
        .unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[1].start, 44.);
        assert_eq!(result[1].state, Some(2));
        assert!(build_with_windows([], 100., Some(120.), &[], Some(&[20., 0.])).is_err());
    }

    #[test]
    fn native_fft_frames_follow_a_semitone_modulation() {
        use super::super::{FFT, RATE, chroma_engine};
        let profile = [6., 0.1, 2., 0.1, 4., 2., 0.1, 4., 0.1, 2., 0.1, 1.5];
        let mut analyzer = chroma_engine::Analyzer::new();
        let mut frames = Vec::new();
        let mut at = 0.;
        while at < 128. {
            let tonic = usize::from(at >= 64.);
            let pcm: Vec<f32> = (0..FFT)
                .map(|i| {
                    profile
                        .iter()
                        .enumerate()
                        .map(|(n, w)| {
                            let hz = 440. * 2f64.powf(((48 + n + tonic) as f64 - 69.) / 12.);
                            w * hz.sqrt()
                                * (std::f64::consts::TAU * hz * (at + i as f64 / RATE)).sin()
                                / 600.
                        })
                        .sum::<f64>() as f32
                })
                .collect();
            let mut bins = [0.; 12];
            analyzer.accumulate(&pcm, &mut bins);
            frames.push((at, bins));
            at += FFT as f64 / RATE;
        }
        let result = build(frames, 128., Some(120.), &[64.]).unwrap();
        assert_eq!(result.len(), 2, "{result:?}");
        assert_eq!(result[0].state, Some(0));
        assert_eq!(result[1].state, Some(2));
        assert!((result[1].start - 64.).abs() <= 2.);
    }

    #[test]
    fn rejects_invalid_time_chroma_and_resource_bounds() {
        assert!(build([(1., chord(0)), (0., chord(0))], 32., None, &[]).is_err());
        assert!(build([(0., [f64::NAN; 12])], 32., None, &[]).is_err());
        assert!(build([], f64::INFINITY, None, &[]).is_err());
        assert!(build([], 32., Some(0.), &[]).is_err());
        assert!(build([], 32., None, &vec![0.; MAX_WINDOWS + 1]).is_err());
    }
}
