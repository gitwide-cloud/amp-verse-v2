//! Cross-server recording identity. Chromaprint preset test2 uses wire header 1.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AudioId {
    pub fp: String,
    pub duration_ms: u64,
    pub algo: u8,
    #[serde(default)]
    pub leading_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    None,
    Recording,
    Version,
}

fn bits(bytes: &[u8], offset: usize, count: usize) -> Option<u8> {
    let mut n = 0;
    for i in 0..count {
        let bit = offset + i;
        n |= ((bytes.get(bit / 8)? >> (bit % 8)) & 1) << i;
    }
    Some(n)
}

// Preset test2 stores XOR deltas as 3-bit bit positions, with overflow
// in a separate 5-bit stream. Bound both streams before using remote IDs.
fn unpack(id: &AudioId) -> Option<Vec<u32>> {
    if id.algo != 2 || id.fp.len() > 20000 || id.duration_ms <= id.leading_ms {
        return None;
    }
    let raw = URL_SAFE_NO_PAD.decode(&id.fp).ok()?;
    let [1, 0, hi, lo, body @ ..] = raw.as_slice() else {
        return None;
    };
    let n = u16::from_be_bytes([*hi, *lo]) as usize;
    if !(1..=1024).contains(&n) {
        return None;
    }
    let mut normal = Vec::new();
    let mut ends = 0;
    while ends < n {
        if normal.len() >= 33 * n {
            return None;
        }
        let v = bits(body, normal.len() * 3, 3)?;
        normal.push(v);
        ends += usize::from(v == 0);
    }
    let mut extra = (normal.len() * 3).next_multiple_of(8);
    let mut word = 0_u32;
    let mut pos = 0;
    let mut words = Vec::with_capacity(n);
    for mut v in normal {
        if v == 0 {
            words.push(word);
            pos = 0;
            continue;
        }
        if v == 7 {
            v += bits(body, extra, 5)?;
            extra += 5;
        }
        pos += u32::from(v);
        word ^= 1_u32.checked_shl(pos - 1)?;
    }
    (extra.div_ceil(8) == body.len()).then_some(words)
}

fn similar(a: &[u32], b: &[u32]) -> bool {
    let n = a.len().min(b.len());
    n > 0
        && a.iter()
            .zip(b)
            .map(|(x, y)| (x ^ y).count_ones() as usize)
            .sum::<usize>()
            * 100
            <= 15 * 32 * n
}

pub fn match_audio(a: &AudioId, b: &AudioId) -> Match {
    let (Some(x), Some(y)) = (unpack(a), unpack(b)) else {
        return Match::None;
    };
    let da = a.duration_ms - a.leading_ms;
    let db = b.duration_ms - b.leading_ms;
    if da.abs_diff(db) > 3000.max(da.max(db) / 50) {
        return Match::None;
    }
    let (x, y) = if a.leading_ms >= b.leading_ms {
        (&x, &y)
    } else {
        (&y, &x)
    };
    let delay = a.leading_ms.abs_diff(b.leading_ms);
    // Test2 produces one word per 1365 samples at 11025 Hz. Use PCM
    // onset timing for the finer 40 ms version gate.
    if delay > 120000 {
        return Match::None;
    }
    let skip = ((delay * 11025 + 682500) / 1365000) as usize;
    let Some(overlap) = x.get(skip..) else {
        return Match::None;
    };
    if !similar(overlap, y) {
        return Match::None;
    }
    if delay <= 40
        && a.duration_ms.abs_diff(b.duration_ms) <= 500
        && similar(&x[..x.len().min(242)], &y[..y.len().min(242)])
    {
        Match::Version
    } else {
        Match::Recording
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(n: u16) -> AudioId {
        let [hi, lo] = n.to_be_bytes();
        let mut data = vec![1, 0, hi, lo];
        data.resize(4 + (n as usize * 3).div_ceil(8), 0);
        AudioId {
            fp: URL_SAFE_NO_PAD.encode(data),
            duration_ms: 30000,
            leading_ms: 0,
            algo: 2,
        }
    }
    #[test]
    fn version_and_recording_boundaries() {
        let a = fixture(200);
        let mut b = a.clone();
        b.leading_ms = 40;
        assert_eq!(match_audio(&a, &b), Match::Version);
        b.leading_ms = 41;
        assert_eq!(match_audio(&a, &b), Match::Recording);
        b = fixture(281);
        b.leading_ms = 10000;
        b.duration_ms = 40000;
        assert_eq!(match_audio(&a, &b), Match::Recording);
        b.leading_ms = 0;
        assert_eq!(match_audio(&a, &b), Match::None);
        assert!(similar(&[0; 5], &[0xffffff, 0, 0, 0, 0]));
        assert!(!similar(&[0; 5], &[0x1ffffff, 0, 0, 0, 0]));
    }
    #[test]
    fn invalid_fingerprint_is_never_a_match() {
        let mut a = fixture(20);
        a.fp.truncate(6);
        assert_eq!(match_audio(&a, &a), Match::None);
    }
}
