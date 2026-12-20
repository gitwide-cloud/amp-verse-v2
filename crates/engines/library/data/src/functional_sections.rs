//! Pure optional-model postprocessing. No inference, IO or saved-preparation changes.
//! Independent peak selection over the All-In-One event/functional head contract.
use serde::{Deserialize, Serialize};
const FPS: f64 = 100.;
const MAX_FRAMES: usize = 32768;
const LABELS: [Label; 10] = [
    Label::Start,
    Label::End,
    Label::Intro,
    Label::Outro,
    Label::Break,
    Label::Bridge,
    Label::Inst,
    Label::Solo,
    Label::Verse,
    Label::Chorus,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    Unknown,
    Start,
    End,
    Intro,
    Outro,
    Break,
    Bridge,
    Inst,
    Solo,
    Verse,
    Chorus,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub start: f64,
    pub end: f64,
    pub label: Label,
    /// Count observed downbeat intervals; never round to 4/8/16 bars.
    pub bars: Option<u32>,
    /// One-based position relative to the first supplied downbeat, not assumed bar1.
    pub start_bar: Option<u32>,
    pub confidence: f64,
    pub source: String,
}
fn sigmoid(value: f32) -> f64 {
    let value = f64::from(value);
    if value >= 0. {
        1. / (1. + (-value).exp())
    } else {
        let e = value.exp();
        e / (1. + e)
    }
}
fn probabilities(row: &[f32]) -> [f64; 10] {
    let max = row[3..].iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut values: [f64; 10] =
        std::array::from_fn(|i| (f64::from(row[i + 3]) - f64::from(max)).exp());
    let sum: f64 = values.iter().sum();
    for value in &mut values {
        *value /= sum;
    }
    values
}
fn nearest(downbeats: &[f64], time: f64) -> f64 {
    let i = downbeats.partition_point(|v| *v < time);
    match (
        i.checked_sub(1).and_then(|i| downbeats.get(i)),
        downbeats.get(i),
    ) {
        (Some(a), Some(b)) => {
            if time - a <= b - time {
                *a
            } else {
                *b
            }
        }
        (Some(a), None) => *a,
        (None, Some(b)) => *b,
        _ => time,
    }
}
fn downbeat_index(downbeats: &[f64], time: f64) -> Option<usize> {
    let i = downbeats.partition_point(|v| *v < time - 0.000001);
    downbeats
        .get(i)
        .filter(|v| (**v - time).abs() <= 0.000001)
        .map(|_| i)
}
/// Decode raw [T,13] values at100fps. Exact audio duration may have a partial hop.
/// Downbeats are optional explicit events; absent events leave bar counts unknown.
pub fn decode(values: &[f32], samples: usize, downbeats: &[f64]) -> Result<Vec<Section>, String> {
    let frames = samples.div_ceil(441);
    let duration = samples as f64 / 44100.;
    if !(1..=MAX_FRAMES).contains(&frames)
        || values.len() != frames * 13
        || values.iter().any(|v| !v.is_finite())
        || downbeats.len() > MAX_FRAMES
        || downbeats
            .iter()
            .any(|v| !v.is_finite() || *v < 0. || *v > duration)
        || downbeats.windows(2).any(|v| v[1] <= v[0])
    {
        return Err("Functional section logits, exact duration or downbeat events differ".into());
    }
    let activity: Vec<_> = values
        .as_chunks::<13>()
        .0
        .iter()
        .map(|row| sigmoid(row[2]))
        .collect();
    let mut boundaries = vec![0.];
    // Suppress plateaus and broad noise: local97-frame maxima must exceed their
    // surrounding24-second mean by0.05 and be strongest within12 seconds. These
    // are explicit heuristic choices, not a claim of upstream decoder parity.
    let mut prefix = vec![0.; frames + 1];
    for (i, value) in activity.iter().enumerate() {
        prefix[i + 1] = prefix[i] + value;
    }
    for i in 1..frames.saturating_sub(1) {
        let value = activity[i];
        if value <= activity[i - 1] || value < activity[i + 1] {
            continue;
        }
        let a = i.saturating_sub(48);
        let b = (i + 49).min(frames);
        if activity[a..b].iter().any(|v| *v > value) {
            continue;
        }
        let a = i.saturating_sub(1200);
        let b = (i + 1201).min(frames);
        if activity[a..i].iter().any(|v| *v >= value)
            || activity[i + 1..b].iter().any(|v| *v > value)
            || value - (prefix[b] - prefix[a]) / ((b - a) as f64) < 0.05
        {
            continue;
        }
        let time = nearest(downbeats, i as f64 / FPS);
        if time >= 0.5
            && time <= duration - 0.5
            && time > *boundaries.last().ok_or("Section start missing")?
        {
            boundaries.push(time);
        }
    }
    boundaries.push(duration);
    let mut sections = Vec::new();
    for pair in boundaries.windows(2) {
        let start = (pair[0] * FPS).floor() as usize;
        let end = ((pair[1] * FPS).ceil() as usize).min(frames);
        if end <= start {
            return Err("Snapped section contains no model frames".into());
        }
        let mut sums = [0.; 10];
        for row in values[start * 13..end * 13].as_chunks::<13>().0 {
            for (sum, value) in sums.iter_mut().zip(probabilities(row)) {
                *sum += value;
            }
        }
        let label = (0..10)
            .max_by(|a, b| sums[*a].total_cmp(&sums[*b]))
            .ok_or("Section label missing")?;
        let first = downbeat_index(downbeats, pair[0]);
        let last = downbeat_index(downbeats, pair[1]);
        let confidence = sums[label] / (end - start) as f64;
        sections.push(Section {
            start: pair[0],
            end: pair[1],
            label: if confidence >= 0.2 {
                LABELS[label]
            } else {
                Label::Unknown
            },
            bars: first
                .zip(last)
                .and_then(|(a, b)| b.checked_sub(a))
                .filter(|v| *v > 0)
                .map(|v| v as u32),
            start_bar: first.map(|v| v as u32 + 1),
            confidence,
            source: "model".into(),
        });
    }
    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(seconds: usize, first_label: usize, next: Option<(usize, usize)>) -> Vec<f32> {
        let mut values = vec![-10.; seconds * 100 * 13];
        for (i, row) in values.as_chunks_mut::<13>().0.iter_mut().enumerate() {
            let label = next
                .filter(|(at, _)| i >= at * 100)
                .map_or(first_label, |(_, label)| label);
            row[3 + label] = 10.;
        }
        if let Some((at, _)) = next {
            values[at * 100 * 13 + 2] = 10.;
        }
        values
    }
    #[test]
    fn nine_bar_chorus_is_not_rounded_to_a_phrase_multiple() {
        let values = fixture(34, 9, Some((18, 8)));
        let downbeats: Vec<_> = (0..=17).map(|i| i as f64 * 2.).collect();
        let sections = decode(&values, 34 * 44100, &downbeats).unwrap();
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].label, Label::Chorus);
        assert_eq!(sections[0].bars, Some(9));
        assert_eq!(sections[1].start_bar, Some(10));
        assert_eq!(sections[1].label, Label::Verse);
        assert_eq!(sections[1].bars, Some(8));
    }
    #[test]
    fn steady_verse_has_no_invented_chorus_or_unobserved_bars() {
        let values = fixture(20, 8, None);
        let sections = decode(&values, 20 * 44100, &[]).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].label, Label::Verse);
        assert_eq!(sections[0].bars, None);
        assert_eq!(sections[0].start_bar, None);
        assert!(sections[0].confidence > 0.99);
        let uncertain = decode(&vec![0.; 20 * 100 * 13], 20 * 44100, &[]).unwrap();
        assert_eq!(uncertain.len(), 1);
        assert_eq!(uncertain[0].label, Label::Unknown);
    }
    #[test]
    fn downbeat_snap_keeps_exact_tail_and_extreme_logits_finite() {
        let mut values = fixture(34, 9, Some((18, 8)));
        for row in values.as_chunks_mut::<13>().0 {
            row[3] = f32::MIN;
            row[11] = f32::MAX;
        }
        let downbeats: Vec<_> = (0..=17)
            .map(|i| i as f64 * 2. + 0.08)
            .filter(|v| *v < 34.)
            .collect();
        let sections = decode(&values, 34 * 44100 - 1, &downbeats).unwrap();
        assert_eq!(sections[0].end, 18.08);
        assert_eq!(
            sections.last().unwrap().end,
            (34 * 44100 - 1) as f64 / 44100.
        );
        assert!(sections.iter().all(|s| s.confidence.is_finite()));
    }
    #[test]
    fn malformed_results_and_grid_are_rejected() {
        assert!(decode(&[], 0, &[]).is_err());
        assert!(decode(&[], 441, &[]).is_err());
        let mut values = fixture(20, 8, None);
        values[0] = f32::NAN;
        assert!(decode(&values, 20 * 44100, &[]).is_err());
        let values = fixture(20, 8, None);
        for grid in [vec![2., 1.], vec![1., 1.], vec![f64::NAN], vec![21.]] {
            assert!(decode(&values, 20 * 44100, &grid).is_err());
        }
    }
    #[test]
    fn endpoint_activation_does_not_manufacture_a_twenty_millisecond_section() {
        let mut values = fixture(20, 8, None);
        values[(2000 - 3) * 13 + 2] = 10.;
        let sections = decode(&values, 20 * 44100, &[]).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].end, 20.);
    }
}
