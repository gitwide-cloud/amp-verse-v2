use super::*;
use realfft::RealFftPlanner;
pub const HOP: usize = 110;
const FPS: f64 = RATE / HOP as f64;
#[derive(Default)]
pub struct Frame {
    pub flux: f64,
    pub high: f64,
    pub low: f64,
    pub change: f64,
    pub vocal: bool,
    pub mfcc: [f64; 6],
}
pub struct Grid {
    pub frames: Vec<Frame>,
    pub beats: Vec<f64>,
    pub downbeats: Vec<f64>,
    pub bpm: f64,
    pub confidence: f64,
    pub drift: f64,
}
fn features(pcm: &[f32], cancel: &AtomicBool) -> Result<Vec<Frame>, String> {
    const N: usize = 512;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(N);
    let mut scratch = fft.make_scratch_vec();
    let mut input = fft.make_input_vec();
    let mut spec = fft.make_output_vec();
    let window: Vec<_> = (0..N)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())
        .collect();
    let mut previous = [0.; 257];
    let mut old_chroma = [0.; 12];
    let mut frames = Vec::with_capacity(pcm.len() / HOP + 1);
    let mel = |hz: f64| (1. + hz / 700.).ln();
    let bins: [_; 257] = std::array::from_fn(|i| {
        let hz = (i.max(1) as f64) * RATE / N as f64;
        let pitch = (69. + 12. * (hz / 440.).log2()).round() as i32;
        (
            (mel(hz) / mel(RATE / 2.) * 15.).floor() as usize,
            pitch.rem_euclid(12) as usize,
        )
    });
    let dct: [[f64; 16]; 6] = std::array::from_fn(|k| {
        std::array::from_fn(|i| {
            (std::f64::consts::PI * (k + 1) as f64 * (i as f64 + 0.5) / 16.).cos()
        })
    });
    for center in (0..pcm.len()).step_by(HOP) {
        check(cancel)?;
        for (i, x) in input.iter_mut().enumerate() {
            *x = pcm
                .get((center + i).wrapping_sub(N / 2 + HOP))
                .copied()
                .unwrap_or_default()
                * window[i];
        }
        fft.process_with_scratch(&mut input, &mut spec, &mut scratch)
            .map_err(|_| "FFT failed")?;
        let mut bands = [0.; 3];
        let mut chroma = [0.; 12];
        let mut power = [0f64; 16];
        let mut mid = 0.;
        let mut log = 0.;
        let mut harmonic = 0.;
        let mut low = 0.;
        for i in 1..spec.len() {
            let value = spec[i].norm() as f64;
            let (band, note) = bins[i];
            power[band] += value * value;
            let onset = (value - previous[i]).max(0.);
            bands[if i < 10 {
                0
            } else if i < 93 {
                1
            } else {
                2
            }] += onset;
            if i < 10 {
                low += value;
            }
            if (14..140).contains(&i) {
                mid += value;
                log += (value + 1e-9).ln();
                // Persistent bins carry harmonic content; simultaneous broadband peaks are percussive.
                let temporal = value.min(previous[i]);
                let spectral = (spec[i - 1].norm() + spec[i + 1].norm()) as f64 * 0.5;
                harmonic += value * temporal / (temporal + spectral + 1e-9);
            }
            previous[i] = value;
            chroma[note] += value;
        }
        let total = chroma.iter().sum::<f64>().max(1e-9);
        let mut change = 0.;
        for (i, c) in chroma.iter_mut().enumerate() {
            *c /= total;
            change += (*c - old_chroma[i]).abs();
        }
        old_chroma = chroma;
        let flatness = (log / 126.).exp() / (mid / 126. + 1e-9);
        let logs = power.map(|x| x.ln_1p());
        frames.push(Frame {
            flux: bands[0] + 0.3 * bands[1] + 0.2 * bands[2],
            high: bands[2],
            low,
            change,
            vocal: mid > 1. && harmonic > 0.52 * mid && flatness < 0.32,
            mfcc: dct.map(|row| row.iter().zip(logs).map(|(w, v)| w * v / 16.).sum()),
        });
    }
    Ok(frames)
}
fn tempo(x: &[Frame], prior: Option<f64>, cancel: &AtomicBool) -> Result<f64, String> {
    let ac = |lag: usize| {
        x.iter()
            .zip(x.iter().skip(lag))
            .map(|(a, b)| a.flux * b.flux)
            .sum::<f64>()
    };
    let mut corr = Vec::with_capacity(351);
    for lag in 0..=350 {
        check(cancel)?;
        corr.push(ac(lag));
    }
    let score = |lag: usize| {
        let comb = (1..=4)
            .map(|k| {
                let j = k * lag;
                corr[j - 2..=j + 2].iter().copied().fold(0., f64::max) / k as f64
            })
            .sum::<f64>();
        let octave = prior.map_or(1., |p| {
            1. + 0.45 * (-((lag as f64 - 60. * FPS / p) / 3.).powi(2)).exp()
        });
        (corr[lag] + comb) * octave
    };
    let lag = (33..=86)
        .max_by(|&a, &b| score(a).total_cmp(&score(b)))
        .unwrap();
    if score(lag) < 1e-8 {
        return Ok(prior.unwrap_or(120.));
    }
    let delta = 0.5 * (corr[lag + 1] - corr[lag - 1])
        / (2. * corr[lag] - corr[lag + 1] - corr[lag - 1]).max(1e-9);
    Ok(60. * FPS / (lag as f64 + delta.clamp(-0.5, 0.5)))
}
pub fn track(pcm: &[f32], prior: Option<f64>, cancel: &AtomicBool) -> Result<Grid, String> {
    let mut frames = features(pcm, cancel)?;
    let peak = frames.iter().map(|f| f.flux).fold(1e-9, f64::max);
    for f in &mut frames {
        f.flux = (f.flux / peak).sqrt();
    }
    let bpm = tempo(&frames, prior, cancel)?;
    let lag = 60. * FPS / bpm;
    // Ellis recurrence penalizes tempo changes in log time while allowing gradual drift.
    let lower = (lag * 0.77) as usize;
    let upper = (lag * 1.23) as usize;
    let penalties: Vec<_> = (0..=upper)
        .map(|d| 12. * (d as f64 / lag).ln().powi(2))
        .collect();
    let mut best = vec![0.; frames.len()];
    let mut back = vec![None; frames.len()];
    for (i, f) in frames.iter().enumerate() {
        check(cancel)?;
        let mut score = 0.;
        for d in lower..=upper.min(i) {
            let candidate = best[i - d] - penalties[d];
            if candidate > score {
                score = candidate;
                back[i] = Some(i - d);
            }
        }
        best[i] = score + f.flux + 0.002;
    }
    let mut at = best
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    let mut indices = vec![at];
    while let Some(i) = back[at] {
        indices.push(i);
        at = i;
    }
    indices.reverse();
    // The DP continuity reward can extrapolate a final beat into the trailing partial hop.
    if indices.len() > 1 && frames.len() - indices[indices.len() - 1] < lower / 4 {
        indices.pop();
    }
    let strength = |i: usize| {
        frames[i.saturating_sub(2)..(i + 4).min(frames.len())]
            .iter()
            .map(|f| f.low + f.flux + 0.2 * f.change)
            .fold(0., f64::max)
    };
    let mut phases = [0.; 4];
    for (k, &i) in indices.iter().enumerate() {
        phases[k % 4] += strength(i);
    }
    let phase = (0..4)
        .max_by(|&a, &b| phases[a].total_cmp(&phases[b]))
        .unwrap();
    let confidence = indices.iter().map(|&i| frames[i].flux).sum::<f64>() / indices.len() as f64;
    let beats: Vec<_> = indices.iter().map(|&i| i as f64 / FPS).collect();
    let downbeats = beats.iter().skip(phase).step_by(4).copied().collect();
    let tempo =
        |slice: &[f64]| 60. * (slice.len() - 1) as f64 / (slice[slice.len() - 1] - slice[0]);
    let (bpm, drift) = if beats.len() >= 8 {
        let mid = beats.len() / 2;
        (tempo(&beats), tempo(&beats[mid..]) - tempo(&beats[..mid]))
    } else {
        (bpm, 0.)
    };
    Ok(Grid {
        frames,
        beats,
        downbeats,
        bpm,
        confidence,
        drift,
    })
}
