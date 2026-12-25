//! Local narration on desktop and server. No user-supplied executable or voice paths.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

use sha2::{Digest, Sha256};
use std::io::Write;

const VOICE: &str = "af_heart";
pub(crate) const OPTIONAL: &str = "am_michael";
const STYLE_BYTES: usize = 510 * 256 * 4;
const PIN: &str = "1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1";

fn validate(bytes: &[u8], hash: &str) -> Result<(), ApiError> {
    if bytes.len() != STYLE_BYTES || format!("{:x}", Sha256::digest(bytes)) != hash {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "Choose the original Kokoro am_michael.bin voice file.",
        ));
    }
    Ok(())
}

fn load(dir: &Path, hash: &str) -> Result<Vec<u8>, ApiError> {
    let path = dir.join("am_michael.bin");
    let m = path.symlink_metadata().map_err(|_| failed())?;
    if !m.is_file() || m.len() != STYLE_BYTES as u64 {
        return Err(bad());
    }
    let mut bytes = Vec::with_capacity(STYLE_BYTES);
    fs::File::open(path)
        .and_then(|f| f.take(STYLE_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| failed())?;
    validate(&bytes, hash)?;
    Ok(bytes)
}
pub(crate) fn optional_data(dir: &Path) -> Result<Vec<u8>, ApiError> {
    load(dir, PIN)
}

fn save(dir: &Path, p: InstallVoice, hash: &str) -> Result<(), ApiError> {
    if p.voice != OPTIONAL || p.data.len() != STYLE_BYTES.div_ceil(3) * 4 {
        return Err(bad());
    }
    let bytes = STANDARD.decode(p.data).map_err(|_| bad())?;
    validate(&bytes, hash)?;
    let mut stage = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
    stage
        .write_all(&bytes)
        .and_then(|_| stage.as_file().sync_all())
        .map_err(|_| failed())?;
    stage
        .persist(dir.join("am_michael.bin"))
        .map_err(|_| failed())?;
    Ok(())
}
pub(crate) fn install(dir: &Path, p: InstallVoice) -> Result<Value, ApiError> {
    if !installed(dir, VOICE) {
        return Err(ApiError::new(
            ErrorCode::NotInstalled,
            "Reinstall Lab to restore the packaged voice runtime.",
        ));
    }
    save(dir, p, PIN)?;
    Ok(list(dir))
}
fn ready(dir: &Path) -> bool {
    [
        format!("amp-narrator{}", std::env::consts::EXE_SUFFIX),
        "kokoro.onnx".into(),
        "af_heart.bin".into(),
        "lexicon.json".into(),
        format!(
            "{}onnxruntime{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        ),
    ]
    .iter()
    .all(|name| {
        dir.join(name).symlink_metadata().is_ok_and(|m| {
            m.is_file() && m.len() > 0 && (name != "af_heart.bin" || m.len() == STYLE_BYTES as u64)
        })
    })
}
pub fn installed(dir: &Path, id: &str) -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.parent().is_some_and(ready))
        && (id == VOICE || (id == OPTIONAL && optional_data(dir).is_ok()))
}
pub fn list(dir: &Path) -> Value {
    let runtime = installed(dir, VOICE);
    json!([
        {"id":VOICE,"name":"Heart","language":"en-US","gender":"female","size_mb":1,"installed":runtime,"local_import":false},
        {"id":OPTIONAL,"name":"Michael","language":"en-US","gender":"male","size_mb":1,"installed":runtime && optional_data(dir).is_ok(),"local_import":runtime,"size_bytes":STYLE_BYTES}
    ])
}

// One packet per Ogg page. Include a terminal zero lace for exact multiples of 255.
fn page(out: &mut Vec<u8>, sequence: u32, flags: u8, granule: u64, body: &[u8]) {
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

fn encode(mut samples: Vec<i16>) -> Result<Vec<u8>, ApiError> {
    if samples.is_empty() {
        return Err(bad());
    }
    let mut encoder = opus::Encoder::new(24_000, opus::Channels::Mono, opus::Application::Audio)
        .map_err(|_| failed())?;
    let delay = encoder.get_lookahead().map_err(|_| failed())? as usize;
    let mut output = Vec::new();
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend(((delay * 2) as u16).to_le_bytes());
    head.extend(24_000u32.to_le_bytes());
    head.extend([0; 3]);
    page(&mut output, 0, 2, 0, &head);
    page(&mut output, 1, 0, 0, b"OpusTags\x03\0\0\0AMP\0\0\0\0");
    // Opus granules are always measured at 48 kHz, even with a 24 kHz source.
    let end = samples.len() + delay;
    let packets = end.div_ceil(480);
    samples.resize(packets * 480, 0);
    let mut buf = [0; 1500];
    for (i, frame) in samples.as_chunks::<480>().0.iter().enumerate() {
        let n = encoder.encode(frame, &mut buf).map_err(|_| failed())?;
        let last = i + 1 == packets;
        page(
            &mut output,
            i as u32 + 2,
            if last { 4 } else { 0 },
            (2 * ((i + 1) * 480).min(end)) as u64,
            &buf[..n],
        );
    }
    Ok(output)
}

pub fn preview(render: &audiobook::Render) -> Result<Value, ApiError> {
    let mut bytes = vec![0; render.frames.min(audiobook::RATE * 10) as usize * 2];
    fs::File::open(&render.pcm)
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| failed())?;
    let data = encode(
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(i16::from_le_bytes)
            .collect(),
    )?;
    Ok(json!({"audio":format!("data:audio/ogg;base64,{}",STANDARD.encode(data))}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_missing_or_unknown_is_not_installed() {
        let temp = tempfile::tempdir().unwrap();
        assert!(!ready(temp.path()));
        assert!(!installed(temp.path(), "../af_heart"));
        let rows = list(temp.path());
        assert_eq!(rows[0]["id"], VOICE);
        assert_eq!(rows[1]["installed"], false);
        assert_eq!(rows[1]["size_bytes"], STYLE_BYTES);
    }

    #[test]
    fn voice_import_is_private_to_the_host() {
        let package: Value =
            serde_json::from_str(include_str!("../../../../addons/lab/addon.json")).unwrap();
        let install = package["exports"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "install_voice")
            .unwrap();
        assert_eq!(install["callers"], json!([]));
    }

    #[test]
    fn imports_only_pinned_styles_and_rechecks_before_use() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![1u8; STYLE_BYTES];
        let hash = format!("{:x}", Sha256::digest(&data));
        let payload = || InstallVoice {
            voice: OPTIONAL.into(),
            data: STANDARD.encode(&data),
        };
        assert!(
            parse::<InstallVoice>(json!({"voice":OPTIONAL,"path":"test.bin","data":""})).is_err()
        );
        assert!(save(dir.path(), payload(), PIN).is_err());
        let mut bad = payload();
        bad.voice = "../test".into();
        assert!(save(dir.path(), bad, &hash).is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        save(dir.path(), payload(), &hash).unwrap();
        assert!(save(dir.path(), payload(), PIN).is_err());
        assert_eq!(load(dir.path(), &hash).unwrap(), data);
        fs::write(dir.path().join("am_michael.bin"), vec![2; STYLE_BYTES]).unwrap();
        assert!(load(dir.path(), &hash).is_err());
    }
    #[test]
    fn preview_decodes_and_crops_to_ten_seconds() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let samples = (0..264000)
            .flat_map(|i| (((i as f32 * 0.12).sin() * 10000.) as i16).to_le_bytes())
            .collect::<Vec<_>>();
        fs::write(file.path(), samples).unwrap();
        let r = audiobook::Render {
            pcm: file.into_temp_path(),
            frames: 264000,
            chapters: vec![],
            text: vec![],
        };
        let v = preview(&r).unwrap();
        let ogg = STANDARD
            .decode(
                v["audio"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("data:audio/ogg;base64,")
                    .unwrap(),
            )
            .unwrap();
        let mut decoder = opus::Decoder::new(24000, opus::Channels::Mono).unwrap();
        let mut rest = &ogg[..];
        let mut seq = 0;
        let mut skip = 0;
        let mut audible = false;
        while !rest.is_empty() {
            assert_eq!(&rest[..4], b"OggS");
            let start = 27 + rest[26] as usize;
            let len: usize = rest[27..start].iter().map(|v| *v as usize).sum();
            let packet = &rest[start..start + len];
            if seq == 0 {
                assert!(packet.starts_with(b"OpusHead"));
                skip = u16::from_le_bytes(packet[10..12].try_into().unwrap()) as u64;
            } else if seq > 1 {
                let mut frame = [0; 480];
                assert_eq!(decoder.decode(packet, &mut frame, false).unwrap(), 480);
                audible |= frame.iter().any(|s| s.unsigned_abs() > 1000);
            }
            if rest.len() == start + len {
                assert_eq!(rest[5], 4);
                assert_eq!(
                    u64::from_le_bytes(rest[6..14].try_into().unwrap()) - skip,
                    480_000
                );
            }
            seq += 1;
            rest = &rest[start + len..];
        }
        assert!(audible);
    }
}
