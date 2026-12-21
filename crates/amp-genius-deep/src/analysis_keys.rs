//! AMP's existing 24-key chroma estimator, shared by whole-track analysis and
//! future windowed analysis. Extraction only: thresholds, stable tie ordering,
//! confidence and Camelot spelling retain the previous estimator's behavior.

/// Correlations in chromatic tonic order: C major, C minor, C# major, C# minor,
/// ... B minor. These are signed correlations, not calibrated probabilities.
/// Input is the nonnegative finite chroma accumulated by the native analyzer.
pub(super) fn correlations(chroma: &[f64; 12]) -> [f64; 24] {
    let major = [6., 0.1, 2., 0.1, 4., 2., 0.1, 4., 0.1, 2., 0.1, 1.5];
    let minor = [6., 0.1, 2., 4., 0.1, 2., 0.1, 4., 2., 0.1, 1.5, 0.1];
    std::array::from_fn(|state| {
        let tonic = state / 2;
        let profile = if state % 2 == 1 { minor } else { major };
        let rotated = std::array::from_fn(|i| profile[(i + 12 - tonic) % 12]);
        correlation(chroma, &rotated)
    })
}

fn correlation(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let am = a.iter().sum::<f64>() / 12.;
    let bm = b.iter().sum::<f64>() / 12.;
    let num = (0..12).map(|i| (a[i] - am) * (b[i] - bm)).sum::<f64>();
    let den = ((0..12).map(|i| (a[i] - am).powi(2)).sum::<f64>()
        * (0..12).map(|i| (b[i] - bm).powi(2)).sum::<f64>())
    .sqrt();
    if den > 0. { num / den } else { 0. }
}
pub(super) fn estimate(chroma: &[f64; 12]) -> (Option<String>, Option<String>, f64) {
    let mut scores: Vec<_> = correlations(chroma)
        .into_iter()
        .enumerate()
        .map(|(state, score)| (score, state / 2, state % 2 == 1))
        .collect();
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, tonic, minor) = scores[0];
    let confidence = ((best - scores[1].0) * 4.).clamp(0., 1.);
    if best < 0.45 || confidence < 0.06 {
        return (None, None, confidence);
    }
    let (key, camelot) = spelling(tonic * 2 + usize::from(minor));
    (Some(key), Some(camelot), confidence)
}
/// State indices are emitted only by the bounded24-state estimator.
pub(super) fn spelling(state: usize) -> (String, String) {
    let tonic = state / 2;
    let minor = state % 2 == 1;
    let names = [
        "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
    ];
    let wheel = if minor {
        [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10]
    } else {
        [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1]
    };
    (
        format!("{} {}", names[tonic], if minor { "minor" } else { "major" }),
        format!("{}{}", wheel[tonic], if minor { "A" } else { "B" }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tonic_and_mode_has_the_expected_state_and_camelot_name() {
        let major = [6., 0.1, 2., 0.1, 4., 2., 0.1, 4., 0.1, 2., 0.1, 1.5];
        let minor = [6., 0.1, 2., 4., 0.1, 2., 0.1, 4., 2., 0.1, 1.5, 0.1];
        let names = [
            "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        for (tonic, name) in names.into_iter().enumerate() {
            for (mode, profile, wheels, suffix, spelling) in [
                (
                    0,
                    major,
                    [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1],
                    "B",
                    "major",
                ),
                (
                    1,
                    minor,
                    [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10],
                    "A",
                    "minor",
                ),
            ] {
                let chroma = std::array::from_fn(|i| profile[(i + 12 - tonic) % 12]);
                let scores = correlations(&chroma);
                let winner = scores
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .unwrap()
                    .0;
                assert_eq!(winner, tonic * 2 + mode);
                assert!((scores[winner] - 1.).abs() < 1e-12);
                let (key, camelot, confidence) = estimate(&chroma);
                assert_eq!(key, Some(format!("{name} {spelling}")));
                assert_eq!(camelot, Some(format!("{}{suffix}", wheels[tonic])));
                assert!(confidence >= 0.06);
            }
        }
    }

    #[test]
    fn positive_gain_keeps_all_state_scores_and_estimate() {
        let chroma = [9., 0.3, 1.2, 0.1, 5., 1., 0.2, 4., 0.1, 1.5, 0.2, 0.8];
        let expected = correlations(&chroma);
        let (key, camelot, confidence) = estimate(&chroma);
        for gain in [0.001, 0.5, 2., 1000.] {
            let scaled = chroma.map(|value| value * gain);
            for (actual, expected) in correlations(&scaled).into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-12);
            }
            let actual = estimate(&scaled);
            assert_eq!(actual.0, key);
            assert_eq!(actual.1, camelot);
            assert!((actual.2 - confidence).abs() < 1e-12);
        }
    }

    #[test]
    fn silence_and_uniform_evidence_remain_unknown() {
        for chroma in [[0.; 12], [1.; 12]] {
            assert_eq!(correlations(&chroma), [0.; 24]);
            assert_eq!(estimate(&chroma), (None, None, 0.));
        }
    }
}
