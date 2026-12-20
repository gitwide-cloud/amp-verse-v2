//! Repeat identity is separate from stable, path-based library IDs.
use crate::{Preparation, Track};

fn normalized(value: &str) -> String {
    let mut plain = String::new();
    let mut bracket = String::new();
    let mut inside = false;
    for c in value.to_lowercase().chars() {
        match c {
            '(' | '[' if !inside => {
                inside = true;
                bracket.clear();
            }
            ')' | ']' if inside => {
                if !bracket
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|s| matches!(s, "mix" | "remix" | "edit"))
                {
                    plain.push_str(&bracket);
                }
                plain.push(' ');
                inside = false;
            }
            _ if inside => bracket.push(c),
            _ => plain.push(c),
        }
    }
    if inside {
        plain.push_str(&bracket);
    }
    plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .take_while(|s| !matches!(*s, "feat" | "ft" | "featuring"))
        .collect::<Vec<_>>()
        .join(" ")
}
pub(crate) fn tag<'a>(p: &'a Preparation, manual: &str, embedded: &str) -> Option<&'a str> {
    let value = p
        .extensions
        .get(manual)
        .or_else(|| p.extensions.get("embedded_tags")?.get(embedded))?;
    value
        .as_str()
        .or_else(|| value.as_array()?.first()?.as_str())
}
fn hash<'a>(p: &'a Preparation, key: &str) -> Option<&'a str> {
    p.extensions
        .get(key)?
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn metadata(p: &Preparation, title: Option<&str>) -> Option<(String, String)> {
    let artist = normalized(tag(p, "artist", "TrackArtist")?);
    let title = normalized(tag(p, "title", "TrackTitle").or(title)?);
    if artist.is_empty()
        || title.is_empty()
        || matches!(artist.as_str(), "unknown" | "unknown artist")
    {
        None
    } else {
        Some((artist, title))
    }
}
pub fn same_preparation(a: &Preparation, b: &Preparation) -> bool {
    same(a, None, b, None)
}
fn same(a: &Preparation, at: Option<&str>, b: &Preparation, bt: Option<&str>) -> bool {
    let a = preparation_keys(a, at);
    preparation_keys(b, bt).iter().any(|key| a.contains(key))
}
pub fn matches_preparation(track: &Track, p: &Preparation) -> bool {
    same(&track.preparation, Some(&track.title), p, None)
}
pub fn same_song(a: &Track, b: &Track) -> bool {
    a.path == b.path
        || same(
            &a.preparation,
            Some(&a.title),
            &b.preparation,
            Some(&b.title),
        )
}
/// A song has several aliases: matching any one excludes the same recording or edit.
pub fn keys(track: &Track) -> Vec<String> {
    let mut keys = preparation_keys(&track.preparation, Some(&track.title));
    keys.push(format!(
        "path:{}",
        track.path.to_string_lossy().replace('\\', "/")
    ));
    keys
}
pub fn preparation_keys(p: &Preparation, title: Option<&str>) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(hash) = hash(p, "audio_sha256") {
        keys.push(format!("audio:{}", hash.to_ascii_lowercase()));
    }
    if let Some(hash) = &p.source_sha256
        && hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        keys.push(format!("file:{}", hash.to_ascii_lowercase()));
    }
    if let Some((artist, title)) = metadata(p, title) {
        keys.push(format!("name:{artist}\0{title}"));
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_keep_meaningful_parentheses_and_ignore_mix_and_feature_credits() {
        assert_eq!(normalized("Song (Extended Mix) feat. Guest"), "song");
        assert_eq!(normalized("Song (Part Two)"), "song part two");
        assert_eq!(normalized("ARTIST ft. Guest"), "artist");
    }
    #[test]
    fn empty_preparation_does_not_make_unrelated_songs_equal() {
        assert!(!same_preparation(
            &Preparation::default(),
            &Preparation::default()
        ));
    }
}

#[cfg(test)]
mod embedded_identity_tests {
    use super::*;

    fn embedded(title: &str) -> Preparation {
        let mut p = Preparation::default();
        p.extensions.insert(
            "embedded_tags".into(),
            serde_json::json!({
                "TrackArtist":["Example Artist"], "TrackTitle":[title]
            }),
        );
        p
    }

    #[test]
    fn normal_embedded_arrays_identify_alternate_edits_without_hashes() {
        let a = Track {
            path: "one.mp3".into(),
            title: "unhelpful filename one".into(),
            preparation: embedded("Example Song (Radio Edit)"),
        };
        let b = Track {
            path: "two.mp3".into(),
            title: "unhelpful filename two".into(),
            preparation: embedded("Example Song (Extended Mix)"),
        };
        assert!(same_song(&a, &b));
        assert!(matches_preparation(&a, &b.preparation));
        assert!(same_preparation(&a.preparation, &b.preparation));
        assert!(!same_preparation(
            &a.preparation,
            &embedded("Different Song")
        ));
    }

    #[test]
    fn older_embedded_string_tags_match_current_array_tags() {
        let current = embedded("Example Song");
        let mut older = Preparation::default();
        older.extensions.insert(
            "embedded_tags".into(),
            serde_json::json!({
                "TrackArtist":"Example Artist", "TrackTitle":"Example Song"
            }),
        );
        assert!(same_preparation(&current, &older));
    }

    #[test]
    fn manual_metadata_keeps_priority_over_embedded_arrays() {
        let a = embedded("Example Song");
        let mut b = a.clone();
        b.extensions.insert("artist".into(), "Other Artist".into());
        assert!(!same_preparation(&a, &b));
        b.extensions
            .insert("artist".into(), "Example Artist".into());
        assert!(same_preparation(&a, &b));
        b.extensions.insert("title".into(), "Different Song".into());
        assert!(!same_preparation(&a, &b));
    }
}
