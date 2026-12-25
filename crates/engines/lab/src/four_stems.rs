//! The local SCNet process consumes 11 seconds of stereo f32 and emits four
//! interleaved stereo PCM16 pairs per frame. Retain one second for crossfading.
use super::*;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
const BLOCK: usize = 528000;
const LAP: usize = 48000;
const STEP: usize = BLOCK - LAP;
fn worker(folder: &Path) -> PathBuf {
    folder.join(format!("amp-separate{}", std::env::consts::EXE_SUFFIX))
}
#[cfg(not(test))]
fn folder() -> Result<PathBuf, ApiError> {
    Ok(std::env::current_exe()
        .map_err(|_| failed())?
        .parent()
        .ok_or_else(failed)?
        .to_owned())
}
#[cfg(not(test))]
pub fn available() -> bool {
    folder().is_ok_and(|dir| {
        worker(&dir).is_file()
            && dir.join("scnet.int8.onnx").is_file()
            && dir
                .join(if cfg!(windows) {
                    "onnxruntime.dll"
                } else {
                    "libonnxruntime.so"
                })
                .is_file()
    })
}
#[cfg(not(test))]
pub async fn separate(
    source: &Path,
    output: &Path,
    ms: u64,
    progress: impl FnMut(u8) + Send,
) -> Result<(), ApiError> {
    run(&folder()?, source, output, ms, progress).await
}
async fn run(
    dir: &Path,
    source: &Path,
    output: &Path,
    ms: u64,
    mut progress: impl FnMut(u8) + Send,
) -> Result<(), ApiError> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut files = Vec::new();
    for name in ["vocals", "drums", "bass", "melody"] {
        files.push(
            hound::WavWriter::create(output.join(format!("{name}.wav")), spec)
                .map_err(|_| failed())?,
        );
    }
    let mut cmd = tokio::process::Command::from(amp_process::command(&worker(dir)));
    let mut child = cmd
        .current_dir(dir)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| failed())?;
    let mut input = child.stdin.take().ok_or_else(failed)?;
    let mut result = child.stdout.take().ok_or_else(failed)?;
    let path = source.to_owned();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let decode = tokio::task::spawn_blocking(move || {
        amp_pcm::blocks(&path, 0., |samples, _| {
            tx.blocking_send(samples)
                .map_err(|_| "Cancelled".to_owned())
        })
    });
    let mut mix = Vec::with_capacity(BLOCK * 2);
    let mut data = vec![0; BLOCK * 16];
    let mut tail = Vec::<i16>::new();
    let mut written = 0u64;
    loop {
        // Read ahead so an exactly full last block never generates an extra pass.
        while mix.len() <= BLOCK * 2 {
            let Some(samples) = rx.recv().await else {
                break;
            };
            if !samples.iter().all(|s| s.is_finite()) {
                return Err(failed());
            }
            mix.extend(samples);
        }
        let count = mix.len() / 2;
        if count == 0 || !mix.len().is_multiple_of(2) {
            return Err(failed());
        }
        let mut pcm = Vec::with_capacity(BLOCK * 8);
        for frame in 0..BLOCK {
            let j = frame % (count * 2);
            let i = if j < count { j } else { 2 * count - 1 - j };
            pcm.extend_from_slice(&mix[2 * i].to_le_bytes());
            pcm.extend_from_slice(&mix[2 * i + 1].to_le_bytes());
        }
        tokio::time::timeout(Duration::from_secs(180), async {
            input.write_all(&pcm).await?;
            result.read_exact(&mut data).await
        })
        .await
        .map_err(|_| ApiError::new(ErrorCode::Timeout, "Stem separation timed out."))?
        .map_err(|_| failed())?;
        let sample = |i: usize| i16::from_le_bytes([data[2 * i], data[2 * i + 1]]);
        let take = if count > BLOCK { STEP } else { count };
        for n in 0..take {
            for (part, file) in files.iter_mut().enumerate() {
                for ch in 0..2 {
                    let i = n * 8 + part * 2 + ch;
                    let new = sample(i);
                    let value = if let Some(&old) = tail.get(i) {
                        let ratio = n as f32 / LAP as f32;
                        (f32::from(old) * (1. - ratio) + f32::from(new) * ratio).round() as i16
                    } else {
                        new
                    };
                    file.write_sample(value).map_err(|_| {
                        ApiError::new(
                            ErrorCode::Failed,
                            "Could not save stems. Check local free space.",
                        )
                    })?;
                }
            }
            if n % 4096 == 0 {
                tokio::task::yield_now().await;
            }
        }
        written += take as u64;
        if ms > 0 {
            progress(((100 * written) / (ms.saturating_mul(48))).min(99) as u8)
        }
        if count <= BLOCK {
            break;
        }
        mix.drain(..STEP * 2);
        tail.clear();
        tail.extend((STEP * 8..BLOCK * 8).map(sample));
    }
    drop(input);
    decode.await.map_err(|_| failed())?.map_err(|_| failed())?;
    if !tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .map_err(|_| failed())?
        .map_err(|_| failed())?
        .success()
    {
        return Err(failed());
    }
    for file in files {
        file.finalize().map_err(|_| failed())?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "needs the packaged SCNet worker beside its model and runtime"]
    async fn real_worker_crossfades_without_changing_duration() {
        let dir = PathBuf::from(std::env::var_os("AMP_TEST_SCNET").unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let song = tmp.path().join("tone.wav");
        let mut w = hound::WavWriter::create(
            &song,
            hound::WavSpec {
                channels: 2,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        let tone = |n: usize| ((n as f32 * 0.04).sin() * 6000.) as i16;
        for n in 0..BLOCK + 3179 {
            for _ in 0..2 {
                w.write_sample(tone(n)).unwrap();
            }
        }
        w.finalize().unwrap();
        run(&dir, &song, tmp.path(), 11065, |_| {}).await.unwrap();
        let mut sum = vec![0i32; 2 * (BLOCK + 3179)];
        for part in ["vocals", "drums", "bass", "melody"] {
            let mut r = hound::WavReader::open(tmp.path().join(format!("{part}.wav"))).unwrap();
            assert_eq!(r.len() as usize, sum.len());
            for (v, s) in sum.iter_mut().zip(r.samples::<i16>()) {
                *v += i32::from(s.unwrap());
            }
        }
        assert!(
            sum.iter()
                .enumerate()
                .all(|(i, &v)| (v - i32::from(tone(i / 2))).abs() <= 5)
        );
    }
}
