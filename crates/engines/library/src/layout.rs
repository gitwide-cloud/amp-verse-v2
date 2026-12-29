//! Pure path rendering shared by previews, dry runs and publication.
use super::*;
use data::import_organize::{Info, clean_title, safe, version};
pub(super) const KINDS: [&str; 4] = ["music", "videos", "mixes", "books"];
const MUSIC: &str = "AMP Imports/{album_artist}/{album}/{track:02} {title}{ (version)}";
const BOOK: &str = "{author}/{series}/{series_index:02} {title}";
const PRESETS: [(&str, &str, &str, &str); 7] = [
    ("album", "Artist / Album / 01 Title", MUSIC, "music"),
    (
        "alphabet",
        "A–Z / Artist / Album / Title",
        "{first_letter}/{album_artist}/{album}/{title}",
        "music",
    ),
    (
        "genre",
        "Genre / Artist / Title",
        "{genre}/{artist}/{title}",
        "music",
    ),
    ("artist", "Artist / Title", "{artist}/{title}", "music"),
    ("series", "Author / Series / 01 Title", BOOK, "books"),
    ("author", "Author / Title", "{author}/{title}", "books"),
    (
        "kind",
        "Kind / Author / Title",
        "{kind}/{author}/{title}",
        "books",
    ),
];

pub(super) fn rules(settings: &Value) -> Value {
    let mut result = json!({"presets":PRESETS.map(|(id,name,pattern,kind)|json!({"id":id,"name":name,"pattern":pattern,"kind":kind}))});
    for kind in KINDS {
        let rule = &settings["organize_rules"][kind];
        let pattern = match kind {
            "books" => BOOK,
            "videos" => "{artist}/{title} (Music video)",
            "mixes" => "{year}/{title}",
            _ => MUSIC,
        };
        result[kind] = json!({"root":rule["root"],"pattern":rule["pattern"].as_str().unwrap_or(pattern),"on":rule["on"].as_bool().unwrap_or(false),"mode":rule["mode"].as_str().unwrap_or("leave"),"tags":rule["tags"].as_str().unwrap_or("library"),"fill_missing":rule["fill_missing"]==true,"strip_junk":rule["strip_junk"]==true,"fix_case":rule["fix_case"]==true,"artwork":rule["artwork"].as_str().unwrap_or("keep")});
    }
    result
}
pub(super) fn error(message: &str) -> ApiError {
    ApiError::new(ErrorCode::BadParams, message)
}
fn token(raw: &str) -> Result<(&str, bool, bool), ApiError> {
    let optional = raw.starts_with(" (") && raw.ends_with(')');
    let s = if optional {
        &raw[2..raw.len() - 1]
    } else {
        raw
    };
    let name = s.strip_suffix(":02").unwrap_or(s);
    if !matches!(
        name,
        "artist"
            | "album_artist"
            | "album"
            | "title"
            | "track"
            | "disc"
            | "year"
            | "genre"
            | "first_letter"
            | "version"
            | "ext"
            | "author"
            | "narrator"
            | "series"
            | "series_index"
            | "kind"
    ) {
        return Err(error("Use a listed field name inside each pair of braces."));
    }
    if name != s && !matches!(name, "track" | "disc" | "year" | "series_index") {
        return Err(error("Only numbers can be padded with :02."));
    }
    Ok((name, name != s, optional))
}

pub(super) fn check(pattern: &str) -> Result<(), ApiError> {
    if pattern.as_bytes().get(1) == Some(&b':') {
        return Err(error("A pattern can't start with a drive letter."));
    }
    if pattern.starts_with(['/', '\\'])
        || pattern.contains("..")
        || pattern.contains('\\')
        || pattern
            .split('/')
            .any(|s| s.trim().is_empty() || s.trim() == ".")
    {
        return Err(error(
            "Use a relative pattern separated by / without empty folders or ..",
        ));
    }
    if pattern.chars().count() > 240 || pattern.chars().any(char::is_control) {
        return Err(error("Keep the pattern within 240 printable characters."));
    }
    for segment in pattern.split('/') {
        let mut rest = segment;
        while let Some((before, after)) = rest.split_once('{') {
            if before.contains(['}', ':']) {
                return Err(error("Check the braces and colons in the pattern."));
            }
            let (raw, next) = after
                .split_once('}')
                .ok_or_else(|| error("Close each field with a brace."))?;
            token(raw)?;
            rest = next;
        }
        if rest.contains(['}', ':']) {
            return Err(error("Check the braces and colons in the pattern."));
        }
    }
    Ok(())
}

pub(super) fn component(input: &str, limit: usize) -> String {
    let value = safe(input, "");
    let mut part = value
        .chars()
        .take(limit)
        .collect::<String>()
        .trim_end_matches([' ', '.'])
        .to_owned();
    let base = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ((base.starts_with("COM") || base.starts_with("LPT"))
        && base.chars().count() == 4
        && base.ends_with(|c: char| c.is_numeric() || "¹²³".contains(c)))
    {
        part.insert(0, '_');
        part = part.chars().take(limit).collect();
    }
    part
}
pub(super) fn text(v: &Value) -> String {
    if let Some(a) = v.as_array() {
        return a.first().map(text).unwrap_or_default();
    }
    if let Some(n) = v.as_f64() {
        return n.to_string();
    }
    v.as_str().unwrap_or_default().trim().to_owned()
}
fn value(tags: &Value, key: &str, ext: &str) -> String {
    let raw = text(&tags[key]);
    match key {
        "album_artist" if raw.is_empty() => value(tags, "artist", ext),
        "artist" | "album_artist" | "genre" => {
            raw.split(';').next().unwrap_or_default().trim().to_owned()
        }
        "album" if raw.is_empty() => "Singles".into(),
        "first_letter" => value(tags, "album_artist", ext)
            .chars()
            .next()
            .filter(|c| c.is_alphabetic())
            .map_or("#".into(), |c| c.to_uppercase().collect()),
        "ext" => ext.into(),
        "kind" => match raw.as_str() {
            "music" => "Music",
            "training" => "Training",
            "speech" => "Speech",
            _ => "Audiobook",
        }
        .into(),
        "title" if !tags["author"].is_string() => {
            let (mut title, feat) = clean_title(&raw);
            if !feat.is_empty() {
                title.push_str(&format!(" (feat. {})", feat.join(", ")))
            }
            title
        }
        "version" if raw.is_empty() => version(&Info {
            title: text(&tags["title"]),
            extension: ext.into(),
            ..Default::default()
        })
        .label(),
        "track" | "disc" => raw.split('/').next().unwrap_or_default().trim().to_owned(),
        _ => raw,
    }
}
pub(super) fn render(pattern: &str, tags: &Value, ext: &str) -> Result<(PathBuf, usize), ApiError> {
    check(pattern)?;
    if ext.len() > 16 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(bad());
    }
    let mut path = PathBuf::new();
    let mut missing = 0;
    let mut segments = pattern.split('/').peekable();
    while let Some(mut rest) = segments.next() {
        let mut rendered = String::new();
        while let Some((before, after)) = rest.split_once('{') {
            rendered.push_str(before);
            let (raw, next) = after.split_once('}').ok_or_else(bad)?;
            let (name, pad, optional) = token(raw)?;
            let mut item = value(tags, name, ext);
            if item.is_empty() {
                if !optional {
                    missing += 1;
                }
                if matches!(name, "artist" | "album_artist") {
                    item = "Unknown artist".into();
                }
            } else if pad && let Ok(n) = item.parse::<u32>() {
                item = format!("{n:02}")
            }
            if optional && !item.is_empty() {
                rendered.push_str(&format!(" ({item})"))
            } else {
                rendered.push_str(&item)
            }
            rest = next;
        }
        rendered.push_str(rest);
        let last = segments.peek().is_none();
        let suffix = if last && !ext.is_empty() {
            format!(".{}", ext.to_ascii_lowercase())
        } else {
            String::new()
        };
        let mut name = component(&rendered, 120 - suffix.len());
        if name.is_empty() {
            if !last {
                continue;
            }
            name = "Untitled".into()
        }
        if !suffix.is_empty() && !name.to_ascii_lowercase().ends_with(&suffix) {
            name.push_str(&suffix)
        }
        path.push(name);
    }
    if path.to_string_lossy().chars().count() > 240 {
        return Err(error(
            "The rendered path exceeds 240 characters. Shorten the pattern.",
        ));
    }
    Ok((path, missing))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_preset_and_missing_series() {
        let tags = json!({"title":"Hello","album_artist":"Band","artist":"Singer;Second","track":"3/9","album":"Album","genre":["Dance"],"author":"Writer","series":"Set","series_index":2,"kind":"training"});
        for ((_, _, pattern, kind), expected) in PRESETS.iter().zip([
            "AMP Imports/Band/Album/03 Hello",
            "B/Band/Album/Hello",
            "Dance/Singer/Hello",
            "Singer/Hello",
            "Writer/Set/02 Hello",
            "Writer/Hello",
            "Training/Writer/Hello",
        ]) {
            let ext = if *kind == "books" { "m4b" } else { "flac" };
            assert_eq!(
                render(pattern, &tags, ext).unwrap().0,
                PathBuf::from(format!("{expected}.{ext}"))
            );
        }
        let no_series = json!({"author":"Writer","title":"Hello"});
        assert_eq!(
            render(BOOK, &no_series, "m4b").unwrap().0,
            Path::new("Writer/Hello.m4b")
        );
        let tags = json!({"title":"Song (feat. Ava) [Lyrics]","artist":"1 / 2","version":"Live"});
        assert_eq!(
            render("{first_letter}/{title}{ (version)}.{ext}", &tags, "mp3")
                .unwrap()
                .0,
            Path::new("#/Song (feat. Ava) (Live).mp3")
        );
    }
    #[test]
    fn hostile_patterns_and_metadata() {
        for p in [
            "",
            "C:/bad",
            "/bad",
            "../bad",
            "a/../{title}",
            "a//b",
            "{title",
            "{title:02}",
            "{bogus}",
            "}",
            "a\\b",
        ] {
            assert!(check(p).is_err(), "{p}")
        }
        assert_eq!(
            render(
                "{artist}/{title}",
                &json!({"artist":"..","title":"CON"}),
                "mp3"
            )
            .unwrap()
            .0,
            Path::new("_CON.mp3")
        );
    }
}
