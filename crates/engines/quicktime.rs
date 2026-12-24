//! QuickTime chapter tracks referenced by a track's tref/chap box.
use std::io::{Read, Seek, SeekFrom};
type Marks = Vec<(f64, String)>;

fn word(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn atoms(mut b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let tag = b.get(4..8)?.try_into().ok()?;
        let (size, start) = match word(b, 0)? {
            0 => (b.len(), 8),
            1 => (
                usize::try_from(u64::from_be_bytes(b.get(8..16)?.try_into().ok()?)).ok()?,
                16,
            ),
            n => (n as usize, 8),
        };
        let data = b.get(start..size)?;
        b = &b[size..];
        Some((tag, data))
    })
    .take(4096)
}
fn field<'a>(b: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    atoms(b).find_map(|(k, v)| (&k == name).then_some(v))
}
fn timed_field(b: &[u8]) -> Option<u32> {
    word(
        b,
        match *b.first()? {
            0 => 12,
            1 => 20,
            _ => return None,
        },
    )
}
pub(super) fn parse(f: &mut (impl Read + Seek), len: u64) -> Option<Marks> {
    if len > 16 * 1024 * 1024 {
        return None;
    }
    let mut movie = vec![0; len as usize];
    f.read_exact(&mut movie).ok()?;
    let tracks = atoms(&movie)
        .filter_map(|(k, v)| (&k == b"trak").then_some(v))
        .take(128)
        .collect::<Vec<_>>();
    let id = tracks
        .iter()
        .find_map(|t| word(field(field(t, b"tref")?, b"chap")?, 0))?;
    let track = tracks
        .iter()
        .find(|t| field(t, b"tkhd").and_then(timed_field) == Some(id))?;
    let media = field(track, b"mdia")?;
    let scale = timed_field(field(media, b"mdhd")?)?;
    if scale == 0 {
        return None;
    }
    let table = field(field(media, b"minf")?, b"stbl")?;
    let desc = field(table, b"stsd")?;
    if !matches!(desc.get(12..16)?, b"text" | b"tx3g") {
        return None;
    }
    samples(f, table, scale)
}
fn samples(f: &mut (impl Read + Seek), table: &[u8], scale: u32) -> Option<Marks> {
    let sizes = field(table, b"stsz")?;
    let size = word(sizes, 4)?;
    let count = word(sizes, 8)? as usize;
    if !(1..=4096).contains(&count) {
        return None;
    }
    let times = field(table, b"stts")?;
    let mut durations = vec![];
    for i in 0..word(times, 4)?.min(4096) as usize {
        let n = word(times, 8 + i * 8)? as usize;
        if n > count - durations.len() {
            return None;
        }
        durations.extend(std::iter::repeat_n(word(times, 12 + i * 8)?, n));
    }
    if durations.len() != count {
        return None;
    }
    let map = field(table, b"stsc")?;
    let entries = word(map, 4)? as usize;
    if !(1..=count).contains(&entries) || word(map, 8)? != 1 {
        return None;
    }
    let short = field(table, b"stco");
    let offsets = short.or_else(|| field(table, b"co64"))?;
    let mut marks = vec![];
    let mut ticks = 0u64;
    let mut entry = 0;
    for chunk in 0..word(offsets, 4)?.min(count as u32) as usize {
        if entry + 1 < entries && word(map, 8 + (entry + 1) * 12)? as usize == chunk + 1 {
            entry += 1
        }
        let mut offset = if short.is_some() {
            word(offsets, 8 + 4 * chunk)? as u64
        } else {
            u64::from_be_bytes(
                offsets
                    .get(8 + 8 * chunk..16 + 8 * chunk)?
                    .try_into()
                    .ok()?,
            )
        };
        let n = word(map, 12 + 12 * entry)? as usize;
        if n > count - marks.len() {
            return None;
        }
        for _ in 0..n {
            let i = marks.len();
            let bytes = if size == 0 {
                word(sizes, 12 + 4 * i)?
            } else {
                size
            };
            if bytes < 2 {
                return None;
            }
            f.seek(SeekFrom::Start(offset)).ok()?;
            let mut len = [0; 2];
            f.read_exact(&mut len).ok()?;
            let len = u16::from_be_bytes(len) as usize;
            if len > 4096 || len + 2 > bytes as usize {
                return None;
            }
            let mut title = vec![0; len];
            f.read_exact(&mut title).ok()?;
            let title = if title.starts_with(&[254, 255]) {
                String::from_utf16_lossy(
                    &title[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|s| u16::from_be_bytes([s[0], s[1]]))
                        .collect::<Vec<_>>(),
                )
            } else {
                String::from_utf8_lossy(&title).into_owned()
            };
            marks.push((ticks as f64 / scale as f64, title));
            ticks += durations[i] as u64;
            offset = offset.checked_add(bytes as u64)?;
        }
    }
    (marks.len() == count).then_some(marks)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_samples_in_one_chunk() {
        let mut table = vec![];
        for (name, fields) in [
            (b"stsz", vec![0, 3, 2]),
            (b"stts", vec![0, 1, 2, 5000]),
            (b"stsc", vec![0, 1, 1, 2, 1]),
            (b"stco", vec![0, 1, 0]),
        ] {
            table.extend((8 + 4 * fields.len() as u32).to_be_bytes());
            table.extend(name);
            for n in fields {
                table.extend(u32::to_be_bytes(n))
            }
        }
        let data = b"\0\x01A\0\x01B";
        assert_eq!(
            samples(&mut std::io::Cursor::new(data), &table, 1000).unwrap(),
            vec![(0., "A".into()), (5., "B".into())]
        );
        assert!(samples(&mut std::io::Cursor::new(&data[..5]), &table, 1000).is_none());
    }
}
