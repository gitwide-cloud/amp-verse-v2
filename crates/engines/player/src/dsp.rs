mod limiter;
use ebur128::{EbuR128, Mode};
pub use limiter::LookaheadLimiter;

pub fn measure(samples: &[f32]) -> Option<f64> {
    if !samples.len().is_multiple_of(2) {
        return None;
    }
    let mut meter = EbuR128::new(2, 48000, Mode::I).ok()?;
    for block in samples.chunks(96000) {
        meter.add_frames_f32(block).ok()?;
    }
    meter.loudness_global().ok().filter(|l| l.is_finite())
}

pub fn gain(lufs: Option<f64>, target: f64) -> f32 {
    let Some(input) = lufs.filter(|l| l.is_finite()) else {
        return 1.;
    };
    if !(-24. ..=-9.).contains(&target) {
        return 1.;
    }
    let db = (target - input).clamp(-12., 9.);
    10f64.powf(db / 20.) as f32
}

pub fn limit(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1., 1.)
    } else {
        0.
    }
}

pub fn fade(elapsed: usize, total: usize) -> (f32, f32) {
    if elapsed >= total {
        return (0., 1.);
    }
    let incoming = (elapsed as f64 / total as f64) as f32;
    (1. - incoming, incoming)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_tones_normalize_to_target() {
        for input in [-8f64, -20.] {
            let amplitude = 10f64.powf(input / 20.);
            let mut samples: Vec<f32> = (0..96000)
                .flat_map(|i| {
                    let phase = std::f64::consts::TAU * i as f64 / 48.;
                    [(amplitude * phase.sin()) as f32; 2]
                })
                .collect();
            let measured = measure(&samples).unwrap();
            assert!((measured - input).abs() < 0.2, "{measured}");
            let factor = gain(Some(measured), -14.);
            let mut limiter = LookaheadLimiter::new(48000);
            for pair in samples.as_chunks_mut::<2>().0 {
                let output = limiter.process([pair[0] * factor, pair[1] * factor]);
                pair.copy_from_slice(&output.map(limit));
            }
            let actual = measure(&samples).unwrap();
            assert!((actual + 14.).abs() <= 1., "{actual}");
        }
    }
    #[test]
    fn silence_and_unknown_inputs_have_unity_gain() {
        assert_eq!(measure(&vec![0.; 96000]), None);
        assert_eq!(gain(None, -14.), 1.);
        assert_eq!(gain(Some(f64::NAN), -14.), 1.);
        assert_eq!(gain(Some(-20.), -5.), 1.);
        assert_eq!(limit(f32::NAN), 0.);
    }
    #[test]
    fn four_second_mix_ramps_by_frame() {
        let frames = 4 * 48000;
        assert_eq!(fade(0, 0), (0., 1.));
        assert_eq!(fade(0, frames), (1., 0.));
        assert_eq!(fade(frames / 2, frames), (0.5, 0.5));
        assert_eq!(fade(frames, frames), (0., 1.));
        let mixed = (0..=frames)
            .filter(|&n| {
                let (a, b) = fade(n, frames);
                a > 0. && b > 0.
            })
            .count();
        assert_eq!(mixed, frames - 1);
    }
}
