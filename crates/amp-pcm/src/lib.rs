pub mod live;
mod opus_encode;
pub use opus_encode::write_opus;
use std::{fs::File, io::ErrorKind, path::Path};
use symphonia::core::codecs::CodecRegistry;
pub use symphonia::core::io::MediaSource;
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};
use symphonia::default::get_probe;

// One packet per Ogg page. Include a terminal zero lace for exact multiples of 255.
pub fn ogg_page(out: &mut Vec<u8>, sequence: u32, flags: u8, granule: u64, body: &[u8]) {
    let at = out.len();
    out.extend(b"OggS");
    out.extend([0, flags]);
    out.extend(granule.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend(sequence.to_le_bytes());
    out.extend([0; 4]);
    out.push((body.len() / 255 + 1) as u8);
    out.extend(std::iter::repeat_n(255, body.len() / 255));
    out.push((body.len() % 255) as u8);
    out.extend(body);
    let mut crc = 0u32;
    for byte in &out[at..] {
        crc ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc >> 31 != 0 { 0x04c11db7 } else { 0 };
        }
    }
    out[at + 22..at + 26].copy_from_slice(&crc.to_le_bytes());
}

/// Register additional built-in Symphonia decoders here for playback, conversion and analysis.
pub fn codecs() -> &'static CodecRegistry {
    static CODECS: std::sync::LazyLock<CodecRegistry> = std::sync::LazyLock::new(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_all::<symphonia_adapter_libopus::OpusDecoder>();
        registry
    });
    &CODECS
}

const RATE: u64 = 48_000;
pub const DECODE_BLOCK_SAMPLES: usize = 8192;
// shortcut: 256 MiB per decoded song, switch to a sliding window for long recordings.
pub const MAX_FRAMES: u64 = 256 * 1024 * 1024 / 8;
const INVALID: &str = "Cannot decode this audio file.";

/// Lab and DJ bipolar filter knob. Zero is bypass at 20 kHz.
pub fn filter_hz(filter: f32) -> f32 {
    if filter <= 0. {
        20000. * (80f32 / 20000.).powf(-filter)
    } else {
        20. * 600f32.powf(filter)
    }
}

/// Use the underlying audio extension as a decoder hint without renaming a download.
pub fn audio_name(path: &Path) -> &Path {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("download"))
        && let Some(stem) = path.file_stem()
        && let inner = Path::new(stem)
        && inner
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "mp3" | "wav" | "m4a" | "m4b" | "ogg" | "opus" | "webm" | "flac"
                )
            })
    {
        return inner;
    }
    path
}

pub fn decode(path: &Path) -> Result<Vec<f32>, String> {
    let file = File::open(path).map_err(|_| "Cannot open this song.")?;
    decode_source(
        Box::new(file),
        audio_name(path).extension().and_then(|e| e.to_str()),
    )
}

pub fn decode_source(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
) -> Result<Vec<f32>, String> {
    let mut song = Vec::new();
    source_blocks(source, extension, 0., |samples, _| {
        if song.len() + samples.len() > MAX_FRAMES as usize * 2 {
            return Err("This song is too long for the player buffer.".into());
        }
        song.try_reserve(samples.len())
            .map_err(|_| "Insufficient audio memory.")?;
        song.extend(samples);
        Ok(())
    })?;
    Ok(song)
}

pub fn blocks(
    path: &Path,
    seconds: f64,
    emit: impl FnMut(Vec<f32>, f64) -> Result<(), String>,
) -> Result<(), String> {
    let file = File::open(path).map_err(|_| "Cannot open this song.")?;
    source_blocks(
        Box::new(file),
        audio_name(path).extension().and_then(|e| e.to_str()),
        seconds,
        emit,
    )
}

/// Feed a seekable source to the same bounded decoder used for local playback.
pub fn source_blocks(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
    seconds: f64,
    mut emit: impl FnMut(Vec<f32>, f64) -> Result<(), String>,
) -> Result<(), String> {
    use symphonia::core::formats::{SeekMode, SeekTo};
    let stream = MediaSourceStream::new(source, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = extension {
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
        .map_err(|_| INVALID)?
        .format;
    // Phone MP4s may list video, captions or timecode ahead of the AAC stream.
    let (track, mut decoder) = format
        .tracks()
        .iter()
        .find_map(|track| {
            codecs()
                .make(&track.codec_params, &DecoderOptions::default())
                .ok()
                .map(|decoder| (track, decoder))
        })
        .ok_or("Unsupported audio codec.")?;
    let id = track.id;
    let params = &track.codec_params;
    let duration = match (params.n_frames, params.sample_rate) {
        (Some(n), Some(rate)) if rate > 0 => n as f64 / f64::from(rate),
        _ => 0.,
    };
    let time_base = params.time_base;
    let mut skip = 0;
    if seconds > 0. {
        let seek = format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: seconds.into(),
                    track_id: Some(id),
                },
            )
            .map_err(|_| INVALID)?;
        let delta = time_base
            .ok_or(INVALID)?
            .calc_time(seek.required_ts.saturating_sub(seek.actual_ts));
        skip = ((delta.seconds as f64 + delta.frac) * RATE as f64).round() as u64;
    }
    let mut out = Vec::with_capacity(DECODE_BLOCK_SAMPLES);
    let mut produced = 0u64;
    let mut previous = [0.; 2];
    let mut frames = 0;
    let mut rate = 0;
    loop {
        let packet = match format.next_packet() {
            Ok(p) if p.track_id() == id => p,
            Ok(_) => continue,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(INVALID.into()),
        };
        let decoded = decoder.decode(&packet).map_err(|_| INVALID)?;
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if !(1..=2).contains(&channels)
            || !(4000..=384000).contains(&spec.rate)
            || decoded.capacity() > 1_048_576
            || (rate != 0 && rate != spec.rate as u64)
        {
            return Err(INVALID.into());
        }
        rate = spec.rate as u64;
        let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        samples.copy_interleaved_ref(decoded);
        for frame in samples.samples().chunks_exact(channels) {
            if frame.iter().any(|v| !v.is_finite()) {
                return Err(INVALID.into());
            }
            let current = [frame[0].clamp(-1., 1.), frame[channels - 1].clamp(-1., 1.)];
            // Keep the fractional phase across packets and interpolate adjacent source frames.
            while produced * rate <= frames * RATE {
                let delta = frames * RATE - produced * rate;
                produced += 1;
                if produced <= skip {
                    continue;
                }
                let weight = delta as f32 / RATE as f32;
                for c in 0..2 {
                    out.push(current[c] + weight * (previous[c] - current[c]))
                }
                if out.len() == DECODE_BLOCK_SAMPLES {
                    emit(out, duration)?;
                    out = Vec::with_capacity(DECODE_BLOCK_SAMPLES);
                }
            }
            previous = current;
            frames += 1;
        }
    }
    if frames == 0 {
        return Err(INVALID.into());
    }
    while produced * rate < frames * RATE {
        produced += 1;
        if produced > skip {
            out.extend(previous)
        }
    }
    if !out.is_empty() {
        emit(out, duration)?;
    }
    Ok(())
}

#[cfg(any(test, feature = "fixture"))]
pub fn tone() -> tempfile::NamedTempFile {
    let file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
    let mut bytes = b"RIFF".to_vec();
    bytes.extend(16036u32.to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    for n in [1u16, 1] {
        bytes.extend(n.to_le_bytes())
    }
    for n in [8000u32, 16000] {
        bytes.extend(n.to_le_bytes())
    }
    for n in [2u16, 16] {
        bytes.extend(n.to_le_bytes())
    }
    bytes.extend(b"data");
    bytes.extend(16000u32.to_le_bytes());
    for i in 0..8000 {
        bytes.extend(
            ((10000. * (std::f64::consts::TAU * 440. * i as f64 / 8000.).sin()) as i16)
                .to_le_bytes(),
        )
    }
    std::fs::write(file.path(), bytes).unwrap();
    file
}
/// Decode an explicit Open With selection without enrolling it in Library.
pub struct Opened {
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub samples: Vec<f32>,
}
pub fn opened(path: &Path) -> Result<Opened, String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use symphonia::core::meta::StandardTagKey;
    if !path.is_absolute() || !path.is_file() {
        return Err(INVALID.into());
    }
    let samples = decode(path)?;
    if samples.len() < 2 {
        return Err(INVALID.into());
    }
    let mut hash = DefaultHasher::new();
    for pair in samples.chunks(1024) {
        pair[0].to_bits().hash(&mut hash);
    }
    samples.len().hash(&mut hash);
    path.hash(&mut hash);
    let mut track = Opened {
        id: format!("file:{:016x}", hash.finish()),
        title: path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Audio")
            .into(),
        artist: None,
        bpm: None,
        key: None,
        samples,
    };
    let file = File::open(path).map_err(|_| INVALID)?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = audio_name(path).extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    if let Ok(mut media) = get_probe().format(
        &hint,
        stream,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    ) {
        let mut tags = |revision: &symphonia::core::meta::MetadataRevision| {
            for tag in revision.tags() {
                let value: String = tag.value.to_string().chars().take(512).collect();
                match tag.std_key {
                    Some(StandardTagKey::TrackTitle) => track.title = value,
                    Some(StandardTagKey::Artist) => track.artist = Some(value),
                    Some(StandardTagKey::Bpm) => {
                        track.bpm = value.parse().ok().filter(|v| (20.0..=400.0).contains(v))
                    }
                    _ if tag.key.eq_ignore_ascii_case("initialkey") || tag.key == "TKEY" => {
                        track.key = Some(value)
                    }
                    _ => {}
                }
            }
        };
        if let Some(meta) = media.metadata.get()
            && let Some(rev) = meta.current()
        {
            tags(rev)
        }
        if let Some(rev) = media.format.metadata().current() {
            tags(rev)
        }
    }
    Ok(track)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seek_past_song_buffer_limit_decodes_only_tail() {
        let file = tone();
        let mut header = std::fs::read(file.path()).unwrap();
        let size = 16_000u32 * 901;
        header[4..8].copy_from_slice(&(size + 36).to_le_bytes());
        header[40..44].copy_from_slice(&size.to_le_bytes());
        std::fs::write(file.path(), header).unwrap();
        file.as_file().set_len(u64::from(size + 44)).unwrap();
        let mut frames = 0;
        blocks(file.path(), 900., |samples, duration| {
            assert_eq!(duration, 901.);
            assert!(samples.len() <= 8192);
            frames += samples.len() / 2;
            Ok(())
        })
        .unwrap();
        assert_eq!(frames, 48_000);
    }
    #[test]
    fn resamples_mono_across_packets() {
        let file = super::tone();
        let audio = decode(file.path()).unwrap();
        assert_eq!(audio.len(), 96_000);
        assert!(audio.as_chunks::<2>().0.iter().all(|f| f[0] == f[1]));
        assert!(audio[2] > 0. && audio[2] < audio[12]);
        assert!(audio[48_020] > 0.1);
        std::fs::write(file.path(), b"invalid").unwrap();
        assert!(decode(file.path()).is_err());
    }
}
