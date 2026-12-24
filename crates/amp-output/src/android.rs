//! Use CPAL's AudioManager enumeration, then open the same AAudio backend directly.
//! CPAL does not expose the actual device Android chose for a running stream.
use super::*;
use ndk::audio::{AudioCallbackResult, AudioFormat, AudioStreamBuilder};

pub(super) fn start(
    selection: Selection,
    mut render: Render,
    failed: Arc<AtomicBool>,
) -> Result<Output, String> {
    let Selection {
        device,
        channels,
        first,
        ..
    } = selection;
    let id = device
        .id()
        .ok()
        .and_then(|id| id.id().parse::<i32>().ok())
        .ok_or("Cannot identify output.")?;
    // An Android default can point at the call earpiece after a voice session.
    // Refuse that route before starting any audio callback.
    let earpieces: Vec<i32> = cpal::default_host()
        .output_devices()
        .into_iter()
        .flatten()
        .filter(|device| {
            device
                .description()
                .is_ok_and(|d| d.device_type() == cpal::DeviceType::Earpiece)
        })
        .filter_map(|device| device.id().ok()?.id().parse().ok())
        .collect();
    let (stop, shutdown) = mpsc::channel();
    let (ready, started) = mpsc::sync_channel(1);
    let error = failed.clone();
    // Keep the !Send native stream on its opening thread until shutdown.
    let worker = thread::Builder::new()
        .name("amp-aaudio".into())
        .spawn(move || {
            let Ok(builder) = AudioStreamBuilder::new() else {
                return;
            };
            let builder = if id > 0 {
                builder.device_id(id)
            } else {
                builder
            };
            let mut stereo = [0f32; 480];
            let n = usize::from(channels);
            let Ok(stream) = builder
                .channel_count(i32::from(channels))
                .sample_rate(48000)
                .format(AudioFormat::PCM_Float)
                .error_callback(Box::new(move |_, _| {
                    error.store(true, Ordering::Relaxed);
                    invalidate()
                }))
                .data_callback(Box::new(move |_, ptr, count| {
                    // SAFETY: AAudio gives exclusive access to count interleaved float frames
                    // for this callback. Format and channel count are checked before start.
                    let out = unsafe {
                        std::slice::from_raw_parts_mut(ptr.cast::<f32>(), count as usize * n)
                    };
                    if n == 2 {
                        render(out)
                    } else {
                        for chunk in out.chunks_mut(n * 240) {
                            let buf = &mut stereo[..chunk.len() / n * 2];
                            render(buf);
                            chunk.fill(0.);
                            for (frame, pair) in
                                chunk.chunks_exact_mut(n).zip(buf.as_chunks::<2>().0)
                            {
                                frame[first..first + 2].copy_from_slice(pair);
                            }
                        }
                    }
                    AudioCallbackResult::Continue
                }))
                .open_stream()
            else {
                return;
            };
            if stream.channel_count() != i32::from(channels)
                || stream.sample_rate() != 48000
                || stream.format() != AudioFormat::PCM_Float
                || earpieces.contains(&stream.device_id())
                || stream.request_start().is_err()
            {
                return;
            }
            let actual = stream.device_id();
            if ready.send(actual).is_ok() {
                let _ = shutdown.recv();
            }
        })
        .map_err(|_| "Cannot start audio output.")?;
    let actual = started
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "Cannot open audio output.")?;
    if id > 0 && actual != id {
        return Err("Android did not select that output.".into());
    }
    Ok(Output {
        route: Some(Route {
            device: actual.to_string(),
            first,
        }),
        _stream: None,
        worker: Some((stop, worker)),
        failed,
    })
}
