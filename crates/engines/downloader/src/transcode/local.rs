//! In-process conversion for Android and isolated add-ons. AMP's decoder
//! supplies bounded, interleaved 48 kHz stereo blocks. Never buffer a whole song.
use super::{Error, Format, Path};
use mp4::{AacConfig, Mp4Config, Mp4Sample, Mp4Writer, TrackConfig};
use rusty_aac::{AacEncoder, AacEncoderConfig};
use rusty_mp3::{Mp3Encoder, Mp3EncoderConfig};
use std::{
    fs::File,
    io::{Seek, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tempfile::NamedTempFile;

const RATE: u32 = 48_000;
const MAX_FRAMES: u64 = RATE as u64 * 12 * 60 * 60;
const WRITE_ERROR: &str = "Cannot write the converted audio.";
const ENCODE_ERROR: &str = "Cannot encode this audio.";

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(super) async fn convert(
    src: &Path,
    dst: &Path,
    bitrate: &str,
    format: Format,
) -> super::Result<()> {
    let kbps = bitrate
        .trim_end_matches('k')
        .parse::<u32>()
        .ok()
        .filter(|v| matches!(*v, 64 | 80 | 96 | 112 | 128 | 160 | 192 | 224 | 256 | 320))
        .ok_or_else(|| Error::Msg("Unsupported audio bitrate.".into()))?;
    let parent = dst
        .parent()
        .ok_or_else(|| Error::Msg(WRITE_ERROR.into()))?
        .to_owned();
    let input = src.to_owned();
    let stop = Arc::new(AtomicBool::new(false));
    let _cancel = Cancel(stop.clone());
    let job = tokio::task::spawn_blocking(move || -> super::Result<NamedTempFile> {
        let mut tmp = NamedTempFile::new_in(parent)?;
        let out = tmp.as_file_mut();
        match format {
            Format::Mp3 => write_mp3(&input, out, kbps, &stop),
            Format::M4a => write_m4a(&input, out, kbps, &stop),
            Format::Opus => amp_pcm::write_opus(out, kbps, 10, |emit| blocks(&input, &stop, emit)),
            Format::Flac => write_flac(&input, out, &stop),
            Format::Keep => return Err(Error::Msg(ENCODE_ERROR.into())),
        }
        .map_err(Error::Msg)?;
        out.sync_all()?;
        if out.metadata()?.len() == 0 {
            return Err(Error::Msg(ENCODE_ERROR.into()));
        }
        Ok(tmp)
    });
    // The worker owns only a temporary file. A timed-out or cancelled task
    // cannot publish a partial output even if a blocking write finishes late.
    let tmp = tokio::time::timeout(Duration::from_secs(1800), job)
        .await
        .map_err(|_| Error::Msg("Audio conversion timed out.".into()))?
        .map_err(|_| Error::Msg(ENCODE_ERROR.into()))??;
    tmp.persist_noclobber(dst).map_err(|e| Error::Io(e.error))?;
    Ok(())
}

fn blocks(
    input: &Path,
    stop: &AtomicBool,
    mut emit: impl FnMut(&[f32]) -> Result<(), String>,
) -> Result<(), String> {
    let mut frames = 0u64;
    amp_pcm::blocks(input, 0., |samples, _| {
        if stop.load(Ordering::Relaxed) {
            return Err("Conversion cancelled.".into());
        }
        frames += (samples.len() / 2) as u64;
        if frames > MAX_FRAMES {
            return Err("Local conversion supports up to 12 hours.".into());
        }
        emit(&samples)
    })?;
    if frames == 0 {
        return Err(ENCODE_ERROR.into());
    }
    Ok(())
}

fn write_flac(input: &Path, out: &mut File, stop: &AtomicBool) -> Result<(), String> {
    use flacenc::{
        bitsink::ByteSink,
        component::{BitRepr, Stream},
        config::Encoder,
        encode_fixed_size_frame,
        error::Verify,
        source::{Context, Fill, FrameBuf},
    };
    const BLOCK: usize = 4096;
    const HEADER: usize = 42; // fLaC, metadata header and STREAMINFO
    let config = Encoder::default()
        .into_verified()
        .map_err(|_| ENCODE_ERROR)?;
    let mut stream = Stream::new(RATE as usize, 2, 24).map_err(|_| ENCODE_ERROR)?;
    let mut context = Context::new(24, 2);
    let mut buffer = FrameBuf::with_size(2, BLOCK).map_err(|_| ENCODE_ERROR)?;
    let mut pending = Vec::with_capacity(BLOCK * 2);
    let mut bytes = ByteSink::new();
    out.write_all(&[0; HEADER]).map_err(|_| WRITE_ERROR)?;
    let mut emit = |pcm: &[i32]| -> Result<(), String> {
        buffer.fill_interleaved(pcm).map_err(|_| ENCODE_ERROR)?;
        let number = context.total_samples() / BLOCK;
        context.fill_interleaved(pcm).map_err(|_| ENCODE_ERROR)?;
        let frame = encode_fixed_size_frame(&config, &buffer, number, stream.stream_info())
            .map_err(|_| ENCODE_ERROR)?;
        stream.stream_info_mut().update_frame_info(&frame);
        bytes.clear();
        frame.write(&mut bytes).map_err(|_| ENCODE_ERROR)?;
        out.write_all(bytes.as_slice())
            .map_err(|_| WRITE_ERROR.to_string())
    };
    blocks(input, stop, |samples| {
        for sample in samples {
            pending.push((sample * 8_388_608.).round().clamp(-8_388_608., 8_388_607.) as i32);
            if pending.len() == BLOCK * 2 {
                emit(&pending)?;
                pending.clear();
            }
        }
        Ok(())
    })?;
    if !pending.is_empty() {
        emit(&pending)?;
    }
    // Rewrite only STREAMINFO once we know the exact frame sizes and sample count.
    let info = stream.stream_info_mut();
    info.set_block_sizes(BLOCK, BLOCK)
        .map_err(|_| ENCODE_ERROR)?;
    info.set_total_samples(context.total_samples());
    info.set_md5_digest(&context.md5_digest());
    bytes.clear();
    stream.write(&mut bytes).map_err(|_| ENCODE_ERROR)?;
    if bytes.as_slice().len() != HEADER {
        return Err(ENCODE_ERROR.into());
    }
    out.rewind()
        .and_then(|_| out.write_all(bytes.as_slice()))
        .map_err(|_| WRITE_ERROR.to_string())
}

fn write_mp3(input: &Path, out: &mut File, kbps: u32, stop: &AtomicBool) -> Result<(), String> {
    let mut encoder = Mp3Encoder::new(Mp3EncoderConfig {
        bitrate_kbps: kbps,
        vbr_quality: None,
    });
    let drain = |enc: &mut Mp3Encoder, file: &mut File| -> Result<(), String> {
        while let Ok(bytes) = enc.next_packet() {
            file.write_all(&bytes).map_err(|_| WRITE_ERROR)?;
        }
        Ok(())
    };
    blocks(input, stop, |samples| {
        encoder
            .push_pcm_f32(samples, 2, RATE)
            .map_err(|_| ENCODE_ERROR)?;
        drain(&mut encoder, out)
    })?;
    encoder.finish();
    drain(&mut encoder, out)?;
    // The streaming encoder reserves the first frame for the final Info tag.
    if let Some(tag) = encoder.lame_tag_frame() {
        out.rewind().map_err(|_| WRITE_ERROR)?;
        out.write_all(tag).map_err(|_| WRITE_ERROR)?;
    }
    Ok(())
}

fn write_m4a(input: &Path, out: &mut File, kbps: u32, stop: &AtomicBool) -> Result<(), String> {
    let mut encoder = AacEncoder::new(AacEncoderConfig {
        bitrate_bps: kbps * 1000,
        ..Default::default()
    });
    encoder.set_streaming(true);
    let brand = "M4A ".parse().map_err(|_| ENCODE_ERROR)?;
    let config = Mp4Config {
        major_brand: brand,
        minor_version: 0,
        compatible_brands: vec![brand, "isom".parse().map_err(|_| ENCODE_ERROR)?],
        timescale: RATE,
    };
    let mut writer = Mp4Writer::write_start(&mut *out, &config).map_err(|_| WRITE_ERROR)?;
    let mut track = TrackConfig::from(AacConfig {
        bitrate: kbps * 1000,
        ..Default::default()
    });
    track.timescale = RATE;
    writer.add_track(&track).map_err(|_| WRITE_ERROR)?;
    let mut timestamp = 0;
    let mut drain = |enc: &mut AacEncoder| -> Result<(), String> {
        while let Ok(packet) = enc.next_packet() {
            writer
                .write_sample(
                    1,
                    &Mp4Sample {
                        start_time: timestamp,
                        duration: packet.duration,
                        rendering_offset: 0,
                        is_sync: true,
                        bytes: packet.data.into(),
                    },
                )
                .map_err(|_| WRITE_ERROR)?;
            timestamp += u64::from(packet.duration);
        }
        Ok(())
    };
    blocks(input, stop, |samples| {
        encoder
            .push_pcm(samples, 2, RATE)
            .map_err(|_| ENCODE_ERROR)?;
        drain(&mut encoder)
    })?;
    encoder.finish();
    drain(&mut encoder)?;
    if timestamp == 0 {
        return Err(ENCODE_ERROR.into());
    }
    writer.write_end().map_err(|_| WRITE_ERROR)?;
    // mp4 0.14 writes a zero-length SLConfigDescriptor. ISO/IEC 14496-14
    // requires predefined=2. Correct only our own muxer's final metadata.
    complete_mp4_descriptor(out).map_err(|_| WRITE_ERROR.to_string())
}

fn complete_mp4_descriptor(out: &mut File) -> std::io::Result<()> {
    use std::io::{ErrorKind::InvalidData, Read, SeekFrom};
    out.seek(SeekFrom::Start(24))?;
    let mut header = [0u8; 16];
    out.read_exact(&mut header)?;
    if &header[4..8] != b"mdat" {
        return Err(InvalidData.into());
    }
    let size = u32::from_be_bytes(header[..4].try_into().unwrap());
    let media_size = if size == 1 {
        u64::from_be_bytes(header[8..].try_into().unwrap())
    } else {
        u64::from(size)
    };
    let start = 24u64.checked_add(media_size).ok_or(InvalidData)?;
    // The pinned single-track writer puts esds in the fixed moov prefix,
    // before variable-length sample tables. Require its exact AAC-LC profile
    // and reserved descriptor layout. No media or chunk offsets are moved.
    out.seek(SeekFrom::Start(start))?;
    let mut prefix = [0u8; 512];
    let n = out.metadata()?.len().saturating_sub(start).min(512) as usize;
    out.read_exact(&mut prefix[..n])?;
    if n < 8 || &prefix[4..8] != b"moov" {
        return Err(InvalidData.into());
    }
    let offset = prefix[..n]
        .windows(39)
        .position(|atom| {
            atom.starts_with(b"\x00\x00\x00\x27esds\x00\x00\x00\x00\x03\x19")
                && atom.ends_with(&[5, 2, 0x11, 0x90, 6, 0, 0])
        })
        .ok_or(InvalidData)?;
    out.seek(SeekFrom::Start(start + offset as u64 + 37))?;
    out.write_all(&[1, 2])
}

#[cfg(test)]
mod tests {
    use super::{Format, Path, convert};
    use std::fs;
    fn tone(dir: &Path) -> std::path::PathBuf {
        let p = dir.join("fixture.wav");
        let mut data = b"RIFF".to_vec();
        data.extend(16036u32.to_le_bytes());
        data.extend(b"WAVEfmt ");
        data.extend(16u32.to_le_bytes());
        for n in [1u16, 1] {
            data.extend(n.to_le_bytes());
        }
        for n in [8000u32, 16000] {
            data.extend(n.to_le_bytes());
        }
        for n in [2u16, 16] {
            data.extend(n.to_le_bytes());
        }
        data.extend(b"data");
        data.extend(16000u32.to_le_bytes());
        for n in 0..8000 {
            data.extend(
                ((10000. * (std::f64::consts::TAU * 440. * n as f64 / 8000.).sin()) as i16)
                    .to_le_bytes(),
            );
        }
        fs::write(&p, data).unwrap();
        p
    }
    // Generated with ffmpeg lavfi sine=frequency=440:duration=0.25, stereo 48 kHz libopus.
    #[tokio::test]
    async fn webm_opus_converts_to_mp3_in_process() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("source.webm");
        fs::write(&src, include_bytes!("tone.webm")).unwrap();
        let dst = dir.path().join("converted.mp3");
        convert(&src, &dst, "192k", Format::Mp3).await.unwrap();
        let samples = amp_pcm::decode(&dst).unwrap();
        assert!((22000..30000).contains(&samples.len()));
        assert!(samples.iter().any(|s| s.abs() > 0.03));
    }

    #[tokio::test]
    async fn local_formats_round_trip_a_generated_tone() {
        let dir = tempfile::tempdir().unwrap();
        let src = tone(dir.path());
        let original = fs::read(&src).unwrap();
        for (format, name) in [
            (Format::Mp3, "song.mp3"),
            (Format::M4a, "song.m4a"),
            (Format::Opus, "song.opus"),
            (Format::Flac, "song.flac"),
        ] {
            let dst = dir.path().join(name);
            super::super::convert(Path::new(""), &src, &dst, "256k", format)
                .await
                .unwrap();
            let bytes = fs::read(&dst).unwrap();
            match format {
                Format::Mp3 => assert_eq!(bytes[0], 0xff),
                Format::M4a => assert_eq!(&bytes[4..12], b"ftypM4A "),
                Format::Opus => assert_eq!(&bytes[..4], b"OggS"),
                Format::Flac => {
                    assert_eq!(&bytes[..4], b"fLaC");
                    let decoded = amp_pcm::decode(&dst).unwrap();
                    let input = amp_pcm::decode(&src).unwrap();
                    assert_eq!(decoded.len(), input.len());
                    assert!(
                        decoded
                            .iter()
                            .zip(input)
                            .all(|(a, b)| (a - b).abs() <= 1. / 8_388_608.)
                    );
                }
                Format::Keep => unreachable!(),
            }
            let pcm = amp_pcm::decode(&dst).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(
                (94500..105600).contains(&pcm.len()),
                "{name} decoded {} samples",
                pcm.len()
            );
            let mid = &pcm[24000..72000];
            let level = mid.iter().map(|v| v * v).sum::<f32>() / mid.len() as f32;
            assert!((0.01..0.12).contains(&level), "{name} power {level}");
            let crossings = mid
                .windows(3)
                .step_by(2)
                .filter(|s| s[0] <= 0. && s[2] > 0.)
                .count();
            assert!(
                (215..=225).contains(&crossings),
                "{name} pitch {}",
                crossings * 2
            );
            assert_eq!(fs::read(&src).unwrap(), original);
        }
    }
    #[tokio::test]
    async fn corrupt_input_and_existing_output_never_replace_files() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("bad.wav");
        let dst = dir.path().join("existing.mp3");
        fs::write(&src, b"invalid").unwrap();
        assert!(convert(&src, &dst, "256k", Format::Mp3).await.is_err());
        assert!(!dst.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        fs::write(&dst, b"keep").unwrap();
        assert!(
            convert(&tone(dir.path()), &dst, "256k", Format::Mp3)
                .await
                .is_err()
        );
        assert_eq!(fs::read(&dst).unwrap(), b"keep");
    }
}
