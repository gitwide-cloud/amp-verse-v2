#[cfg(not(target_os = "android"))]
use cpal::traits::StreamTrait;
use cpal::traits::{DeviceTrait, HostTrait};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq)]
struct Route {
    device: String,
    first: usize,
}

impl Route {
    fn conflicts(&self, other: &Self) -> bool {
        self.device == other.device && self.first == other.first
    }
}

struct Selection {
    phones: bool,
    id: String,
    label: String,
    device: cpal::Device,
    channels: u16,
    first: usize,
}

fn labels(name: &str, channels: u16) -> Vec<(String, usize)> {
    if channels < 4 {
        return vec![(name.into(), 0)];
    }
    (0..usize::from(channels) - 1)
        .step_by(2)
        .map(|i| (format!("{name} {}–{}", i + 1, i + 2), i))
        .collect()
}

fn selections() -> Vec<Selection> {
    let mut result = vec![];
    let Ok(devices) = cpal::default_host().output_devices() else {
        return result;
    };
    for device in devices {
        let Ok(desc) = device.description() else {
            continue;
        };
        let Ok(id) = device.id() else { continue };
        if desc.device_type() == cpal::DeviceType::Earpiece
            || id.id() == "null"
            || (cfg!(target_os = "android") && id.id() == "-1")
        {
            continue;
        }
        let phones = matches!(
            desc.device_type(),
            cpal::DeviceType::Headphones | cpal::DeviceType::Headset
        ) || desc.interface_type() == cpal::InterfaceType::Bluetooth;
        #[cfg(not(target_os = "android"))]
        let name = desc.name().to_owned();
        #[cfg(target_os = "android")]
        let name = {
            use cpal::{DeviceType, InterfaceType};
            let product = desc.name().split(" (").next().unwrap_or(desc.name());
            match (desc.interface_type(), desc.device_type()) {
                (InterfaceType::Bluetooth, _) => format!("{product} (Bluetooth)"),
                (InterfaceType::Usb, _) => format!("USB audio: {product}"),
                (InterfaceType::BuiltIn, DeviceType::Speaker) => "Phone speaker".into(),
                (_, DeviceType::Headphones | DeviceType::Headset) => "Wired headphones".into(),
                _ => desc.name().to_owned(),
            }
        };
        #[cfg(target_os = "android")]
        let channels = if desc.interface_type() == cpal::InterfaceType::Usb {
            device
                .supported_output_configs()
                .ok()
                .and_then(|mut ranges| {
                    ranges.find(|r| {
                        r.channels() == 4
                            && r.min_sample_rate() <= 48000
                            && r.max_sample_rate() >= 48000
                    })
                })
                .map_or(2, |_| 4)
        } else {
            2
        };
        #[cfg(not(target_os = "android"))]
        let channels = device.default_output_config().map_or(2, |c| c.channels());
        for (mut label, first) in labels(&name, channels) {
            if label == "default"
                || label == "null"
                || result.iter().any(|s: &Selection| s.label == label)
            {
                let Ok(id) = device.id() else { continue };
                label = format!("{label} [{}]", id.id());
            }
            result.push(Selection {
                id: routes::device_key(id.id(), first, channels),
                phones: phones && first == 0,
                label,
                device: device.clone(),
                channels,
                first,
            });
        }
    }
    result
}

mod routes;
pub use routes::Devices;
pub fn scan() -> Devices {
    let mut devices = Devices {
        named: vec![
            (
                "default".into(),
                "Automatic (follows what's connected)".into(),
            ),
            ("null".into(), "No sound".into()),
        ],
        system: cpal::default_host()
            .default_output_device()
            .and_then(|d| d.id().ok())
            .map(|id| id.id().to_owned()),
        generation: GENERATION.load(Ordering::Acquire),
        ..Default::default()
    };
    for s in selections() {
        if s.phones {
            devices.headphones.push(s.id.clone());
        }
        devices.named.push((s.id, s.label));
    }
    devices
}

pub fn devices() -> Vec<String> {
    scan().ids()
}

pub fn invalidate() {
    GENERATION.fetch_add(1, Ordering::Release);
}

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// Keep slow endpoint queries off the async engine threads and the audio callback.
// The CPAL error callback handles DeviceChanged and DeviceNotAvailable. Inventory
// comparison also detects a previously pinned output returning while on fallback.
pub struct Monitor(mpsc::Receiver<Devices>, mpsc::Sender<()>);
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.1.send(());
    }
}
impl Monitor {
    pub fn start() -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let (stop, shutdown) = mpsc::channel();
        thread::Builder::new()
            .name("amp-routes".into())
            .spawn(move || {
                let mut last = None;
                loop {
                    if cfg!(target_os = "android")
                        && last.as_ref().is_some_and(|d: &Devices| {
                            d.generation == GENERATION.load(Ordering::Acquire)
                        })
                    {
                        if !matches!(
                            shutdown.recv_timeout(Duration::from_millis(150)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        ) {
                            return;
                        }
                        continue;
                    }
                    let current = scan();
                    let changed = last.as_ref() != Some(&current);
                    if changed {
                        if tx.send(current.clone()).is_err() {
                            return;
                        }
                        last = Some(current);
                    }
                    if !matches!(
                        shutdown.recv_timeout(Duration::from_millis(350)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self(rx, stop))
    }
    pub fn changed(&self) -> Option<Devices> {
        self.0.try_recv().ok()
    }
}
pub fn conflicts(a: &Output, b: &Output) -> bool {
    a.route
        .as_ref()
        .zip(b.route.as_ref())
        .is_some_and(|(a, b)| a.conflicts(b))
}

#[cfg(target_os = "android")]
mod android;
pub struct Output {
    route: Option<Route>,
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
            route: None,
            _stream: None,
            worker: Some((stop, worker)),
            failed,
        });
    }
    let selection = if id == "default" {
        Selection {
            id: id.into(),
            phones: false,
            label: id.into(),
            device: cpal::default_host()
                .default_output_device()
                .ok_or("Audio output is unavailable.")?,
            first: 0,
            channels: 2,
        }
    } else {
        selections()
            .into_iter()
            .find(|s| s.id == id || s.label == id)
            .ok_or("Audio output is unavailable.")?
    };
    #[cfg(target_os = "android")]
    return android::start(selection, Box::new(render), failed);
    #[cfg(not(target_os = "android"))]
    desktop(selection, Box::new(render), failed)
}

#[cfg(not(target_os = "android"))]
fn desktop(
    selection: Selection,
    render: Render,
    failed: Arc<AtomicBool>,
) -> Result<Output, String> {
    let Selection {
        device,
        first,
        channels,
        ..
    } = selection;
    let route = Route {
        device: device
            .id()
            .map_err(|_| "Cannot identify output.")?
            .id()
            .to_owned(),
        first,
    };
    let cfg = device
        .default_output_config()
        .map_err(|_| "Cannot read output configuration.")?;
    if first >= cfg.channels() as usize
        || (first > 0 && channels != cfg.channels())
        || cfg.sample_rate() == 0
    {
        return Err("Invalid output configuration.".into());
    }
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => stream::<f32>,
        cpal::SampleFormat::I16 => stream::<i16>,
        cpal::SampleFormat::U16 => stream::<u16>,
        cpal::SampleFormat::I32 => stream::<i32>,
        _ => return Err("Unsupported output sample format.".into()),
    }(&device, cfg.config(), first, render, failed.clone())?;
    stream.play().map_err(|_| "Cannot start audio playback.")?;
    Ok(Output {
        route: Some(route),
        _stream: Some(stream),
        worker: None,
        failed,
    })
}

type Render = Box<dyn FnMut(&mut [f32]) + Send>;

#[cfg(not(target_os = "android"))]
fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    first: usize,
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
                        out.fill(T::from_sample(0.));
                        out[first] = T::from_sample(l);
                        out[first + 1] = T::from_sample(r);
                    }
                }
            },
            move |_| {
                failed.store(true, Ordering::Relaxed);
                invalidate();
            },
            None,
        )
        .map_err(|_| "Cannot open audio output.".into())
}

// Preserve fractional phase between device callbacks without allocating in the callback.
#[cfg(any(test, not(target_os = "android")))]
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
    fn channel_pairs_are_distinct_routes() {
        assert_eq!(
            labels("USB", 4),
            vec![("USB 1–2".into(), 0), ("USB 3–4".into(), 2)]
        );
        let main = Route {
            device: "11".into(),
            first: 0,
        };
        assert!(main.conflicts(&main));
        assert!(!main.conflicts(&Route {
            device: "11".into(),
            first: 2
        }));
        assert!(!main.conflicts(&Route {
            device: "12".into(),
            first: 0
        }));
    }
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
