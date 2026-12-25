//! Read Nero chpl atoms and ID3 CHAP frames without buffering audio payloads.
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

type Marks = Vec<(f64, String)>;
pub(super) fn embedded(path: &Path, seconds: f64) -> Marks {
    let Ok(f) = std::fs::File::open(path) else {
        return vec![];
    };
    embedded_file(path, seconds, f)
}

pub(super) fn embedded_file(path: &Path, seconds: f64, mut f: std::fs::File) -> Marks {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut marks = match ext.as_str() {
        "m4a" | "m4b" => {
            let size = f.metadata().map(|m| m.len()).unwrap_or_default();
            mp4(&mut f, size, 0, &mut 4096)
        }
        "mp3" => id3(&mut f).map(|chapters| {
            chapters
                .into_iter()
                .map(|(start, title, _)| (start, title))
                .collect()
        }),
        _ => None,
    }
    .unwrap_or_default();
    marks.retain(|(start, title)| *start < seconds && !title.trim().is_empty());
    marks.sort_by(|a, b| a.0.total_cmp(&b.0));
    marks.dedup_by(|a, b| a.0 == b.0);
    if marks.first().is_some_and(|m| m.0 > 0.) {
        marks.insert(0, (0., "Introduction".into()));
    }
    marks
}
fn bytes<const N: usize>(r: &mut impl Read) -> Option<[u8; N]> {
    let mut buf = [0; N];
    r.read_exact(&mut buf).ok()?;
    Some(buf)
}
fn mp4(f: &mut (impl Read + Seek), limit: u64, depth: u8, budget: &mut usize) -> Option<Marks> {
    while *budget > 0 {
        let start = f.stream_position().ok()?;
        if limit.checked_sub(start)? < 8 {
            return None;
        }
        *budget -= 1;
        let len = u32::from_be_bytes(bytes(f)?);
        let kind = bytes::<4>(f)?;
        let end = match len {
            0 => limit,
            1 => start.checked_add(u64::from_be_bytes(bytes(f)?))?,
            n => start.checked_add(n as u64)?,
        };
        let pos = f.stream_position().ok()?;
        if end > limit || end < pos {
            return None;
        }
        if &kind == b"chpl" {
            let mut payload = f.take(end - pos);
            let version = bytes::<4>(&mut payload)?[0];
            if version == 1 {
                bytes::<4>(&mut payload)?;
            } else if version != 0 {
                return None;
            }
            let count = bytes::<1>(&mut payload)?[0];
            let mut marks = vec![];
            for _ in 0..count {
                let tick = u64::from_be_bytes(bytes(&mut payload)?);
                let len = bytes::<1>(&mut payload)?[0] as usize;
                let mut title = vec![0; len];
                payload.read_exact(&mut title).ok()?;
                marks.push((
                    tick as f64 / 10_000_000.,
                    String::from_utf8_lossy(&title).to_string(),
                ));
            }
            return Some(marks);
        }
        if depth < 2
            && matches!(&kind, b"moov" | b"udta")
            && let Some(m) = mp4(f, end, depth + 1, budget)
        {
            return Some(m);
        }
        if depth == 0 && &kind == b"moov" {
            f.seek(SeekFrom::Start(pos)).ok()?;
            if let Some(m) = super::quicktime::parse(f, end - pos) {
                return Some(m);
            }
        }
        f.seek(SeekFrom::Start(end)).ok()?;
    }
    None
}
fn size(bytes: [u8; 4], syncsafe: bool) -> Option<usize> {
    if !syncsafe {
        return Some(u32::from_be_bytes(bytes) as usize);
    }
    bytes
        .into_iter()
        .try_fold(0, |n, b| (b < 128).then_some(n * 128 + b as usize))
}
fn frame<'a>(data: &mut &'a [u8], sync: bool) -> Option<([u8; 4], &'a [u8])> {
    let name = bytes(data)?;
    let n = size(bytes(data)?, sync)?;
    let flags = bytes::<2>(data)?;
    let (frame, rest) = data.split_at_checked(n)?;
    *data = rest;
    Some((name, if flags[1] == 0 { frame } else { &[] }))
}
type TimedMarks = Vec<(f64, String, Option<f64>)>;
pub(super) fn id3(f: &mut impl Read) -> Option<TimedMarks> {
    let h = bytes::<10>(f)?;
    if &h[..3] != b"ID3" || !matches!(h[3], 3 | 4) || h[5] & 0xc0 != 0 {
        return None;
    }
    let n = size(h[6..].try_into().ok()?, true)?;
    if n > 8 * 1024 * 1024 {
        return None;
    }
    let mut data = vec![0; n];
    f.read_exact(&mut data).ok()?;
    let mut d = &data[..];
    let mut marks = vec![];
    while let Some((name, p)) = frame(&mut d, h[3] == 4) {
        if &name != b"CHAP" {
            continue;
        }
        let mut info = p.get(p.iter().position(|b| *b == 0)? + 1..)?;
        let start = u32::from_be_bytes(bytes(&mut info)?) as f64 / 1000.;
        let end = u32::from_be_bytes(bytes(&mut info)?);
        let end = (end != 0 && end != u32::MAX).then_some(end as f64 / 1000.);
        bytes::<8>(&mut info)?;
        while let Some((key, text)) = frame(&mut info, h[3] == 4) {
            if &key != b"TIT2" || text.is_empty() || text.len() > 4096 {
                continue;
            }
            let title = match text[0] {
                0 => text[1..].iter().map(|b| char::from(*b)).collect::<String>(),
                3 => String::from_utf8_lossy(&text[1..]).into_owned(),
                1 | 2 => {
                    let le = text.starts_with(&[1, 255, 254]);
                    let words = text[1..].as_chunks::<2>().0.iter().map(|w| {
                        if le {
                            u16::from_le_bytes([w[0], w[1]])
                        } else {
                            u16::from_be_bytes([w[0], w[1]])
                        }
                    });
                    char::decode_utf16(words)
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect()
                }
                _ => continue,
            };
            marks.push((
                start,
                title.trim_matches(['\0', '\u{feff}']).to_string(),
                end,
            ));
            break;
        }
        if marks.len() >= 4096 {
            break;
        }
    }
    Some(marks)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn atom(kind: &[u8], data: &[u8]) -> Vec<u8> {
        [&(8 + data.len() as u32).to_be_bytes()[..], kind, data].concat()
    }
    #[test]
    fn reads_three_chapters_and_rejects_truncation() {
        let mut p = vec![1, 0, 0, 0, 0, 0, 0, 0, 3];
        for i in 0..3u64 {
            p.extend((i * 10_000_000).to_be_bytes());
            p.extend([1, b'A' + i as u8]);
        }
        let b = atom(b"moov", &atom(b"udta", &atom(b"chpl", &p)));
        let parse = |data: &[u8]| {
            mp4(
                &mut std::io::Cursor::new(data),
                data.len() as u64,
                0,
                &mut 4096,
            )
        };
        assert_eq!(
            parse(&b).unwrap(),
            vec![(0., "A".into()), (1., "B".into()), (2., "C".into())]
        );
        for i in 0..b.len() {
            assert!(parse(&b[..i]).is_none())
        }
    }
    #[test]
    fn reads_chap_title() {
        let mut buf = b"ID3\x04\0\0\0\0\0\x28CHAP\0\0\0\x1e\0\0c\0\0\0\x03\xe8".to_vec();
        buf.extend([0; 12]);
        buf.extend(b"TIT2\0\0\0\x02\0\0\x03A");
        assert_eq!(id3(&mut &buf[..]).unwrap(), vec![(1., "A".into(), None)]);
    }
}
