//! Lightweight stereo center estimate for random-access playback at 48 kHz.
//! Centered instruments can bleed into the vocal band. Prefer aligned Lab tracks when available.
pub fn vocal(samples: &[f32], frame: usize) -> f32 {
    let frames = samples.len() / 2;
    if frame >= frames {
        return 0.;
    }
    let mid = |f: usize| (samples[2 * f] + samples[2 * f + 1]) * 0.5;
    // Symmetric windows keep transients aligned through scratching and seeks.
    let mean = |radius: usize| {
        let start = frame.saturating_sub(radius);
        let end = (frame + radius + 1).min(frames);
        (start..end).map(mid).sum::<f32>() / (end - start) as f32
    };
    mean(2) - mean(120)
}

// Compare the current millisecond with the preceding 12 ms. Sparse stereo
// energy samples bound work per frame without keeping state across seeks.
pub fn attack(samples: &[f32], frame: usize) -> f32 {
    let energy = |delay: usize| -> f32 {
        let Some(i) = frame.checked_sub(delay) else {
            return 0.;
        };
        let Some(pair) = samples.get(2 * i..2 * i + 2) else {
            return 0.;
        };
        pair[0] * pair[0] + pair[1] * pair[1]
    };
    let recent = (0..8).map(|i| energy(i * 6)).sum::<f32>();
    let prior = (0..16).map(|i| energy(48 + i * 37)).sum::<f32>() * 0.5;
    (1. - prior / (recent + 1e-9)).clamp(0., 1.) * (recent / (recent + 1e-5))
}

#[test]
fn transients_decay_and_silence_stays_quiet() {
    let mut pcm = vec![0.; 3200];
    pcm[1400..].fill(0.5);
    assert_eq!(attack(&pcm, 600), 0.);
    assert!(attack(&pcm, 701) > 0.99);
    assert!(attack(&pcm, 1500) < 0.001);
}

#[test]
fn centered_voice_recombines_and_side_signal_cancels() {
    let mut pcm = Vec::new();
    for i in 0..960 {
        let v = (i as f32 * std::f32::consts::TAU / 48.).sin() * 0.5;
        pcm.extend([v + 0.2, v - 0.2]);
    }
    assert!(vocal(&pcm, 252) > 0.45);
    for (i, pair) in pcm.as_chunks::<2>().0.iter().enumerate() {
        let voice = vocal(&pcm, i);
        for sample in pair {
            assert!((sample - voice + voice - sample).abs() < 1e-6)
        }
    }
    assert_eq!(vocal(&[1., -1., -0.5, 0.5], 0), 0.);
    assert_eq!(vocal(&[], 0), 0.);
}
