use std::io::Write;

const RATE: u32 = 48_000;
const WRITE_ERROR: &str = "Cannot write the converted audio.";
const ENCODE_ERROR: &str = "Cannot encode this audio.";

/// Write Ogg Opus from bounded 48 kHz stereo blocks supplied by the caller.
pub fn write_opus(
    out: &mut impl Write,
    kbps: u32,
    complexity: i32,
    feed: impl FnOnce(&mut dyn FnMut(&[f32]) -> Result<(), String>) -> Result<(), String>,
) -> Result<(), String> {
    if !(6..=510).contains(&kbps) {
        return Err(ENCODE_ERROR.into());
    }
    const FRAME: usize = 960;
    let mut encoder = opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio)
        .map_err(|_| ENCODE_ERROR)?;
    encoder
        .set_bitrate(opus::Bitrate::Bits((kbps * 1000) as i32))
        .map_err(|_| ENCODE_ERROR)?;
    encoder
        .set_complexity(complexity)
        .map_err(|_| ENCODE_ERROR)?;
    let delay = encoder.get_lookahead().map_err(|_| ENCODE_ERROR)? as u16;
    let mut head = b"OpusHead\x01\x02".to_vec();
    head.extend(delay.to_le_bytes());
    head.extend(RATE.to_le_bytes());
    head.extend([0; 3]);
    let mut page = Vec::new();
    crate::ogg_page(&mut page, 0, 2, 0, &head);
    crate::ogg_page(&mut page, 1, 0, 0, b"OpusTags\x03\0\0\0AMP\0\0\0\0");
    out.write_all(&page).map_err(|_| WRITE_ERROR)?;
    let mut seq = 2;
    let mut cursor = 0u64;
    let mut pending = Vec::new();
    let mut packet = [0; 1500];
    let mut emit = |samples: &[f32], end: Option<u64>| -> Result<(), String> {
        let size = encoder
            .encode_float(samples, &mut packet)
            .map_err(|_| ENCODE_ERROR)?;
        cursor += FRAME as u64;
        page.clear();
        crate::ogg_page(
            &mut page,
            seq,
            if end.is_some() { 4 } else { 0 },
            end.unwrap_or(cursor),
            &packet[..size],
        );
        seq += 1;
        out.write_all(&page).map_err(|_| WRITE_ERROR.to_owned())
    };
    let mut total = u64::from(delay);
    feed(&mut |samples| {
        total += (samples.len() / 2) as u64;
        pending.extend_from_slice(samples);
        let len = pending.len() / (2 * FRAME) * (2 * FRAME);
        for frame in pending[..len].as_chunks::<{ 2 * FRAME }>().0 {
            emit(frame, None)?;
        }
        pending.drain(..len);
        Ok(())
    })?;
    if total == u64::from(delay) {
        return Err(ENCODE_ERROR.into());
    }
    // Flush encoder lookahead and trim the final page to the input's actual duration.
    let packets = (pending.len() / 2 + delay as usize).div_ceil(FRAME).max(1);
    pending.resize(packets * 2 * FRAME, 0.);
    for (i, frame) in pending.as_chunks::<{ 2 * FRAME }>().0.iter().enumerate() {
        emit(frame, (i + 1 == packets).then_some(total))?;
    }
    Ok(())
}
