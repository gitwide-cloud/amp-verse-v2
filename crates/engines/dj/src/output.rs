use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub fn devices() -> Vec<String> {
    let mut names = vec!["default".to_owned(), "null".to_owned()];
    if let Ok(outputs) = cpal::default_host().output_devices() {
        names.extend(
            outputs.filter_map(|d| d.description().ok().map(|info| info.name().to_owned())),
        );
    }
    names
}

pub struct Output {
    _stream: Option<cpal::Stream>,
    worker: Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>,
    failed: Arc<AtomicBool>,
}

impl Output {
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
            || self
                .worker
                .as_ref()
                .is_some_and(|(_, handle)| handle.is_finished())
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Some((stop, worker)) = self.worker.take() {
            drop(stop);
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

pub fn open(
    id: &str,
    mut render: impl FnMut(&mut [f32]) + Send + 'static,
) -> Result<Output, String> {
    let failed = Arc::new(AtomicBool::new(false));
    if id == "null" {
        let (stop, rx) = mpsc::channel::<()>();
        let worker = thread::Builder::new()
            .name("amp-null".into())
            .spawn(move || {
                let mut deadline = Instant::now();
                loop {
                    render(&mut [0.; 960]);
                    deadline += Duration::from_millis(10);
                    if !matches!(
                        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .map_err(|_| "Cannot start the null output.")?;
        return Ok(Output {
            _stream: None,
            worker: Some((stop, worker)),
            failed,
        });
    }
    let host = cpal::default_host();
    let device = if id == "default" {
        host.default_output_device()
    } else {
        host.output_devices()
            .map_err(|_| "Cannot list audio devices.")?
            .find(|d| d.description().is_ok_and(|desc| desc.name() == id))
    }
    .ok_or("Audio output is unavailable.")?;
    let cfg = device
        .default_output_config()
        .map_err(|_| "Cannot read output configuration.")?;
    if cfg.channels() == 0 || cfg.sample_rate() == 0 {
        return Err("Invalid output configuration.".into());
    }
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => stream::<f32>,
        cpal::SampleFormat::I16 => stream::<i16>,
        cpal::SampleFormat::U16 => stream::<u16>,
        cpal::SampleFormat::I32 => stream::<i32>,
        _ => return Err("Unsupported output sample format.".into()),
    }(&device, cfg.config(), Box::new(render), failed.clone())?;
    stream.play().map_err(|_| "Cannot start audio playback.")?;
    Ok(Output {
        _stream: Some(stream),
        worker: None,
        failed,
    })
}

type Render = Box<dyn FnMut(&mut [f32]) + Send>;

fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    render: Render,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let mut next = frames(config.sample_rate, render);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                for out in data.chunks_exact_mut(channels) {
                    let [l, r] = next();
                    if channels == 1 {
                        out[0] = T::from_sample((l + r) * 0.5)
                    } else {
                        out[0] = T::from_sample(l);
                        out[1] = T::from_sample(r);
                        out[2..].fill(T::from_sample(0.));
                    }
                }
            },
            move |_| failed.store(true, Ordering::Relaxed),
            None,
        )
        .map_err(|_| "Cannot open audio output.".into())
}

// Preserve fractional phase between device callbacks without allocating in the callback.
fn frames(rate: u32, mut render: Render) -> impl FnMut() -> [f32; 2] {
    let mut block = [0.; 480];
    let mut pos = block.len();
    let mut read = move || {
        if pos == block.len() {
            block.fill(0.);
            render(&mut block);
            pos = 0;
        }
        pos += 2;
        [block[pos - 2], block[pos - 1]]
    };
    let mut pair = None;
    let mut phase = 0u64;
    move || {
        if rate == 48000 {
            return read();
        }
        let (a, b) = pair.get_or_insert_with(|| (read(), read()));
        let t = phase as f32 / rate as f32;
        let out = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
        phase += 48000;
        while phase >= rate as u64 {
            *a = *b;
            *b = read();
            phase -= rate as u64;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paced_null_stops_when_dropped() {
        let (send, recv) = mpsc::channel();
        let start = Instant::now();
        let out = open("null", move |block| send.send(block.len()).unwrap()).unwrap();
        for _ in 0..5 {
            assert_eq!(recv.recv_timeout(Duration::from_secs(2)).unwrap(), 960);
        }
        assert!(start.elapsed() >= Duration::from_millis(35));
        assert!(!out.failed());
        drop(out);
        assert!(recv.into_iter().all(|n| n == 960));
    }
    #[test]
    fn rate_conversion_preserves_stereo_and_time() {
        for rate in [44100, 48000, 96000] {
            let mut n = 0.;
            let mut next = frames(
                rate,
                Box::new(move |block| {
                    for pair in block.as_chunks_mut::<2>().0 {
                        *pair = [n, -n];
                        n += 1.;
                    }
                }),
            );
            for _ in 0..rate {
                next();
            }
            assert_eq!(next(), [48000., -48000.]);
        }
    }
}
