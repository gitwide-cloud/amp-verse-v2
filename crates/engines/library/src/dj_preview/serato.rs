//! Only exact library matches can trigger a metadata read. Never open a path from a crate.
use super::*;
use std::{fs, io::Read};
pub(super) struct Serato;
fn invalid() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Choose a readable Serato database or crate export.",
    )
}
fn take<'a>(data: &mut &'a [u8], len: usize) -> R<&'a [u8]> {
    let (p, rest) = data.split_at_checked(len).ok_or_else(invalid)?;
    *data = rest;
    Ok(p)
}
fn uint(data: &[u8]) -> R<u32> {
    Ok(u32::from_be_bytes(
        data.get(..4)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?,
    ))
}
fn tlv<'a>(data: &mut &'a [u8]) -> R<(&'a [u8], &'a [u8])> {
    let header = take(data, 8)?;
    Ok((&header[..4], take(data, uint(&header[4..])? as usize)?))
}
fn text(bytes: &[u8]) -> R<String> {
    if bytes.len() > 8192 || !bytes.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let words = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_be_bytes)
        .collect::<Vec<_>>();
    String::from_utf16(&words)
        .map(|v| v.trim_end_matches('\0').to_owned())
        .map_err(|_| invalid())
}
fn load(file: &Path, budget: &mut u64, out: &mut Export, crate_file: bool) -> R<()> {
    let m = plain(file)?;
    if !m.is_file() || m.len() > *budget {
        return Err(invalid());
    }
    let mut bytes = vec![];
    fs::File::open(file)
        .map_err(|_| invalid())?
        .take(*budget + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    *budget = budget.checked_sub(bytes.len() as u64).ok_or_else(invalid)?;
    let mut data = bytes.as_slice();
    let mut list = List {
        name: file
            .file_stem()
            .ok_or_else(invalid)?
            .to_string_lossy()
            .replace("%%", " / "),
        paths: vec![],
        note: None,
    };
    let volume = file.ancestors().last().ok_or_else(invalid)?;
    while !data.is_empty() {
        let (tag, mut row) = tlv(&mut data)?;
        if tag != b"otrk" {
            continue;
        }
        let mut t = Track::default();
        while !row.is_empty() {
            let (field, value) = tlv(&mut row)?;
            match field {
                b"ptrk" | b"pfil" => {
                    let raw = text(value)?.replace('\\', "/");
                    if raw.is_empty()
                        || raw.chars().any(char::is_control)
                        || raw.split('/').any(|s| s == "..")
                    {
                        continue;
                    }
                    t.path = if raw.starts_with('/') || raw.as_bytes().get(1) == Some(&b':') {
                        raw
                    } else {
                        volume.join(raw).to_string_lossy().to_string()
                    };
                }
                b"tsng" => t.title = text(value)?,
                b"tart" => t.artist = text(value)?,
                b"tkey" => t.key = Some(text(value)?),
                b"tbpm" => {
                    t.bpm = text(value)?
                        .parse::<f64>()
                        .ok()
                        .filter(|n| n.is_finite() && *n > 0.)
                }
                _ => (),
            }
        }
        if t.path.is_empty() {
            continue;
        }
        let key = normalized(&t.path);
        if crate_file {
            list.paths.push(key.clone())
        }
        out.tracks.entry(key).or_insert(t);
        if out.tracks.len() > 250000 || list.paths.len() > 500000 {
            return Err(invalid());
        }
    }
    if crate_file {
        out.crates.push(list)
    }
    Ok(())
}
fn cstr<'a>(input: &mut &'a [u8]) -> R<&'a [u8]> {
    let n = input.iter().position(|b| *b == 0).ok_or_else(invalid)?;
    let all = take(input, n + 1)?;
    Ok(&all[..n])
}
fn rgb(buf: &[u8]) -> String {
    format!("#{:02X}{:02X}{:02X}", buf[0], buf[1], buf[2])
}
fn markers(data: &[u8], t: &mut Track) -> R<()> {
    let content = data.strip_prefix(&[1, 1]).ok_or_else(invalid)?;
    let mut encoded = content
        .iter()
        .copied()
        .take_while(|c| *c != 0)
        .filter(|c| !c.is_ascii_whitespace())
        .collect::<Vec<_>>();
    if encoded.len() % 4 == 1 {
        encoded.pop();
    }
    while !encoded.len().is_multiple_of(4) {
        encoded.push(b'=')
    }
    let decoded = STANDARD.decode(encoded).map_err(|_| invalid())?;
    let mut entries = decoded.strip_prefix(&[1, 1]).ok_or_else(invalid)?;
    while !entries.is_empty() && entries[0] != 0 {
        let name = cstr(&mut entries)?;
        let n = uint(take(&mut entries, 4)?)? as usize;
        let payload = take(&mut entries, n)?;
        let (kind, off, label) = match name {
            b"CUE" if n >= 13 => ("hot", 7, 12),
            b"LOOP" if n >= 21 => ("loop", 15, 20),
            b"BPMLOCK" if n == 1 => {
                t.locked = Some(payload[0] != 0);
                continue;
            }
            b"COLOR" if n == 4 => {
                t.color = Some(rgb(&payload[1..]));
                continue;
            }
            _ => continue,
        };
        if payload[1] >= 8 || t.cues.len() >= 16 {
            continue;
        }
        let start = uint(&payload[2..])?;
        let length = if kind == "loop" {
            Some(
                f64::from(
                    uint(&payload[6..])?
                        .checked_sub(start)
                        .ok_or_else(invalid)?,
                ) / 1000.,
            )
        } else {
            None
        };
        let label = std::str::from_utf8(cstr(&mut &payload[label..])?).map_err(|_| invalid())?;
        t.cues.push(json!({"slot":payload[1]+1,"position":f64::from(start)/1000.,"length":length,"kind":kind,"name":label,"color":rgb(&payload[off..]),"set_by":"import:serato"}));
    }
    Ok(())
}
fn geob(mut data: &[u8], t: &mut Track) -> R<()> {
    if !matches!(take(&mut data, 1)?[0], 0 | 3) {
        return Ok(());
    }
    cstr(&mut data)?;
    cstr(&mut data)?;
    match cstr(&mut data)? {
        b"Serato Markers2" => markers(data, t)?,
        b"Serato BeatGrid" => {
            let head = take(&mut data, 6)?;
            let count = uint(&head[2..])?;
            if count > 65536 {
                return Err(invalid());
            }
            for i in 0..count {
                let bytes = take(&mut data, 8)?;
                let sec = f32::from_bits(uint(bytes)?);
                if sec.is_finite() && sec >= 0. {
                    t.grids.push(f64::from(sec))
                }
                if i + 1 == count {
                    let bpm = f32::from_bits(uint(&bytes[4..])?);
                    if bpm.is_finite() && bpm > 0. {
                        t.bpm = Some(f64::from(bpm))
                    }
                }
            }
        }
        b"Serato Autotags" => {
            take(&mut data, 2)?;
            t.bpm = std::str::from_utf8(cstr(&mut data)?)
                .ok()
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite() && *n > 0.)
                .or(t.bpm)
        }
        _ => (),
    }
    Ok(())
}
fn syncsafe(data: &[u8]) -> R<usize> {
    if data.len() != 4 || data.iter().any(|b| *b >= 128) {
        return Err(invalid());
    }
    Ok(data.iter().fold(0, |acc, b| acc << 7 | usize::from(*b)))
}
fn mp3(path: &Path, t: &mut Track) -> R<()> {
    if !plain(path)?.is_file() {
        return Err(invalid());
    }
    let mut file = fs::File::open(path).map_err(|_| missing())?;
    let mut head = [0; 10];
    file.read_exact(&mut head).map_err(|_| invalid())?;
    if &head[..3] != b"ID3" {
        return Ok(());
    }
    if !matches!(head[3], 3 | 4) || head[5] & 0xc0 != 0 {
        return Err(invalid());
    }
    let len = syncsafe(&head[6..])?;
    if len > 16 * 1024 * 1024 {
        return Err(invalid());
    }
    let mut buf = vec![0; len];
    file.read_exact(&mut buf).map_err(|_| invalid())?;
    let mut data = buf.as_slice();
    while !data.is_empty() && data[0] != 0 {
        let hdr = take(&mut data, 10)?;
        let size = if head[3] == 4 {
            syncsafe(&hdr[4..8])?
        } else {
            uint(&hdr[4..8])? as usize
        };
        let body = take(&mut data, size)?;
        if &hdr[..4] == b"GEOB" && hdr[9] == 0 {
            geob(body, t)?
        }
    }
    Ok(())
}
impl DjSource for Serato {
    fn app(&self) -> &'static str {
        "serato"
    }
    fn name(&self) -> &'static str {
        "Serato DJ"
    }
    fn detect(&self) -> Option<PathBuf> {
        dirs::audio_dir()
            .or_else(|| dirs::home_dir().map(|d| d.join("Music")))
            .map(|p| p.join("_Serato_"))
    }
    fn inspect(&self, t: &mut Track, path: &Path) -> R<()> {
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
        {
            mp3(path, t)?
        }
        Ok(())
    }
    fn scan(&self, root: &Path) -> R<Export> {
        if !plain(root)?.is_dir() {
            return Err(invalid());
        }
        let mut budget = 128 * 1024 * 1024;
        let mut out = Export::default();
        let db = root.join("database V2");
        let found = db.try_exists().map_err(|_| invalid())?;
        if found {
            load(&db, &mut budget, &mut out, false)?
        }
        let crates = root.join("Subcrates");
        if crates.try_exists().map_err(|_| invalid())? && plain(&crates)?.is_dir() {
            let mut files = Vec::new();
            for entry in fs::read_dir(crates).map_err(|_| invalid())? {
                let path = entry.map_err(|_| invalid())?.path();
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("crate"))
                {
                    if files.len() >= 4096 {
                        return Err(invalid());
                    }
                    files.push(path);
                }
            }
            files.sort_unstable();
            for path in files {
                load(&path, &mut budget, &mut out, true)?
            }
        }
        if !found && out.crates.is_empty() {
            return Err(missing());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tlv(tag: &[u8], payload: &[u8]) -> Vec<u8> {
        [tag, &(payload.len() as u32).to_be_bytes(), payload].concat()
    }
    fn id3_frame(label: &[u8], payload: &[u8]) -> Vec<u8> {
        let body = [
            b"\0application/octet-stream\0\0".as_slice(),
            label,
            &[0],
            payload,
        ]
        .concat();
        [
            b"GEOB".as_slice(),
            &(body.len() as u32).to_be_bytes(),
            &[0, 0],
            &body,
        ]
        .concat()
    }
    #[test]
    fn dj_preview_serato_synthetic_mp3() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap();
        let crates = dir.join("Subcrates");
        fs::create_dir(&crates).unwrap();
        let mp3 = dir.join("Song.mp3");
        let path = mp3
            .to_string_lossy()
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<u8>>();
        let source = tlv(b"otrk", &tlv(b"ptrk", &path));
        let file = crates.join("Club%%House.crate");
        fs::write(&file, &source).unwrap();
        fs::write(dir.join("database V2"), tlv(b"otrk", &tlv(b"pfil", &path))).unwrap();
        let cue = [
            b"\0\x07".as_slice(),
            &1234u32.to_be_bytes(),
            &[0, 0x10, 0xab, 0xe0, 0, 0],
            b"Hook\0",
        ]
        .concat();
        let region = [
            &[0, 2][..],
            &1234u32.to_be_bytes(),
            &1734u32.to_be_bytes(),
            &[255, 255, 255, 255, 0, 12, 34, 56, 0, 0],
            b"Repeat\0",
        ]
        .concat();
        let markers = [
            &[1, 1][..],
            &tlv(b"CUE\0", &cue),
            &tlv(b"LOOP\0", &region),
            &tlv(b"BPMLOCK\0", &[1]),
            &tlv(b"COLOR\0", &[0, 255, 0, 0]),
            &[0],
        ]
        .concat();
        let body = [&[1, 1][..], STANDARD.encode(markers).as_bytes(), &[0, 0]].concat();
        let beats = [
            &[1, 0, 0, 0, 0, 1][..],
            &0.25f32.to_be_bytes(),
            &128f32.to_be_bytes(),
            &[0],
        ]
        .concat();
        let frames = [
            id3_frame(b"Serato Markers2", &body),
            id3_frame(b"Serato BeatGrid", &beats),
        ]
        .concat();
        let n = frames.len();
        let mut bytes = [
            b"ID3\x03\0\0\0\0".as_slice(),
            &[(n >> 7) as u8, (n & 127) as u8],
            &frames,
        ]
        .concat();
        for _ in 0..3 {
            bytes.extend([0xff, 0xfb, 0x90, 0]);
            bytes.extend([0; 413])
        }
        fs::write(&mp3, &bytes).unwrap();
        let export = Serato.scan(&dir).unwrap();
        let report = plan(
            export,
            vec![Song {
                path: mp3.clone(),
                id: "one".into(),
                audio: None,
                hash: None,
                stamp: Value::Null,
                has_cues: false,
            }],
            &Serato,
        );
        assert_eq!(report["matched"], 1);
        apply::assert_roundtrip(&report["_rows"][0]);
        assert_eq!(report["crates"][0]["name"], "Club / House");
        assert_eq!(report["crates"][0]["matched"], 1);
        let t = &report["examples"][0];
        assert_eq!(t["cues"][0]["slot"], 8);
        assert_eq!(t["cues"][0]["name"], "Hook");
        assert_eq!(t["cues"][0]["position"], 1.234);
        assert_eq!(t["cues"][0]["color"], "#10ABE0");
        assert_eq!(t["cues"][1]["length"], 0.5);
        assert_eq!(t["bpm"], 128.);
        assert_eq!(t["grids"][0], 0.25);
        assert_eq!(t["bpm_locked"], true);
        assert_eq!(t["color"], "#FF0000");
        assert_eq!(fs::read(mp3).unwrap(), bytes);
        assert_eq!(fs::read(&file).unwrap(), source);
        fs::write(&file, b"otrk\xff\xff\xff\xff").unwrap();
        assert!(Serato.scan(&dir).is_err());
    }
}
