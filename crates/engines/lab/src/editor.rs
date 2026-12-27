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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    pub project: String,
    pub clips: Vec<Clip>,
}
#[derive(Deserialize, TS)]
pub struct StemTracks {
    pub vocals: String,
    pub drums: String,
    pub bass: String,
    pub melody: String,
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
    pub start_frame: Option<u32>,
    #[ts(optional)]
    pub frames: Option<u32>,
    #[ts(optional)]
    pub byte_offset: Option<u32>,
}
#[derive(Serialize, TS)]
pub struct WavChunk {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub start_frame: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub frames: Option<u32>,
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
pub(super) fn rename_project(dir: &Path, id: String, name: String) -> Result<(), ApiError> {
    let mut p = open(dir, id)?;
    p.name = Some(name);
    store(dir, p).map(|_| ())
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

#[derive(Deserialize, TS)]
pub struct AutoTune {
    #[ts(optional)]
    pub key: Option<String>,
    pub strength: f32,
}
#[derive(Deserialize, TS)]
pub struct Render {
    #[ts(optional)]
    pub auto_tune: Option<AutoTune>,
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
    /// Render only from this frame (issue 360 "Clip IN–OUT"). Both or neither of start and end.
    #[ts(optional)]
    pub start_frame: Option<u32>,
    #[ts(optional)]
    pub end_frame: Option<u32>,
}
/// The clips that sound between `from` and `to`, cut to that window and moved to start at 0.
pub fn window(clips: &[Clip], from: u32, to: u32) -> Vec<Clip> {
    clips
        .iter()
        .filter_map(|c| {
            let a = c.start.max(from);
            let b = (c.start + c.frames).min(to);
            (b > a).then(|| {
                let frames = b - a;
                Clip {
                    recording: c.recording.clone(),
                    track: c.track,
                    start: a - from,
                    offset: c.offset + (a - c.start),
                    frames,
                    gain: c.gain,
                    fade_in: if a == c.start {
                        c.fade_in.min(frames)
                    } else {
                        0
                    },
                    fade_out: if b == c.start + c.frames {
                        c.fade_out.min(frames)
                    } else {
                        0
                    },
                }
            })
        })
        .collect()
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
    let cutoff = alpha(amp_pcm::filter_hz(fx.filter));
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
fn mix_block(
    inputs: &mut [(&Clip, Reader)],
    from: u32,
    to: u32,
    block: &mut [f32],
) -> Result<(), ApiError> {
    block.fill(0.);
    for (c, r) in inputs {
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
    Ok(())
}

#[derive(Deserialize, TS)]
pub struct ProjectRead {
    pub project: String,
    pub offset: u32,
    #[ts(optional)]
    pub fx: Option<processing::Processing>,
}
fn preview(dir: &Path, params: ProjectRead) -> Result<Value, ApiError> {
    let project = open(dir, params.project)?;
    let total = validate(dir, &project.clips)?;
    let offset = params.offset;
    if offset >= total {
        return Err(bad());
    }
    let mut process = processor(params.fx.unwrap_or_default())?;
    let start = offset.saturating_sub(8192);
    let end = total.min(offset.saturating_add(48000));
    let mut inputs = Vec::new();
    for c in &project.clips {
        if c.start >= end || c.start + c.frames <= start {
            continue;
        }
        let mut r = reader(dir, &c.recording)?;
        r.seek(c.offset + start.saturating_sub(c.start))
            .map_err(|_| failed())?;
        inputs.push((c, r));
    }
    let mut block = vec![0f32; (end - start) as usize * 2];
    mix_block(&mut inputs, start, end, &mut block)?;
    let mut samples = Vec::with_capacity((end - offset) as usize * 2);
    for (i, x) in block.into_iter().enumerate() {
        let y = process(i % 2, x);
        if i / 2 >= (offset - start) as usize {
            samples.push(y.round() as i16)
        }
    }
    Ok(json!(Pcm {
        samples,
        offset,
        total
    }))
}
fn render(dir: &Path, params: Render) -> Result<Value, ApiError> {
    let mut edit = open(dir, params.project)?;
    // Validate before window arithmetic, including clips restored from disk.
    let total = validate(dir, &edit.clips)?;
    let end = match (params.start_frame, params.end_frame) {
        (None, None) => total,
        (Some(from), Some(to)) if to > from && to <= total => {
            edit.clips = window(&edit.clips, from, to);
            if edit.clips.is_empty() {
                return Err(bad());
            }
            to - from
        }
        _ => return Err(bad()),
    };
    let clips = &edit.clips;
    let mut process = processor(params.fx.unwrap_or_default())?;
    let mut tune = amp_lab_dsp::AutoTune::default();
    if let Some(t) = params.auto_tune {
        tune.configure(t.key.as_deref(), t.strength)
            .map_err(|_| bad())?;
    }
    let has_lofi = params.lofi.is_some();
    let mut color = amp_lab_dsp::Color::default();
    if let Some(r) = params.robot {
        color.set_robot(r.hz, r.mix).map_err(|_| bad())?;
    }
    if let Some(l) = params.lofi {
        color
            .set_lofi(l.bits, l.hold_frames.try_into().map_err(|_| bad())?, 1.)
            .map_err(|_| bad())?;
    }
    if end == 0 {
        return Err(bad());
    }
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
    let mut room = amp_lab_dsp::Room::default();
    if let Some(r) = params.reverb {
        room.configure(r.decay_ms, r.mix).map_err(|_| bad())?;
    }
    let ring_out = if room.mix() > 0. {
        room.decay_ms() * 48
    } else {
        0
    };
    let end = end + tail + ring_out;
    for from in (0..end).step_by(4096) {
        let to = end.min(from + 4096);
        mix_block(&mut inputs, from, to, &mut block)?;
        for (i, pair) in block[..(to - from) as usize * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
        {
            let frame = from + i as u32;
            let mut stereo =
                color.apply(tune.apply(std::array::from_fn(|ch| process(ch, pair[ch]) / 32768.)));
            for sample in &mut stereo {
                let dry = if frame >= dry_end && has_lofi {
                    0.
                } else {
                    *sample * 32768.
                };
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
                *sample = mixed;
            }
            for sample in room.apply(stereo) {
                out.write_sample(sample.round() as i16)
                    .map_err(|_| failed())?;
            }
        }
    }
    out.finalize().map_err(|_| failed())?;
    let recording = id();
    tmp.persist_noclobber(dir.join(format!("{recording}.wav")))
        .map_err(|_| failed())?;
    let title = edit
        .name
        .unwrap_or_else(|| format!("Project {}", &edit.project[..8]));
    names::write(
        dir,
        &recording,
        names::Label {
            name: format!("{} mix", title.chars().take(156).collect::<String>()),
            source: RecordingSource::Render,
        },
        false,
    )?;
    Ok(json!(Recording { recording }))
}
pub(super) fn edit(dir: &Path, m: &str, p: Value) -> Result<Value, ApiError> {
    match m {
        "project_from_stems" => {
            let stems: StemTracks = parse(p)?;
            let ids = [stems.vocals, stems.drums, stems.bass, stems.melody];
            let mut clips = Vec::new();
            let frames = reader(dir, &ids[0])?.duration();
            for (i, recording) in ids.iter().enumerate() {
                if ids[..i].contains(recording) || reader(dir, recording)?.duration() != frames {
                    return Err(bad());
                }
                clips.push(Clip {
                    recording: recording.clone(),
                    track: i as u16,
                    start: 0,
                    offset: 0,
                    frames,
                    gain: 1.,
                    fade_in: 0,
                    fade_out: 0,
                });
            }
            store(
                dir,
                Project {
                    project: id(),
                    name: None,
                    clips,
                },
            )
        }
        "project_create" => store(
            dir,
            Project {
                project: id(),
                name: None,
                clips: vec![],
            },
        ),
        "project_save" => {
            let mut edit: Project = parse(p)?;
            edit.name = open(dir, edit.project.clone())?.name;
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
            let duration = wav.duration();
            let payload = u64::from(wav.len()) * 2;
            let mut file = wav.into_inner();
            let len = file.get_ref().metadata().map_err(|_| failed())?.len();
            // Lab writes PCM last. Reject truncated recordings and unexpected trailing data.
            let data_start = file.stream_position().map_err(|_| failed())?;
            if data_start + payload != len {
                return Err(bad());
            }
            let (skip, body) = match (query.start_frame, query.frames) {
                (None, None) => (0, payload),
                (Some(start), Some(frames))
                    if frames > 0 && start < duration && frames <= duration - start =>
                {
                    (u64::from(start) * 4, u64::from(frames) * 4)
                }
                _ => return Err(bad()),
            };
            let total_bytes = u32::try_from(data_start + body).map_err(|_| bad())?;
            let byte_offset = query.byte_offset.unwrap_or_default();
            if byte_offset >= total_bytes {
                return Err(bad());
            }
            let len = (total_bytes - byte_offset).min(65536) as usize;
            let mut bytes = Vec::with_capacity(len);
            let pos = u64::from(byte_offset);
            // Lab writes PCM last. Reissue the same header with corrected RIFF and
            // data lengths, even for a retry that starts inside either length field.
            if pos < data_start {
                if !(44..=65536).contains(&data_start) {
                    return Err(bad());
                }
                let mut header = vec![0; data_start as usize];
                file.rewind().map_err(|_| failed())?;
                file.read_exact(&mut header).map_err(|_| failed())?;
                if query.frames.is_some() {
                    header[4..8].copy_from_slice(&(total_bytes - 8).to_le_bytes());
                    header[data_start as usize - 4..].copy_from_slice(&(body as u32).to_le_bytes());
                }
                bytes.extend_from_slice(&header[pos as usize..]);
            }
            let used = bytes.len();
            if used < len {
                file.seek(SeekFrom::Start(pos.max(data_start) + skip))
                    .map_err(|_| failed())?;
                bytes.resize(len, 0);
                file.read_exact(&mut bytes[used..]).map_err(|_| failed())?;
            }
            Ok(json!(WavChunk {
                start_frame: query.start_frame,
                frames: query.frames,
                byte_offset,
                total_bytes,
                bytes
            }))
        }
        "read_audio" => {
            let r: ReadAudio = parse(p)?;
            pcm(dir, &r.recording, r.offset, Default::default())
        }
        "project_read" => preview(dir, parse(p)?),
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

#[cfg(test)]
mod window_tests {
    use super::*;
    fn clip(start: u32, offset: u32, frames: u32) -> Clip {
        Clip {
            recording: "r".into(),
            track: 0,
            start,
            offset,
            frames,
            gain: 1.,
            fade_in: 100,
            fade_out: 100,
        }
    }
    #[test]
    fn cuts_clips_to_the_in_out_window() {
        let w = window(
            &[clip(0, 0, 1000), clip(1500, 50, 1000), clip(5000, 0, 10)],
            500,
            2000,
        );
        assert_eq!(w.len(), 2);
        // First clip keeps its tail from 500, loses its fade-in.
        assert_eq!(
            (
                w[0].start,
                w[0].offset,
                w[0].frames,
                w[0].fade_in,
                w[0].fade_out
            ),
            (0, 500, 500, 0, 100)
        );
        // Second starts 1000 into the window and is cut at 2000.
        assert_eq!(
            (
                w[1].start,
                w[1].offset,
                w[1].frames,
                w[1].fade_in,
                w[1].fade_out
            ),
            (1000, 50, 500, 100, 0)
        );
    }
}
