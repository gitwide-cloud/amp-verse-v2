use crate::{ApiError, failed, sonic::Sonic};
fn unreadable() -> ApiError {
    ApiError::new(
        amp_engine_sdk::ErrorCode::NotFound,
        "Could not read the audio file. Check the folder and try again.",
    )
}
fn undecodable() -> ApiError {
    ApiError::new(
        amp_engine_sdk::ErrorCode::Failed,
        "Cannot decode this track.",
    )
}
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ebur128::{EbuR128, Mode};
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs::File, io::ErrorKind, path::Path, thread};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::DecoderOptions,
    errors::Error,
    formats::FormatOptions,
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
};
use symphonia::default::get_probe;

fn decode(path: &Path, source: Box<dyn MediaSource>) -> Result<(Vec<f32>, usize), ApiError> {
    let stream = MediaSourceStream::new(source, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|_| failed())?
        .format;
    let track = format.default_track().ok_or_else(failed)?;
    let id = track.id;
    // MP3 without a Xing/Info header uses an estimated length, unreliable on VBR.
    // The delay field confirms this demuxer saw an encoder tag in that header.
    let expected = (track.codec_params.codec == symphonia::core::codecs::CODEC_TYPE_MP3
        && track.codec_params.delay.is_some())
    .then_some(track.codec_params.n_frames)
    .flatten();
    let mut decoder = amp_pcm::codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|_| failed())?;
    let mut mono = Vec::new();
    let mut rate = 0;
    loop {
        let packet = match format.next_packet() {
            Ok(p) if p.track_id() == id => p,
            Ok(_) => continue,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(failed()),
        };
        let decoded = decoder.decode(&packet).map_err(|_| failed())?;
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if !(1..=2).contains(&channels)
            || !(8000..=192000).contains(&spec.rate)
            || (rate != 0 && rate != spec.rate)
            || decoded.capacity() > 1_048_576
        {
            return Err(failed());
        }
        rate = spec.rate;
        let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        samples.copy_interleaved_ref(decoded);
        let n = samples.samples().len() / channels;
        // Bound mono PCM to 256 MiB even if container duration is forged.
        if mono.len() + n > 64 * 1024 * 1024 {
            return Err(failed());
        }
        mono.try_reserve(n).map_err(|_| failed())?;
        for frame in samples.samples().chunks_exact(channels) {
            let x = (frame[0] + frame[channels - 1]) * 0.5;
            if !x.is_finite() {
                return Err(failed());
            }
            mono.push(x.clamp(-1., 1.));
        }
    }
    if mono.is_empty() || expected.is_some_and(|n| n > mono.len() as u64) {
        return Err(failed());
    }
    Ok((mono, rate as usize))
}

// Vote on each bit of adjacent frame pairs, preserving temporal order.
fn simhash(words: &[u32]) -> u64 {
    let mut votes = [0_i32; 64];
    for pair in words.chunks(2) {
        let bits = (u64::from(pair[0]) << 32) | u64::from(*pair.last().unwrap());
        for (i, v) in votes.iter_mut().enumerate() {
            *v += if bits & (1 << i) != 0 { 1 } else { -1 };
        }
    }
    votes
        .iter()
        .enumerate()
        .fold(0, |hash, (i, v)| hash | (u64::from(*v > 0) << i))
}

fn fingerprint(samples: &[f32], rate: usize) -> Result<(String, u64), ApiError> {
    let config = Configuration::preset_test2();
    let mut fp = Fingerprinter::new(&config);
    // The preset resamples mono PCM to 11,025 Hz internally.
    fp.start(rate as u32, 1).map_err(|_| failed())?;
    for block in samples[..samples.len().min(rate * 120)].chunks(16384) {
        let pcm: Vec<_> = block.iter().map(|x| (x * 32768.) as i16).collect();
        fp.consume(&pcm);
    }
    fp.finish();
    if fp.fingerprint().is_empty() {
        return Ok((String::new(), 0));
    }
    Ok((
        URL_SAFE_NO_PAD.encode(FingerprintCompressor::from(&config).compress(fp.fingerprint())),
        simhash(fp.fingerprint()),
    ))
}

fn loudness(samples: &[f32], rate: usize) -> Result<(f64, f64), ApiError> {
    let mut meter =
        EbuR128::new(1, rate as u32, Mode::I | Mode::TRUE_PEAK).map_err(|_| failed())?;
    meter.add_frames_f32(samples).map_err(|_| failed())?;
    let lufs = meter.loudness_global().map_err(|_| failed())?.max(-120.);
    let peak = meter.true_peak(0).map_err(|_| failed())?.max(1e-6);
    Ok((lufs, 20. * peak.log10()))
}

pub fn scan_file(path: &Path, prior: Option<f64>) -> Result<Value, ApiError> {
    use std::io::{BufReader, Cursor, Read};
    // Read typical songs once so hashing and decoding use identical bytes on network drives.
    let mut file = File::open(path).map_err(|_| unreadable())?;
    let meta = file.metadata().map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err(failed());
    }
    let ((samples, rate), content_hash) = if meta.len() <= 64 * 1024 * 1024 {
        let mut bytes = vec![0; meta.len() as usize];
        file.read_exact(&mut bytes).map_err(|_| unreadable())?;
        let hash = format!("{:x}", Sha256::digest(&bytes));
        (
            decode(path, Box::new(Cursor::new(bytes))).map_err(|_| undecodable())?,
            hash,
        )
    } else {
        let mut digest = Sha256::new();
        let mut reader = BufReader::with_capacity(1024 * 1024, &mut file);
        std::io::copy(&mut reader, &mut digest).map_err(|_| unreadable())?;
        std::io::Seek::rewind(&mut file).map_err(|_| unreadable())?;
        (
            decode(path, Box::new(file)).map_err(|_| undecodable())?,
            format!("{:x}", digest.finalize()),
        )
    };
    let after = path.metadata().map_err(|_| unreadable())?;
    if meta.len() != after.len() || meta.modified().ok() != after.modified().ok() {
        return Err(ApiError::new(
            amp_engine_sdk::ErrorCode::Failed,
            "The file changed during analysis. Try again.",
        ));
    }
    thread::scope(|s| {
        let meter = s.spawn(|| loudness(&samples, rate));
        let fp = s.spawn(|| fingerprint(&samples, rate));
        let leading = samples.iter().take_while(|x| x.abs() < 0.001).count();
        let trailing = samples.iter().rev().take_while(|x| x.abs() < 0.001).count();
        let active = samples
            .get(leading..samples.len() - trailing)
            .unwrap_or(&samples);
        let n = active.len().min(60 * rate);
        let start = (active.len() - n) / 2;
        let middle = &active[start..start + n];
        let mut sonic = Sonic::default();
        let (bpm, bpm_confidence) = tempo(middle, rate, prior, &mut sonic);
        let (key, key_confidence) = tonality(middle, rate, &mut sonic)?;
        let duration = samples.len() as f64 / rate as f64;
        let silence_in = leading as f64 / rate as f64;
        let silence_out = trailing as f64 / rate as f64;
        let (lufs, true_peak) = meter.join().map_err(|_| failed())??;
        let (fingerprint, audio_hash) = fp.join().ok().and_then(Result::ok).unwrap_or_default();
        let energy = (1. + (lufs + 36.) * 0.25 + (bpm - 70.).max(0.) / 55.).clamp(1., 10.);
        let mut out = json!({ "duration":duration,"bpm":(bpm>0.).then_some(bpm),"key":(!key.is_empty()).then_some(key),"bpm_confidence":bpm_confidence,
                "key_confidence":key_confidence,"confidence":(bpm_confidence+key_confidence)/2.,
                "lufs":lufs,"true_peak":true_peak,"energy":energy,"silence_in":silence_in,"silence_out":silence_out,
                "sonic":sonic.finish(),"fingerprint":fingerprint,"content_hash":content_hash });
        if !fingerprint.is_empty() {
            out["audio_id"] = json!({"fp":fingerprint,"duration_ms":(duration*1000.).round() as u64,"algo":2, "leading_ms":(silence_in*1000.).round() as u64});
            out["audio_hash"] = json!(audio_hash);
        }
        Ok(out)
    })
}
// Positive RMS changes, smoothed across one frame to tolerate quantization jitter.
fn tempo(x: &[f32], rate: usize, prior: Option<f64>, sonic: &mut Sonic) -> (f64, f64) {
    let hop = rate / 200;
    let hz = rate as f64 / hop as f64;
    let mut prev = 0.;
    let mut env: Vec<_> = x
        .chunks_exact(hop)
        .map(|block| {
            let rms = (block.iter().map(|v| v * v).sum::<f32>() / hop as f32).sqrt() as f64;
            sonic.level(rms);
            let rise = (rms - prev).max(0.);
            prev = rms;
            rise
        })
        .collect();
    for j in (2..env.len()).rev() {
        env[j] += 0.5 * (env[j - 1] + env[j - 2]);
    }
    let total = env.iter().map(|a| a * a).sum::<f64>();
    if total < 1e-9 || env.len() < 400 {
        return (0., 0.);
    }
    let corr = |lag: usize| env.iter().zip(&env[lag..]).map(|(a, b)| a * b).sum::<f64>() / total;
    let mut best = 0.;
    let mut bpm = 0.;
    let mut confidence = 0.;
    for lag in (hz * 60. / 180.).floor() as usize..=(hz * 60. / 70.).ceil() as usize {
        let center = corr(lag);
        let score = center + 0.35 * corr(2 * lag);
        let candidate = hz * 60. / lag as f64;
        let bias = prior.map_or(1., |p| 1. + 0.16 * (-((p - candidate) / 9.).powi(2)).exp());
        // When octaves tie, prefer the first periodic peak unless the learned prior disagrees.
        let rank = score * bias * if candidate < 90. { 0.95 } else { 1. };
        if rank > best {
            let (left, right) = (corr(lag - 1), corr(lag + 1));
            let offset = 0.5 * (right - left) / (2. * center - left - right).max(1e-9);
            best = rank;
            bpm = (hz * 60. / (lag as f64 + offset.clamp(-0.5, 0.5))).clamp(70., 180.);
            confidence = center.clamp(0., 1.);
        }
    }
    sonic.rhythm(&env, hz, confidence);
    (bpm, confidence)
}

// Krumhansl-Kessler and Temperley profiles in pitch-class order.
const PROFILES: [[f64; 12]; 4] = [
    [
        6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
    ],
    [
        6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
    ],
    [5., 2., 3.5, 2., 4.5, 4., 2., 4.5, 2., 3.5, 1.5, 4.],
    [5., 2., 3.5, 4.5, 2., 4., 2., 4.5, 3.5, 2., 1.5, 4.],
];
const CAMELOT: [[&str; 12]; 2] = [
    [
        "8B", "3B", "10B", "5B", "12B", "7B", "2B", "9B", "4B", "11B", "6B", "1B",
    ],
    [
        "5A", "12A", "7A", "2A", "9A", "4A", "11A", "6A", "1A", "8A", "3A", "10A",
    ],
];
fn tonality(
    samples: &[f32],
    rate: usize,
    sonic: &mut Sonic,
) -> Result<(&'static str, f64), ApiError> {
    let size = (rate / 4).next_power_of_two();
    let fft = realfft::RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let mut scratch = fft.make_scratch_vec();
    let window: Vec<_> = (0..size)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos())
        .collect();
    let mut chroma = [0.; 12];
    for block in samples.windows(size).step_by(size / 2) {
        for ((x, y), w) in input.iter_mut().zip(block).zip(&window) {
            *x = y * w;
        }
        fft.process_with_scratch(&mut input, &mut spectrum, &mut scratch)
            .map_err(|_| failed())?;
        sonic.frame(
            rate as f64 / size as f64,
            spectrum.iter().map(|c| c.norm_sqr()),
        );
        for i in 2..(2000 * size / rate) {
            let power = spectrum[i].norm_sqr();
            if power <= spectrum[i - 1].norm_sqr() || power < spectrum[i + 1].norm_sqr() {
                continue;
            }
            let freq = i as f64 * rate as f64 / size as f64;
            if freq >= 55. {
                let midi = (69. + 12. * (freq / 440.).log2()).round() as usize;
                chroma[midi % 12] += power.sqrt() as f64;
            }
        }
    }
    let mean = chroma.iter().sum::<f64>() / 12.;
    chroma.iter_mut().for_each(|x| *x -= mean);
    let norm = chroma.iter().map(|x| x * x).sum::<f64>().sqrt();
    if norm < 1e-8 {
        return Ok(("", 0.));
    }
    let mut best = ("", 0.);
    for (mode, names) in CAMELOT.iter().enumerate() {
        for (root, name) in names.iter().enumerate() {
            let mut score = 0.;
            for profile in [PROFILES[mode], PROFILES[mode + 2]] {
                let avg = profile.iter().sum::<f64>() / 12.;
                let scale = profile
                    .iter()
                    .map(|v| (v - avg).powi(2))
                    .sum::<f64>()
                    .sqrt();
                score += profile
                    .iter()
                    .enumerate()
                    .map(|(i, v)| chroma[(root + i) % 12] * (v - avg))
                    .sum::<f64>()
                    / (2. * norm * scale);
            }
            if score > best.1 {
                best = (*name, score.min(1.));
            }
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accented_clicks_keep_octave() {
        let rate = 16_000;
        for expected in [90., 128., 174.] {
            let mut samples = vec![0.; rate * 60];
            for beat in 0..expected as usize {
                let i = (beat as f64 * rate as f64 * 60. / expected).round() as usize;
                samples[i..i + 32].fill(if beat % 4 == 0 { 1. } else { 0.6 });
            }
            let (bpm, confidence) = tempo(&samples, rate, None, &mut Sonic::default());
            assert!((bpm - expected).abs() <= 0.5, "{expected} measured {bpm}");
            assert!(confidence > 0.5);
        }
    }

    #[test]
    fn ten_major_and_minor_chord_loops() {
        let rate = 16_384;
        let mut correct = 0;
        for (root, minor, expected) in [
            (0, false, "8B"),
            (2, false, "10B"),
            (4, false, "12B"),
            (5, false, "7B"),
            (7, false, "9B"),
            (9, true, "8A"),
            (0, true, "5A"),
            (2, true, "7A"),
            (4, true, "9A"),
            (6, true, "11A"),
        ] {
            let mut samples = vec![];
            for degree in [0, 5, 7, 0, 0, 5, 7, 0] {
                let third = if minor { 3 } else { 4 };
                let freq = [0, third, 7]
                    .map(|offset| 440. * 2f64.powf(f64::from(root + degree + offset - 21) / 12.));
                for i in 0..rate / 2 {
                    samples.push(
                        freq.iter()
                            .map(|f| {
                                (f * std::f64::consts::TAU * i as f64 / rate as f64).sin() as f32
                                    * 0.25
                            })
                            .sum::<f32>(),
                    );
                }
            }
            let (key, _) = tonality(&samples, rate, &mut Sonic::default()).unwrap();
            if key == expected {
                correct += 1;
            }
        }
        assert!(correct >= 9, "{correct}/10 keys");
    }

    #[test]
    fn sonic_separates_frequency_and_pulses_without_tracking_gain() {
        let descriptor = |hz: f32, gain: f32, pulsed: bool| {
            let rate = 16_000;
            let samples: Vec<_> = (0..rate * 5)
                .map(|i| {
                    if pulsed && i % (rate / 2) > rate / 8 {
                        0.
                    } else {
                        gain * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin()
                    }
                })
                .collect();
            let mut sonic = Sonic::default();
            tempo(&samples, rate, None, &mut sonic);
            tonality(&samples, rate, &mut sonic).unwrap();
            let out = sonic.finish();
            assert!(out.iter().all(|v| (0.0..=1.0).contains(v)));
            out
        };
        let bass = descriptor(100., 0.5, false);
        let treble = descriptor(5200., 0.5, false);
        let drums = descriptor(100., 0.5, true);
        assert_eq!(descriptor(100., 0., false), [0.; 12]);
        assert_eq!(bass, descriptor(100., 0.25, false));
        assert!(bass[0] > 0.8 && treble[5] > 0.8 && treble[6] > bass[6]);
        assert!(drums[9] > bass[9] && drums[10] > bass[10] && drums[11] > 0.5);
    }

    #[test]
    fn truncated_and_missing_audio_have_different_reasons() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Broken – (1).mp3");
        let missing = scan_file(&path, None).unwrap_err();
        assert_eq!(missing.code, amp_engine_sdk::ErrorCode::NotFound);
        std::fs::write(&path, [0xff, 0xfb, 0x90, 0x64, 0, 0, 0]).unwrap();
        assert_eq!(
            scan_file(&path, None).unwrap_err().message,
            "Cannot decode this track."
        );
    }
    #[test]
    fn wav_scan_measures_silence_level_and_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        let mut wav = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 11025,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for n in 0..11025 * 8 {
            let tone = (std::f64::consts::TAU * 1000. * n as f64 / 11025.).sin();
            wav.write_sample(if (11025..11025 * 7).contains(&n) {
                (tone * 16384.) as i16
            } else {
                0
            })
            .unwrap();
        }
        wav.finalize().unwrap();
        let out = scan_file(&path, None).unwrap();
        assert!((out["lufs"].as_f64().unwrap() + 9.).abs() < 1.);
        assert!((out["true_peak"].as_f64().unwrap() + 6.).abs() < 1.);
        assert!((out["silence_in"].as_f64().unwrap() - 1.).abs() < 0.001);
        assert!((out["silence_out"].as_f64().unwrap() - 1.).abs() < 0.001);
        assert_eq!(out["content_hash"].as_str().unwrap().len(), 64);
        let compressed = URL_SAFE_NO_PAD
            .decode(out["fingerprint"].as_str().unwrap())
            .unwrap();
        assert_eq!(out["audio_id"]["fp"], out["fingerprint"]);
        assert_eq!(out["audio_id"]["leading_ms"], 1000);
        assert!(out["audio_hash"].is_u64());
        assert_eq!(out["sonic"].as_array().unwrap().len(), 12);
        assert!(out["sonic"][3].as_f64().unwrap() > 0.9);
        assert!(compressed.len() > 4);
        assert_eq!(compressed[0], Configuration::preset_test2().id());
    }
}
