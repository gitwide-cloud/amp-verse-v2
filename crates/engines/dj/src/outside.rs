// A temporary grid for Open With. Use 10 ms stereo RMS attack windows
// over the first minute and prefer embedded tempo when available.
pub fn grid(samples: &[f32], tag: Option<f64>) -> (Option<f64>, f64) {
    let mut prev = 0.;
    let attacks: Vec<f64> = samples
        .as_chunks::<960>()
        .0
        .iter()
        .take(6000)
        .map(|slice| {
            let level = (slice.iter().map(|&v| v * v).sum::<f32>() as f64 / 960.).sqrt();
            let delta = (level - prev).max(0.);
            prev = level;
            delta
        })
        .collect();
    if attacks.len() < 300 {
        return (tag, 0.);
    }
    let bpm = tag.or_else(|| {
        let energy = attacks.iter().map(|a| a * a).sum::<f64>();
        let mut best = (energy * 0.18, 0);
        for lag in 33..=85 {
            let score = attacks
                .iter()
                .zip(&attacks[lag..])
                .map(|(a, b)| a * b)
                .sum::<f64>();
            if score > best.0 {
                best = (score, lag);
            }
        }
        (best.1 > 0).then(|| 6000. / best.1 as f64)
    });
    let Some(tempo) = bpm else { return (None, 0.) };
    let period = 6000. / tempo;
    let mut phases = vec![0.; period.ceil() as usize];
    for (i, a) in attacks.iter().enumerate() {
        phases[(i as f64 % period) as usize] += a;
    }
    let phase = phases
        .iter()
        .enumerate()
        .filter(|(_, v)| **v > 0.)
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map_or(0, |(i, _)| i);
    (bpm, phase as f64 / 100.)
}

#[test]
fn grid_matches_click_track_and_leaves_silence_unknown() {
    let mut samples = vec![0.; 96000 * 6];
    assert_eq!(grid(&samples, None), (None, 0.));
    for i in (9600..samples.len()).step_by(48000) {
        samples[i..i + 960].fill(0.8);
    }
    assert_eq!(grid(&samples, None), (Some(120.), 0.1));
    assert_eq!(grid(&samples, Some(90.)).0, Some(90.));
}
