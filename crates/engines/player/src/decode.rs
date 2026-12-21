use std::{fs::File, io::ErrorKind, path::Path};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};
use symphonia::default::{get_codecs, get_probe};

const RATE: u64 = 48_000;
// shortcut: 256 MiB per decoded song, switch to streamed blocks for long recordings.
const MAX_FRAMES: u64 = 256 * 1024 * 1024 / 8;
const INVALID: &str = "Cannot decode this audio file.";

pub fn decode(path: &Path) -> Result<Vec<f32>, String> {
    let file = File::open(path).map_err(|_| "Cannot open this song.")?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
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
        .map_err(|_| INVALID)?
        .format;
    let track = format.default_track().ok_or(INVALID)?;
    let id = track.id;
    let mut decoder = get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|_| "Unsupported audio codec.")?;
    let mut out = Vec::new();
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
        let end = frames + samples.len() as u64 / channels as u64;
        let count = (end * RATE).div_ceil(rate);
        if count > MAX_FRAMES {
            return Err("This song is too long for the player buffer.".into());
        }
        out.try_reserve((count * 2) as usize - out.len())
            .map_err(|_| "Insufficient audio memory.")?;
        for frame in samples.samples().chunks_exact(channels) {
            if frame.iter().any(|v| !v.is_finite()) {
                return Err(INVALID.into());
            }
            let current = [frame[0].clamp(-1., 1.), frame[channels - 1].clamp(-1., 1.)];
            // Keep the fractional phase across packets and interpolate adjacent source frames.
            while out.len() as u64 / 2 * rate <= frames * RATE {
                let delta = frames * RATE - out.len() as u64 / 2 * rate;
                let weight = delta as f32 / RATE as f32;
                for c in 0..2 {
                    out.push(current[c] + weight * (previous[c] - current[c]))
                }
            }
            previous = current;
            frames += 1;
        }
    }
    if frames == 0 {
        return Err(INVALID.into());
    }
    while out.len() as u64 / 2 * rate < frames * RATE {
        out.extend(previous)
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn tone() -> tempfile::NamedTempFile {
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
#[cfg(test)]
mod tests {
    use super::*;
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
