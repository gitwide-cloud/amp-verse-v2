//! One atomically published file per song. Fixed-rate Opus keeps packet boundaries
//! deterministic and removes the need to trust packet lengths read from disk.
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAGIC: &[u8; 8] = b"AMPSTEM1";
const RATE: u32 = 48_000;
const FRAME: usize = 960;
const SAMPLES: usize = FRAME * 2;
const HEADER: u64 = 8 + 8 + 32 + 8 + 2 + 1;
const INVALID: &str = "Stem cache entry is missing or invalid.";
static WRITER: Mutex<()> = Mutex::new(());

fn io(_: std::io::Error) -> String {
    "Cannot access the stem cache.".into()
}
fn codec(_: opus::Error) -> String {
    "Opus processing failed.".into()
}
fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{:x}.ampstem", Sha256::digest(id.as_bytes())))
}
fn bytes<const N: usize>(file: &mut impl Read) -> Result<[u8; N], String> {
    let mut out = [0; N];
    file.read_exact(&mut out).map_err(io)?;
    Ok(out)
}

struct Entry {
    path: PathBuf,
    generation: u64,
    len: u64,
}
fn entries(dir: &Path) -> Result<Vec<Entry>, String> {
    let mut list = Vec::new();
    if !dir.try_exists().map_err(io)? {
        return Ok(list);
    }
    if fs::symlink_metadata(dir).map_err(io)?.is_symlink() {
        return Err(INVALID.into());
    }
    for item in fs::read_dir(dir).map_err(io)? {
        let item = item.map_err(io)?;
        let path = item.path();
        if !item.file_type().map_err(io)?.is_file()
            || path.extension().is_none_or(|e| e != "ampstem")
            || !path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let mut f = fs::File::open(&path).map_err(io)?;
        // Damaged cache files still count against the cap and are evicted first.
        let generation = if bytes::<8>(&mut f).is_ok_and(|b| &b == MAGIC) {
            bytes(&mut f).map(u64::from_le_bytes).unwrap_or(0)
        } else {
            0
        };
        list.push(Entry {
            path,
            generation,
            len: f.metadata().map_err(io)?.len(),
        });
    }
    Ok(list)
}

pub(super) fn size(dir: &Path) -> Result<u64, String> {
    let _guard = WRITER.lock().map_err(|_| INVALID)?;
    Ok(entries(dir)?.iter().map(|e| e.len).sum())
}

fn trim(mut list: Vec<Entry>, cap: u64) -> Result<u64, String> {
    let mut total: u64 = list.iter().map(|e| e.len).sum();
    list.sort_by_key(|e| e.generation);
    for entry in list {
        if total <= cap && cap != 0 {
            break;
        }
        fs::remove_file(entry.path).map_err(io)?;
        total -= entry.len;
    }
    Ok(total)
}
pub(super) fn enforce(dir: &Path, cap: u64) -> Result<u64, String> {
    let _guard = WRITER.lock().map_err(|_| INVALID)?;
    trim(entries(dir)?, cap)
}

fn packet_size(kbps: u8) -> Result<usize, String> {
    match kbps {
        48 | 96 | 128 => Ok(kbps as usize * 1000 / 8 / 50),
        _ => Err(INVALID.into()),
    }
}
fn length(samples: usize, skip: usize, kbps: u8) -> Result<u64, String> {
    let frames = (samples + skip).div_ceil(SAMPLES);
    let streams = if kbps == 128 { 2 } else { 1 };
    Ok(HEADER + (frames * streams * packet_size(kbps)?) as u64)
}
fn encoder(kbps: u8) -> Result<Encoder, String> {
    let mut enc = Encoder::new(RATE, Channels::Stereo, Application::Audio).map_err(codec)?;
    enc.set_bitrate(Bitrate::Bits(i32::from(kbps) * 1000))
        .map_err(codec)?;
    enc.set_vbr(false).map_err(codec)?;
    Ok(enc)
}

pub(super) fn store(
    dir: &Path,
    id: &str,
    hash: &str,
    pcm: &[f32],
    vocals: &[f32],
    quality: &str,
    cap: u64,
) -> Result<(), String> {
    if id.is_empty()
        || hash.is_empty()
        || pcm.is_empty()
        || !pcm.len().is_multiple_of(2)
        || pcm.len() != vocals.len()
        || pcm.iter().chain(vocals).any(|v| !v.is_finite())
    {
        return Err(INVALID.into());
    }
    let kbps = match quality {
        "compact" => 48,
        "standard" => 96,
        "high" => 128,
        _ => return Err(INVALID.into()),
    };
    let mut voice = encoder(kbps)?;
    let skip = voice.get_lookahead().map_err(codec)? as usize * 2;
    let required = length(pcm.len(), skip, kbps)?;
    if required > cap {
        return Err("This song exceeds the stem cache limit.".into());
    }
    let mut music = if kbps == 128 {
        Some(encoder(kbps)?)
    } else {
        None
    };
    let packet_len = packet_size(kbps)?;
    let _guard = WRITER.lock().map_err(|_| INVALID)?;
    fs::create_dir_all(dir).map_err(io)?;
    let mut list = entries(dir)?;
    let generation = list
        .iter()
        .map(|e| e.generation)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(INVALID)?;
    let target = path(dir, id);
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
    {
        let mut out = BufWriter::new(&mut temp);
        out.write_all(MAGIC).map_err(io)?;
        out.write_all(&generation.to_le_bytes()).map_err(io)?;
        out.write_all(&Sha256::digest(hash.as_bytes()))
            .map_err(io)?;
        out.write_all(&(pcm.len() as u64).to_le_bytes())
            .map_err(io)?;
        out.write_all(&(skip as u16).to_le_bytes()).map_err(io)?;
        out.write_all(&[kbps]).map_err(io)?;
        let mut packet = [0; 320];
        for start in (0..pcm.len() + skip).step_by(SAMPLES) {
            let n = pcm.len().saturating_sub(start).min(SAMPLES);
            let mut input = [0.; SAMPLES];
            if n != 0 {
                input[..n].copy_from_slice(&vocals[start..start + n]);
            }
            let used = voice
                .encode_float(&input, &mut packet[..packet_len])
                .map_err(codec)?;
            if used != packet_len {
                return Err(INVALID.into());
            }
            out.write_all(&packet[..used]).map_err(io)?;
            if let Some(enc) = music.as_mut() {
                for i in 0..n {
                    input[i] = pcm[start + i] - input[i];
                }
                let used = enc
                    .encode_float(&input, &mut packet[..packet_len])
                    .map_err(codec)?;
                if used != packet_len {
                    return Err(INVALID.into());
                }
                out.write_all(&packet[..used]).map_err(io)?;
            }
        }
        out.flush().map_err(io)?;
    }
    temp.as_file().sync_all().map_err(io)?;
    list.retain(|e| e.path != target);
    temp.persist(&target).map_err(|e| io(e.error))?;
    trim(list, cap - required)?;
    Ok(())
}

pub(super) fn load(
    dir: &Path,
    id: &str,
    hash: &str,
    pcm: &[f32],
) -> Result<(Vec<f32>, Vec<f32>), String> {
    let target = path(dir, id);
    if !fs::symlink_metadata(&target).map_err(io)?.is_file() {
        return Err(INVALID.into());
    }
    let mut file = BufReader::new(fs::File::open(target).map_err(io)?);
    if &bytes::<8>(&mut file)? != MAGIC {
        return Err(INVALID.into());
    }
    let _generation = bytes::<8>(&mut file)?;
    if bytes::<32>(&mut file)?[..] != Sha256::digest(hash.as_bytes())[..]
        || u64::from_le_bytes(bytes(&mut file)?) != pcm.len() as u64
    {
        return Err(INVALID.into());
    }
    let skip = u16::from_le_bytes(bytes(&mut file)?) as usize;
    let [kbps] = bytes(&mut file)?;
    if skip > SAMPLES
        || !skip.is_multiple_of(2)
        || file.get_ref().metadata().map_err(io)?.len() != length(pcm.len(), skip, kbps)?
    {
        return Err(INVALID.into());
    }
    let packet_len = packet_size(kbps)?;
    let mut voice = Decoder::new(RATE, Channels::Stereo).map_err(codec)?;
    let mut music = if kbps == 128 {
        Some(Decoder::new(RATE, Channels::Stereo).map_err(codec)?)
    } else {
        None
    };
    let mut vocals = Vec::with_capacity(pcm.len());
    let mut backing = Vec::with_capacity(pcm.len());
    let mut packet = [0; 320];
    let mut decode = |decoder: &mut Decoder, frame: &mut [f32]| -> Result<(), String> {
        file.read_exact(&mut packet[..packet_len]).map_err(io)?;
        if decoder
            .decode_float(&packet[..packet_len], frame, false)
            .map_err(codec)?
            != FRAME
        {
            return Err(INVALID.into());
        }
        Ok(())
    };
    for start in (0..pcm.len() + skip).step_by(SAMPLES) {
        let mut a = [0.; SAMPLES];
        let mut b = [0.; SAMPLES];
        decode(&mut voice, &mut a)?;
        if let Some(dec) = music.as_mut() {
            decode(dec, &mut b)?;
        }
        for i in skip.saturating_sub(start)..SAMPLES.min(pcm.len() + skip - start) {
            let sample = pcm[start + i - skip];
            // Project both lossy estimates back onto the original stereo mix.
            let v = if kbps == 128 {
                a[i] + (sample - a[i] - b[i]) * 0.5
            } else {
                a[i]
            };
            vocals.push(v);
            backing.push(sample - v);
        }
    }
    Ok((vocals, backing))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tones() -> (Vec<f32>, Vec<f32>) {
        let mut pcm = Vec::new();
        let mut vocals = Vec::new();
        for i in 0..24_011 {
            let t = std::f32::consts::TAU * i as f32 / RATE as f32;
            let v = 0.35 * (330. * t).sin();
            let b = 0.2 * (110. * t).sin();
            pcm.extend([v + b, v - b]);
            vocals.extend([v, v]);
        }
        (pcm, vocals)
    }

    #[test]
    fn reconstructs_and_preserves_alignment_for_all_qualities() {
        let d = tempfile::tempdir().unwrap();
        let (pcm, vocals) = tones();
        let mut previous = 0;
        for quality in ["compact", "standard", "high"] {
            store(d.path(), "song", "hash", &pcm, &vocals, quality, u64::MAX).unwrap();
            let bytes = size(d.path()).unwrap();
            assert!(bytes > previous);
            previous = bytes;
            assert!(load(d.path(), "song", "other", &pcm).is_err());
            let (a, b) = load(d.path(), "song", "hash", &pcm).unwrap();
            assert_eq!((a.len(), b.len()), (pcm.len(), pcm.len()));
            let mut noise = 0.;
            let mut power = 0.;
            let mut overlap = 0.;
            let mut voice_power = 0.;
            let mut estimated_power = 0.;
            for i in 0..pcm.len() {
                noise += (a[i] + b[i] - pcm[i]).powi(2);
                power += pcm[i] * pcm[i];
                overlap += a[i] * vocals[i];
                voice_power += vocals[i] * vocals[i];
                estimated_power += a[i] * a[i];
            }
            assert!(noise / power < 1e-6);
            assert!(overlap / (voice_power * estimated_power).sqrt() > 0.9);
        }
    }

    #[test]
    fn oldest_first_across_reopens_and_no_unrelated_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (pcm, vocals) = tones();
        fs::write(dir.join("keep.ampstem"), b"unrelated").unwrap();
        let save = |id, cap| store(dir, id, "hash", &pcm, &vocals, "compact", cap);
        save("first", u64::MAX).unwrap();
        let one = size(dir).unwrap();
        save("second", 2 * one).unwrap();
        load(dir, "first", "hash", &pcm).unwrap();
        save("third", 2 * one).unwrap();
        assert_eq!(size(dir).unwrap(), 2 * one);
        assert!(!path(dir, "first").exists());
        assert_eq!(enforce(dir, one).unwrap(), one);
        assert!(!path(dir, "second").exists());
        assert!(save("third", one - 1).is_err());
        load(dir, "third", "hash", &pcm).unwrap();
        assert_eq!(enforce(dir, 0).unwrap(), 0);
        assert_eq!(fs::read(dir.join("keep.ampstem")).unwrap(), b"unrelated");
    }
}
