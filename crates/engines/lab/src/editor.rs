use super::*;
use std::io::BufReader;
type Reader = hound::WavReader<BufReader<fs::File>>;

#[derive(Deserialize, Serialize, TS)]
pub struct Clip {
    pub recording: String,
    pub track: u16,
    pub start: u32,
    pub offset: u32,
    pub frames: u32,
    pub gain: f32,
    pub fade_in: u32,
    pub fade_out: u32,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Project {
    pub project: String,
    pub clips: Vec<Clip>,
}
#[derive(Deserialize, TS)]
pub struct ProjectId {
    pub project: String,
}
#[derive(Deserialize, TS)]
pub struct Split {
    pub project: String,
    pub index: u32,
    pub frame: u32,
}
#[derive(Deserialize, TS)]
pub struct Audition {
    pub test: String,
    pub choice: String,
    #[serde(default)]
    pub offset: u32,
}
#[derive(Deserialize, TS)]
pub struct ExportWav {
    pub recording: String,
    #[ts(optional)]
    pub byte_offset: Option<u32>,
}
#[derive(Serialize, TS)]
pub struct WavChunk {
    pub byte_offset: u32,
    pub total_bytes: u32,
    pub bytes: Vec<u8>,
}
#[derive(Deserialize, TS)]
pub struct ReadAudio {
    pub recording: String,
    #[serde(default)]
    pub offset: u32,
}
#[derive(Serialize, TS)]
pub struct Pcm {
    pub samples: Vec<i16>,
    pub offset: u32,
    pub total: u32,
}
pub(super) fn reader(dir: &Path, recording: &str) -> Result<Reader, ApiError> {
    check(recording)?;
    let path = dir.join(format!("{recording}.wav"));
    if !fs::symlink_metadata(&path).is_ok_and(|f| f.is_file()) {
        return Err(bad());
    }
    let r = hound::WavReader::open(path).map_err(|_| bad())?;
    if r.spec() != spec() || r.duration() == 0 {
        return Err(bad());
    }
    Ok(r)
}
pub(super) fn spec() -> hound::WavSpec {
    hound::WavSpec {
        channels: 2,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    }
}
fn open(dir: &Path, project: String) -> Result<Project, ApiError> {
    check(&project)?;
    let path = dir.join(format!("{project}.project"));
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1_048_576) {
        return Err(bad());
    }
    let edit: Project = serde_json::from_reader(fs::File::open(path).map_err(|_| failed())?)
        .map_err(|_| failed())?;
    if edit.project != project {
        return Err(bad());
    }
    Ok(edit)
}
fn validate(dir: &Path, clips: &[Clip]) -> Result<u32, ApiError> {
    if clips.len() > 256 {
        return Err(bad());
    }
    let mut end = 0;
    for c in clips {
        let to = c.start.checked_add(c.frames).ok_or_else(bad)?;
        if c.frames == 0
            || c.track >= 32
            || to > 48000 * 3600
            || !(0.0..=4.).contains(&c.gain)
            || c.fade_in > c.frames
            || c.fade_out > c.frames
            || c.offset.checked_add(c.frames).ok_or_else(bad)?
                > reader(dir, &c.recording)?.duration()
        {
            return Err(bad());
        }
        end = end.max(to);
    }
    Ok(end)
}
fn store(dir: &Path, p: Project) -> Result<Value, ApiError> {
    validate(dir, &p.clips)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
    serde_json::to_writer(&mut tmp, &p).map_err(|_| failed())?;
    tmp.as_file().sync_all().map_err(|_| failed())?;
    tmp.persist(dir.join(format!("{}.project", p.project)))
        .map_err(|_| failed())?;
    Ok(json!(p))
}
fn fade(x: u32, n: u32) -> f32 {
    if x >= n {
        1.
    } else {
        x as f32 / n.saturating_sub(1).max(1) as f32
    }
}
#[derive(Deserialize, TS)]
pub struct Echo {
    pub delay_ms: u32,
    pub decay: f32,
    pub repeats: u8,
}
#[derive(Deserialize, TS)]
pub struct LoFi {
    pub bits: u8,
    pub hold_frames: u32,
}
#[derive(Deserialize, TS)]
pub struct Robot {
    pub hz: u32,
    pub mix: f32,
}
#[derive(Deserialize, TS)]
pub struct Reverb {
    pub decay_ms: u32,
    pub mix: f32,
}

struct Room {
    lines: [Vec<f32>; 4],
    feedback: [f32; 4],
    mix: f32,
}
impl Room {
    fn new(r: Reverb) -> Self {
        // Unequal delay lengths at 48 kHz. Each line loses 60 dB over decay_ms.
        let lengths = [1187, 1429, 1699, 1999];
        Self {
            lines: lengths.map(|n| vec![0.; n]),
            feedback: lengths.map(|n| 0.001_f32.powf(n as f32 / (48. * r.decay_ms as f32))),
            mix: r.mix,
        }
    }
    fn apply(&mut self, frame: usize, [left, right]: [f32; 2]) -> [f32; 2] {
        let delayed = self.lines.each_ref().map(|line| line[frame % line.len()]);
        // A Householder reflection spreads energy without amplifying feedback.
        let half_sum = delayed.iter().sum::<f32>() * 0.5;
        let input = [left, right, left, -right];
        for (i, line) in self.lines.iter_mut().enumerate() {
            let slot = frame % line.len();
            line[slot] = input[i] + self.feedback[i] * (delayed[i] - half_sum);
        }
        let [a, b, c, d] = delayed;
        [
            left * (1. - self.mix) + (a + c) * 0.5 * self.mix,
            right * (1. - self.mix) + (b - d) * 0.5 * self.mix,
        ]
    }
}

#[derive(Deserialize, TS)]
pub struct Render {
    #[ts(optional)]
    pub reverb: Option<Reverb>,
    #[ts(optional)]
    pub robot: Option<Robot>,
    #[ts(optional)]
    pub lofi: Option<LoFi>,
    #[ts(optional)]
    pub echo: Option<Echo>,
    pub project: String,
    #[ts(optional)]
    pub fx: Option<processing::Processing>,
}
fn processor(fx: processing::Processing) -> Result<impl FnMut(usize, f32) -> f32, ApiError> {
    fx.validate().map_err(|_| bad())?;
    if fx.stems_changed() {
        return Err(bad());
    }
    let bypass = fx == processing::Processing::default();

    let mut state = [[0f32; 3]; 2];
    let gain = fx.eq_db.map(|db| 10f32.powf(db / 20.));
    let alpha = |hz: f32| 1. - (-std::f32::consts::TAU * hz / 48000.).exp();
    let cutoff = alpha(if fx.filter < 0. {
        20000. * (80f32 / 20000.).powf(-fx.filter)
    } else {
        20. * 600f32.powf(fx.filter)
    });
    Ok(move |ch: usize, x: f32| {
        if bypass {
            return x;
        }
        let [lo, hi, lp] = &mut state[ch];
        *lo += alpha(200.) * (x - *lo);
        *hi += alpha(2000.) * (x - *hi);
        let y = *lo * gain[0] + (*hi - *lo) * gain[1] + (x - *hi) * gain[2];
        *lp += cutoff * (y - *lp);
        if fx.filter < 0. {
            *lp
        } else if fx.filter > 0. {
            y - *lp
        } else {
            y
        }
    })
}
fn render(dir: &Path, params: Render) -> Result<Value, ApiError> {
    let edit = open(dir, params.project)?;
    let clips = &edit.clips;
    let mut process = processor(params.fx.unwrap_or_default())?;
    if let Some(r) = &params.robot
        && (!(20..=2000).contains(&r.hz) || !(0.0..=1.0).contains(&r.mix))
    {
        return Err(bad());
    }
    let end = validate(dir, clips)?;
    if end == 0 {
        return Err(bad());
    }
    let quantizer = match params.lofi {
        Some(l) if (2..=16).contains(&l.bits) && (1..=48).contains(&l.hold_frames) => {
            Some(((1u32 << (16 - l.bits)) as f32, l.hold_frames))
        }
        Some(_) => return Err(bad()),
        None => None,
    };
    let mut held = [0.0; 2];
    let (delay, tail, decay) = match params.echo {
        Some(e)
            if (1..=2000).contains(&e.delay_ms)
                && (1..=8).contains(&e.repeats)
                && (0.0..=1.0).contains(&e.decay) =>
        {
            let delay = e.delay_ms * 48;
            (delay, delay * u32::from(e.repeats), e.decay)
        }
        Some(_) => return Err(bad()),
        None => (0, 0, 0.0),
    };
    let mut pending = vec![0f32; tail as usize * 2];
    let mut cursor = 0;
    let mut inputs = Vec::new();
    for c in clips {
        let mut r = reader(dir, &c.recording)?;
        r.seek(c.offset).map_err(|_| failed())?;
        inputs.push((c, r));
    }
    let tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
    let mut out =
        hound::WavWriter::new(BufWriter::new(tmp.reopen().map_err(|_| failed())?), spec())
            .map_err(|_| failed())?;
    let mut block = [0f32; 8192];
    let dry_end = end;
    let (mut room, ring_out) = match params.reverb {
        Some(r) if (100..=5000).contains(&r.decay_ms) && (0.0..=1.0).contains(&r.mix) => {
            if r.mix == 0. {
                (None, 0)
            } else {
                let frames = r.decay_ms * 48;
                (Some(Room::new(r)), frames)
            }
        }
        Some(_) => return Err(bad()),
        None => (None, 0),
    };
    let end = end + tail + ring_out;
    for from in (0..end).step_by(4096) {
        let to = end.min(from + 4096);
        block.fill(0.);
        for (c, r) in &mut inputs {
            let mut it = r.samples::<i16>();
            for frame in from.max(c.start)..to.min(c.start + c.frames) {
                let i = frame - c.start;
                let gain = c.gain * fade(i, c.fade_in) * fade(c.frames - 1 - i, c.fade_out);
                for ch in 0..2 {
                    block[(frame - from) as usize * 2 + ch] +=
                        gain * f32::from(it.next().ok_or_else(failed)?.map_err(|_| failed())?);
                }
            }
        }
        let mut modulation = 1.0;
        let mut stereo = [0.; 2];
        for (i, &s) in block[..(to - from) as usize * 2].iter().enumerate() {
            let ch = i % 2;
            let frame = from + (i / 2) as u32;
            if ch == 0
                && let Some(r) = &params.robot
            {
                // Bound the phase before converting to float, even for hour-long edits.
                let phase = (frame % 48000) * r.hz % 48000;
                let carrier = (std::f32::consts::TAU * phase as f32 / 48000.).cos();
                modulation = (1. - r.mix) + r.mix * carrier;
            }
            let mut dry = process(ch, s) * modulation;
            if let Some((step, hold)) = quantizer {
                if frame.is_multiple_of(hold) {
                    held[ch] = ((dry / step).round() * step).clamp(-32768., 32768. - step);
                }
                dry = if frame < dry_end { held[ch] } else { 0. };
            }
            let mut mixed = dry;
            if !pending.is_empty() {
                // Each tap schedules a dry copy. Never feed earlier echoes back into the delay.
                mixed += std::mem::take(&mut pending[cursor]);
                let mut tap = dry;
                let step = delay as usize * 2;
                for offset in (step..=pending.len()).step_by(step) {
                    tap *= decay;
                    let slot = (cursor + offset) % pending.len();
                    pending[slot] += tap;
                }
                cursor = (cursor + 1) % pending.len();
            }
            stereo[ch] = mixed;
            if ch == 1 {
                if let Some(room) = &mut room {
                    stereo = room.apply(frame as usize, stereo);
                }
                for sample in stereo {
                    out.write_sample(sample.round() as i16)
                        .map_err(|_| failed())?;
                }
            }
        }
    }
    out.finalize().map_err(|_| failed())?;
    let recording = id();
    tmp.persist_noclobber(dir.join(format!("{recording}.wav")))
        .map_err(|_| failed())?;
    Ok(json!(Recording { recording }))
}
pub(super) fn edit(dir: &Path, m: &str, p: Value) -> Result<Value, ApiError> {
    match m {
        "project_create" => store(
            dir,
            Project {
                project: id(),
                clips: vec![],
            },
        ),
        "project_save" => {
            let edit: Project = parse(p)?;
            open(dir, edit.project.clone())?;
            store(dir, edit)
        }
        "project_split" => {
            let s: Split = parse(p)?;
            let mut edit = open(dir, s.project)?;
            validate(dir, &edit.clips)?;
            let i = s.index as usize;
            let c = edit.clips.get_mut(i).ok_or_else(bad)?;
            let at = s.frame.checked_sub(c.start).ok_or_else(bad)?;
            if at == 0 || at >= c.frames || at < c.fade_in || c.frames - at < c.fade_out {
                return Err(bad());
            }
            let right = Clip {
                recording: c.recording.clone(),
                track: c.track,
                start: s.frame,
                offset: c.offset + at,
                frames: c.frames - at,
                gain: c.gain,
                fade_in: 0,
                fade_out: c.fade_out,
            };
            c.frames = at;
            c.fade_out = 0;
            edit.clips.insert(i + 1, right);
            store(dir, edit)
        }
        "export_wav" => {
            let query: ExportWav = parse(p)?;
            let wav = reader(dir, &query.recording)?;
            let payload = u64::from(wav.len()) * 2;
            let mut file = wav.into_inner();
            let len = file.get_ref().metadata().map_err(|_| failed())?.len();
            // Lab writes PCM last. Reject truncated recordings and unexpected trailing data.
            if file.stream_position().map_err(|_| failed())? + payload != len {
                return Err(bad());
            }
            let total_bytes = u32::try_from(len).map_err(|_| bad())?;
            let byte_offset = query.byte_offset.unwrap_or_default();
            if byte_offset >= total_bytes {
                return Err(bad());
            }
            file.seek(SeekFrom::Start(u64::from(byte_offset)))
                .map_err(|_| failed())?;
            let mut bytes = vec![0; (total_bytes - byte_offset).min(65536) as usize];
            file.read_exact(&mut bytes).map_err(|_| failed())?;
            Ok(json!(WavChunk {
                byte_offset,
                total_bytes,
                bytes
            }))
        }
        "read_audio" => {
            let r: ReadAudio = parse(p)?;
            pcm(dir, &r.recording, r.offset, Default::default())
        }
        "project_render" => render(dir, parse(p)?),
        "project_get" => Ok(json!(open(dir, parse::<ProjectId>(p)?.project)?)),
        _ => Err(bad()),
    }
}
pub(super) fn pcm(
    dir: &Path,
    rec: &str,
    offset: u32,
    fx: processing::Processing,
) -> Result<Value, ApiError> {
    let mut process = processor(fx)?;
    let mut r = reader(dir, rec)?;
    let total = r.duration();
    if offset >= total {
        return Err(bad());
    }
    // Prime the low-pass state before each seek to avoid clicks at packet edges.
    let start = offset.saturating_sub(8192);
    r.seek(start).map_err(|_| failed())?;
    let mut samples = Vec::new();
    let mut input = r.samples::<i16>();
    for frame in start..total.min(offset.saturating_add(48000)) {
        for ch in 0..2 {
            let x = f32::from(input.next().ok_or_else(failed)?.map_err(|_| failed())?);
            let z = process(ch, x);
            if frame >= offset {
                samples.push(z.round() as i16)
            }
        }
    }
    Ok(json!(Pcm {
        samples,
        offset,
        total
    }))
}
