//! Which Library songs mix well with the playing deck.
//!
//! The DJ Library colours BPM and key green when a song is a good next pick
//! for the deck that is playing now. These are pure checks so they can be
//! tested without audio or a window.

/// Tempo is a match within `tolerance` (0.06 = ±6%), also at half or double
/// time, so a 64 BPM song matches a 128 BPM deck.
pub fn bpm_matches(reference: f64, candidate: f64, tolerance: f64) -> bool {
    if !(reference.is_finite() && candidate.is_finite()) || reference <= 0. || candidate <= 0. {
        return false;
    }
    [0.5, 1., 2.]
        .iter()
        .any(|factor| ((candidate * factor) - reference).abs() / reference <= tolerance)
}

/// Reads a Camelot key such as "9A" or "12b". Other spellings return None.
pub fn camelot(key: &str) -> Option<(u8, char)> {
    let key = key.trim();
    let letter = key.chars().last()?.to_ascii_uppercase();
    if letter != 'A' && letter != 'B' {
        return None;
    }
    let number: u8 = key[..key.len() - 1].trim().parse().ok()?;
    (1..=12).contains(&number).then_some((number, letter))
}

/// Harmonic neighbours on the Camelot wheel: the same key, the same number
/// with the other letter, or one step either way with the same letter.
pub fn keys_compatible(reference: &str, candidate: &str) -> bool {
    let (Some((a, la)), Some((b, lb))) = (camelot(reference), camelot(candidate)) else {
        return false;
    };
    if a == b {
        return true;
    }
    let step = |n: u8, by: i8| ((n as i8 - 1 + by).rem_euclid(12) + 1) as u8;
    la == lb && (step(a, 1) == b || step(a, -1) == b)
}

/// The deck whose song the Library compares against: the first live deck that
/// is playing, else the first live deck.
pub fn reference_deck(live: [usize; 2], playing: &[bool; 6]) -> usize {
    live.into_iter()
        .find(|&d| playing.get(d).copied().unwrap_or(false))
        .unwrap_or(live[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_matches_within_six_percent_and_at_half_or_double_time() {
        assert!(bpm_matches(128., 128., 0.06));
        assert!(bpm_matches(128., 122., 0.06));
        assert!(!bpm_matches(128., 137., 0.06));
        assert!(bpm_matches(128., 64., 0.06));
        assert!(bpm_matches(70., 140., 0.06));
        assert!(!bpm_matches(0., 128., 0.06));
        assert!(!bpm_matches(128., f64::NAN, 0.06));
    }

    #[test]
    fn camelot_keys_parse_and_reject_other_spellings() {
        assert_eq!(camelot("9A"), Some((9, 'A')));
        assert_eq!(camelot(" 12b "), Some((12, 'B')));
        assert_eq!(camelot("13A"), None);
        assert_eq!(camelot("A minor"), None);
        assert_eq!(camelot(""), None);
    }

    #[test]
    fn harmonic_neighbours_wrap_around_the_wheel() {
        assert!(keys_compatible("9A", "9A"));
        assert!(keys_compatible("9A", "9B"));
        assert!(keys_compatible("9A", "8A"));
        assert!(keys_compatible("9A", "10A"));
        assert!(keys_compatible("12A", "1A"));
        assert!(keys_compatible("1B", "12B"));
        assert!(!keys_compatible("9A", "10B"));
        assert!(!keys_compatible("9A", "2A"));
        assert!(!keys_compatible("9A", "unknown"));
    }

    #[test]
    fn reference_is_the_playing_live_deck() {
        let mut playing = [false; 6];
        assert_eq!(reference_deck([0, 1], &playing), 0);
        playing[1] = true;
        assert_eq!(reference_deck([0, 1], &playing), 1);
        playing[2] = true;
        assert_eq!(reference_deck([2, 1], &playing), 2);
    }
}
