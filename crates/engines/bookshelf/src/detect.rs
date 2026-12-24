use super::*;

fn suffix(title: &str) -> (Option<&str>, Option<f64>) {
    let title = title.trim();
    let digits = title;
    let head = digits.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let tail = &digits[head.len()..];
    let Ok(n) = tail.parse::<f64>() else {
        return (None, None);
    };
    if !n.is_finite() || n < 0. || (!head.is_empty() && !head.ends_with(['#', ' ', '.', '-', '_']))
    {
        return (None, None);
    }
    let mut base = head.trim_end_matches([' ', '#', '-', '_', '.']);
    if let Some(marker) = base.split_whitespace().next_back()
        && matches!(
            marker.to_ascii_lowercase().as_str(),
            "volume" | "vol" | "book" | "part"
        )
    {
        base = base[..base.len() - marker.len()].trim_end_matches([' ', '-', '_', ':']);
    }
    ((base.chars().count() >= 3).then_some(base), Some(n))
}
pub(super) fn infer(
    title: &str,
    folder: &Path,
    parent: Option<&str>,
    tag: Option<&str>,
    number: Option<f64>,
) -> (Option<String>, Option<f64>) {
    let (name, index) = suffix(title);
    let folder_index = folder
        .file_name()
        .and_then(|v| v.to_str())
        .and_then(|v| suffix(v).1);
    let series = tag
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(parent)
        .or(name);
    (
        series.map(str::to_owned),
        number
            .filter(|v| v.is_finite() && *v >= 0.)
            .or(index)
            .or(folder_index),
    )
}
pub(super) fn tts(hint: &str) -> bool {
    let hint = hint.to_ascii_lowercase();
    [
        "elevenlabs",
        "natural reader",
        "naturalreader",
        "balabolka",
        "speechify",
        "piper",
        "edge-tts",
    ]
    .iter()
    .any(|s| hint.contains(s))
}
pub(super) fn kind(folder: &Path, synthetic: bool) -> &'static str {
    if synthetic {
        return "tts";
    }
    for part in folder.components().rev() {
        let part = part.as_os_str().to_string_lossy().to_lowercase();
        if ["training", "course", "lesson", "seminar"]
            .iter()
            .any(|s| part.contains(s))
        {
            return "training";
        }
        if ["talk", "speech", "keynote", "sermon"]
            .iter()
            .any(|s| part.contains(s))
        {
            return "speech";
        }
    }
    "audiobook"
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn series_numbers_and_hints() {
        for (title, series, n) in [
            ("World Teacher Volume 2", "World Teacher", 2.),
            ("WorldEnd … Vol. 3", "WorldEnd …", 3.),
            ("Going Solo 1", "Going Solo", 1.),
            ("Stories Book 03", "Stories", 3.),
            ("Stories Part 2.5", "Stories", 2.5),
            ("Stories #9", "Stories", 9.),
        ] {
            assert_eq!(suffix(title), (Some(series), Some(n)));
        }
        for title in ["Yami-hara", "Book of Mormon"] {
            assert_eq!(suffix(title), (None, None))
        }
        assert_eq!(
            infer("Story", Path::new("Vol 03"), Some("Folder"), None, None),
            (Some("Folder".into()), Some(3.))
        );
        assert_eq!(
            infer(
                "Story 2",
                Path::new("Vol 03"),
                Some("Folder"),
                Some("Tagged"),
                Some(8.)
            ),
            (Some("Tagged".into()), Some(8.))
        );
        assert_eq!(kind(Path::new("COURSES"), false), "training");
        assert_eq!(kind(Path::new("Keynotes"), false), "speech");
        assert_eq!(kind(Path::new("Lessons"), tts("Made by ElevenLabs")), "tts");
    }
}
