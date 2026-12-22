//! Single-model Spleeter adapter. See sherpa-onnx scripts/spleeter/{unet,separate_onnx}.py.
//! The exported graph returns sigmoid(mask) * magnitude, without phase.
use ndarray::Array4;
use ort::{session::Session, value::Tensor};
use realfft::{RealFftPlanner, num_complex::Complex};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

const SHA: &str = "24cef84aedcd1fe87c0b743ef3370ad34dc1fabf6c9014d6128a75a538c7b668";
const BYTES: usize = 19_681_017;
const FFT: usize = 4096;
const HOP: usize = 1024;
const BINS: usize = 1024;
const TIMES: usize = 512;
const CONTEXT: usize = 16;
const STEP: usize = TIMES - 2 * CONTEXT;

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    Ok(())
}

fn asset(variable: &str, name: &str) -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os(variable) {
        return Ok(path.into());
    }
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err(format!("Set {variable} for stem separation."));
    }
    let exe = std::env::current_exe().map_err(|_| "Cannot locate the application.")?;
    Ok(exe.with_file_name("stems").join(name))
}

#[cfg(windows)]
fn verified_runtime(path: &std::path::Path) -> Result<std::fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    // Only permit concurrent readers while ORT loads the verified library.
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| "Cannot open ONNX Runtime.")?;
    let mut hash = Sha256::new();
    let size = std::io::copy(
        &mut std::io::Read::by_ref(&mut file).take(14_854_689),
        &mut hash,
    )
    .map_err(|_| "Cannot verify ONNX Runtime.")?;
    if size != 14_854_688
        || format!("{:x}", hash.finalize())
            != "c7151fd9844ad7c7d18525f1177e9ef62d91e4a6ac3583d0be700554a2b2b1d6"
    {
        return Err("Expected the verified Windows x64 ONNX Runtime 1.22.1 library.".into());
    }
    Ok(file)
}

fn session() -> Result<Session, String> {
    let path = asset("AMP_STEMS_MODEL", "vocals.fp16.onnx")?;
    let mut file = std::fs::File::open(path).map_err(|_| "Cannot open the vocals model.")?;
    let meta = file
        .metadata()
        .map_err(|_| "Cannot inspect the vocals model.")?;
    if !meta.is_file() || meta.len() != BYTES as u64 {
        return Err("Unexpected vocals model size.".into());
    }
    let mut model = vec![0; BYTES];
    file.read_exact(&mut model)
        .map_err(|_| "Cannot read the vocals model.")?;
    if format!("{:x}", Sha256::digest(&model)) != SHA {
        return Err("Vocals model checksum mismatch.".into());
    }
    let path = asset("ORT_DYLIB_PATH", "onnxruntime.dll")?;
    if !path.is_absolute() || !path.is_file() {
        return Err("An absolute ONNX Runtime library path is required.".into());
    }
    #[cfg(windows)]
    let _guard = verified_runtime(&path)?;
    let runtime = path
        .into_os_string()
        .into_string()
        .map_err(|_| "Invalid ONNX Runtime path.")?;
    // Dynamic ORT initialization can panic on a missing symbol or incompatible API.
    std::panic::catch_unwind(|| {
        ort::init_from(runtime).commit()?;
        Session::builder()?
            .with_intra_threads(4)?
            .with_inter_threads(1)?
            .commit_from_memory(&model)
    })
    .map_err(|_| "Incompatible ONNX Runtime.")?
    .map_err(|_| "Cannot create the vocals inference session.".into())
}

pub(super) fn separate(pcm: &[f32], cancel: &AtomicBool) -> Result<Vec<f32>, String> {
    check(cancel)?;
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.iter().any(|v| !v.is_finite()) {
        return Err("Expected finite interleaved stereo audio.".into());
    }
    let mut session = session()?;
    process(pcm, cancel, |x| {
        let tensor = Tensor::from_array(x).map_err(|_| "Invalid input tensor.")?;
        let result = session
            .run(ort::inputs!["x"=>tensor])
            .map_err(|_| "Vocal inference failed.")?;
        let (shape, data) = result
            .get("y")
            .ok_or("Missing vocal output.")?
            .try_extract_tensor::<f32>()
            .map_err(|_| "Invalid vocal output.")?;
        if **shape != [2, 1, 512, 1024] {
            return Err("Invalid vocal tensor shape.".into());
        }
        Ok(data.to_vec())
    })
}

// Polyphase, windowed-sinc stereo conversion. Rational phase avoids drift on long songs.
fn convert(
    input: &[f32],
    frames: usize,
    from: usize,
    to: usize,
    cancel: &AtomicBool,
) -> Result<Vec<f32>, String> {
    const TAPS: usize = 32;
    const HALF: usize = TAPS / 2;
    let cutoff = (to as f64 / from as f64).min(1.);
    let phases: Vec<[f32; TAPS]> = (0..to)
        .map(|phase| {
            let mut taps = std::array::from_fn(|i| {
                let t = (i + 1) as f64 - HALF as f64 - phase as f64 / to as f64;
                let x = std::f64::consts::PI * t;
                let sinc = if x == 0. {
                    cutoff
                } else {
                    (x * cutoff).sin() / x
                };
                (sinc * (0.5 + 0.5 * (x / HALF as f64).cos())) as f32
            });
            let sum = taps.iter().sum::<f32>();
            for v in &mut taps {
                *v /= sum;
            }
            taps
        })
        .collect();
    let mut output = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        if i.is_multiple_of(4096) {
            check(cancel)?;
        }
        let center = i * from / to;
        let taps = &phases[i * from % to];
        let mut pair = [0.; 2];
        for (j, tap) in taps.iter().enumerate() {
            let k = (center + j + 1).wrapping_sub(HALF);
            if k < input.len() / 2 {
                pair[0] += input[2 * k] * tap;
                pair[1] += input[2 * k + 1] * tap;
            }
        }
        output.extend(pair);
    }
    Ok(output)
}

fn process(
    pcm: &[f32],
    cancel: &AtomicBool,
    mut predict: impl FnMut(Array4<f32>) -> Result<Vec<f32>, String>,
) -> Result<Vec<f32>, String> {
    let length = (pcm.len() / 2 * 147).div_ceil(160);
    let audio = convert(pcm, length, 160, 147, cancel)?;
    let mut vocals = vec![0.; audio.len()];
    let mut planner = RealFftPlanner::<f32>::new();
    let forward = planner.plan_fft_forward(FFT);
    let inverse = planner.plan_fft_inverse(FFT);
    let mut fs = forward.make_scratch_vec();
    let mut is = inverse.make_scratch_vec();
    let mut real = forward.make_input_vec();
    let mut spec = forward.make_output_vec();
    let window: Vec<_> = (0..FFT)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos())
        .collect();
    // Include all four Hann windows at both edges, even on sub-hop input.
    let frames = length.div_ceil(HOP) + FFT / HOP - 1;
    for base in (0..frames).step_by(STEP) {
        let count = STEP.min(frames - base);
        let mut x = Array4::zeros((2, 1, TIMES, BINS));
        let mut phase = Vec::with_capacity(count * 2 * BINS);
        for channel in 0..2 {
            for t in 0..TIMES {
                if t.is_multiple_of(16) {
                    check(cancel)?;
                }
                let frame = (base + t).wrapping_sub(CONTEXT);
                if frame >= frames {
                    continue;
                }
                let start = (frame * HOP).wrapping_sub(FFT - HOP);
                for (i, sample) in real.iter_mut().enumerate() {
                    let j = start.wrapping_add(i);
                    *sample = if j < length {
                        audio[2 * j + channel] * window[i]
                    } else {
                        0.
                    };
                }
                forward
                    .process_with_scratch(&mut real, &mut spec, &mut fs)
                    .map_err(|_| "Forward transform failed.")?;
                let keep = (CONTEXT..CONTEXT + count).contains(&t);
                for (bin, z) in spec[..BINS].iter().enumerate() {
                    let mag = z.norm();
                    x[[channel, 0, t, bin]] = mag;
                    if keep {
                        phase.push(*z / mag.max(1e-12));
                    }
                }
            }
        }
        check(cancel)?;
        let y = predict(x)?;
        if y.len() != 2 * TIMES * BINS || y.iter().any(|v| !v.is_finite()) {
            return Err("Invalid vocal magnitudes.".into());
        }
        for channel in 0..2 {
            for t in 0..count {
                if t.is_multiple_of(16) {
                    check(cancel)?;
                }
                let offset = (channel * TIMES + t + CONTEXT) * BINS;
                let index = (channel * count + t) * BINS;
                for (bin, z) in spec[..BINS].iter_mut().enumerate() {
                    *z = phase[index + bin] * y[offset + bin];
                }
                spec[0].im = 0.;
                spec[BINS..].fill(Complex::default());
                inverse
                    .process_with_scratch(&mut spec, &mut real, &mut is)
                    .map_err(|_| "Inverse transform failed.")?;
                let start = ((base + t) * HOP).wrapping_sub(FFT - HOP);
                for (i, sample) in real.iter().enumerate() {
                    let j = start.wrapping_add(i);
                    if j < length {
                        // Four overlapping squared periodic Hann windows sum to 1.5.
                        vocals[2 * j + channel] += sample * window[i] / (1.5 * FFT as f32);
                    }
                }
            }
        }
    }
    drop(audio);
    let output = convert(&vocals, pcm.len() / 2, 147, 160, cancel)?;
    if output.iter().any(|v| !v.is_finite()) {
        return Err("Invalid vocal audio.".into());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tones(n: usize) -> Vec<f32> {
        (0..n)
            .flat_map(|i| {
                let t = i as f32 * std::f32::consts::TAU / 48000.;
                [0.35 * (440. * t).sin(), 0.2 * (230. * t).sin()]
            })
            .collect()
    }
    #[test]
    fn reject_bad_audio_and_cancel_before_loading() {
        let cancel = AtomicBool::new(false);
        for p in [&[][..], &[0.], &[f32::NAN, 0.]] {
            assert!(separate(p, &cancel).is_err());
        }
        assert_eq!(
            separate(&tones(100), &AtomicBool::new(true)).unwrap_err(),
            "Cancelled"
        );
    }
    #[test]
    fn original_magnitude_restores_stereo_phase_and_gain() {
        let pcm = tones(48000 + 17);
        let out = process(&pcm, &AtomicBool::new(false), |x| {
            assert_eq!(x.shape(), &[2, 1, TIMES, BINS]);
            Ok(x.into_raw_vec_and_offset().0)
        })
        .unwrap();
        assert_eq!(out.len(), pcm.len());
        let error = out
            .iter()
            .zip(&pcm)
            .skip(128)
            .take(pcm.len() - 256)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f32>();
        assert!((error / pcm.len() as f32).sqrt() < 0.0003);
    }
    #[test]
    #[cfg(windows)]
    fn rejects_unverified_runtime_before_loading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("onnxruntime.dll");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(14_854_688)
            .unwrap();
        assert!(verified_runtime(&path).is_err());
    }
    #[test]
    #[ignore = "requires staged assets or AMP_STEMS_MODEL and ORT_DYLIB_PATH"]
    fn verified_spleeter_inference() {
        let pcm = tones(48000 * 12);
        let out = separate(&pcm, &AtomicBool::new(false)).unwrap();
        assert_eq!(pcm.len(), out.len());
        assert!(out.iter().all(|v| v.is_finite()));
        assert!(out.iter().any(|v| v.abs() > 1e-7));
        assert!(out.iter().zip(pcm).any(|(a, b)| (a - b).abs() > 0.01));
    }
}
