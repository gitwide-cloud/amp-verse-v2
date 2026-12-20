use std::cmp::Ordering;
enum Value {
    Number(f64),
    Text(String),
    Missing,
}
fn value(track: &amp_library_data::Track, key: &str, row: usize) -> Value {
    if key == "#" {
        return Value::Number(row as f64);
    }
    let text = super::track_columns::cell(track, key);
    if text.trim().is_empty() || text == "—" {
        return Value::Missing;
    }
    if key == "length" {
        let seconds = text
            .split(':')
            .try_fold(0., |n, part| part.parse::<f64>().ok().map(|v| n * 60. + v));
        return seconds
            .filter(|v| v.is_finite())
            .map_or(Value::Missing, Value::Number);
    }
    if matches!(
        key,
        "bpm"
            | "year"
            | "track"
            | "energy"
            | "rating"
            | "bitrate"
            | "sample_rate"
            | "channels"
            | "cues"
            | "beat_offset"
            | "tempo_confidence"
            | "key_confidence"
    ) {
        return text
            .trim_end_matches(['%', 's'])
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map_or(Value::Missing, Value::Number);
    }
    Value::Text(text.trim().to_lowercase())
}
fn compare(a: &Value, b: &Value, descending: bool) -> Ordering {
    let order = match (a, b) {
        (Value::Missing, Value::Missing) => return Ordering::Equal,
        (Value::Missing, _) => return Ordering::Greater,
        (_, Value::Missing) => return Ordering::Less,
        (Value::Number(a), Value::Number(b)) => a.total_cmp(b),
        (Value::Text(a), Value::Text(b)) => a.cmp(b),
        _ => Ordering::Equal,
    };
    if descending { order.reverse() } else { order }
}
pub(super) fn rows(library: &amp_library_data::Library, input: &[usize], sort: &str) -> Vec<usize> {
    let mut rows: Vec<_> = (0..input.len()).collect();
    if sort.is_empty() {
        return rows;
    }
    let key = sort.strip_prefix('-').unwrap_or(sort);
    let values: Vec<_> = input
        .iter()
        .enumerate()
        .map(|(row, &i)| value(&library.tracks[i], key, row))
        .collect();
    rows.sort_by(|a, b| compare(&values[*a], &values[*b], sort.starts_with('-')));
    rows
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorting_toggles_text_and_numeric_without_reordering_playlist_membership() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.mp3", "b.mp3", "c.mp3", "d.mp3"] {
            std::fs::write(dir.path().join(name), b"fixture").unwrap();
        }
        let mut library = amp_library_data::scan(dir.path()).unwrap();
        for (t, (title, bpm, len)) in library.tracks.iter_mut().zip([
            ("Zulu", Some(100.), Some(600.)),
            ("alpha", Some(9.), Some(59.)),
            ("ALPHA", None, None),
            ("Beta", Some(120.), Some(90.)),
        ]) {
            t.title = title.into();
            t.preparation.bpm = bpm;
            if let Some(len) = len {
                t.preparation.extensions.insert(
                    "audio_properties".into(),
                    serde_json::json!({"duration":len}),
                );
            }
        }

        let input = vec![0, 1, 2, 3, 1];
        let original = input.clone();

        assert_eq!(rows(&library, &input, "title"), &[1, 2, 4, 3, 0]);

        assert_eq!(rows(&library, &input, "-title"), &[0, 3, 1, 2, 4]);

        assert_eq!(rows(&library, &input, "bpm"), &[1, 4, 0, 3, 2]);

        assert_eq!(rows(&library, &input, "-bpm"), &[3, 0, 1, 4, 2]);

        assert_eq!(rows(&library, &input, "length"), &[1, 4, 3, 0, 2]);

        assert_eq!(rows(&library, &input, "#"), &[0, 1, 2, 3, 4]);

        assert_eq!(rows(&library, &input, "-#"), &[4, 3, 2, 1, 0]);
        assert_eq!(input, original);
        assert_eq!(rows(&library, &input, ""), &[0, 1, 2, 3, 4]);
    }
}
