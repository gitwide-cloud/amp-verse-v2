//! Exact recording-name ownership; deliberately independent of repeat-avoidance identity.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[path = "name_fold.rs"]
mod fold;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Name {
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub filename: String,
}
#[derive(Clone, Debug)]
struct Parsed {
    name: Name,
    artist: String,
    title: String,
    version: String,
    featured: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Found {
    pub status: &'static str,
    pub matches: Vec<Name>,
}
#[derive(Default)]
pub struct Index {
    rows: Vec<Parsed>,
    artists: BTreeMap<String, Vec<usize>>,
    tokens: BTreeMap<String, Vec<usize>>,
}
pub fn normalize(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars().flat_map(char::to_lowercase) {
        if let Some(s) = fold::latin(c) {
            out.push_str(s);
        } else if ('\u{300}'..='\u{36f}').contains(&c) {
            continue;
        } else if c == '&' {
            out.push_str(" and ");
        } else if c.is_alphanumeric() {
            out.push(c);
        } else if c == '\'' || c == '’' {
            continue;
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn junk(value: &str) -> bool {
    let n = normalize(value);
    [
        "official video",
        "official audio",
        "official music video",
        "music video",
        "lyric video",
        "lyrics",
        "lyric",
        "audio",
        "video",
        "hd",
        "hq",
        "4k",
        "visualizer",
        "official visualizer",
    ]
    .contains(&n.as_str())
}
fn is_version(value: &str) -> bool {
    normalize(value).split_whitespace().any(|w| {
        [
            "clean",
            "dirty",
            "explicit",
            "radio",
            "extended",
            "remix",
            "mix",
            "edit",
            "live",
            "intro",
            "outro",
            "instrumental",
            "acapella",
            "acappella",
            "bootleg",
            "mashup",
            "remaster",
            "remastered",
            "version",
            "dub",
        ]
        .contains(&w)
    })
}
fn features(value: &str) -> (String, String) {
    let lower = value.to_lowercase();
    for marker in [" feat. ", " feat ", " ft. ", " ft ", " featuring "] {
        if let Some(at) = lower.find(marker) {
            return (
                value[..at].trim().to_owned(),
                normalize(&value[at + marker.len()..]),
            );
        }
    }
    (value.trim().to_owned(), String::new())
}
fn strip_channel(value: &str) -> String {
    let mut s = value.trim().to_owned();
    if s.to_lowercase().ends_with(" - topic") {
        s.truncate(s.len() - 8);
    }
    if s.to_lowercase().ends_with("vevo") {
        s.truncate(s.len() - 4);
    }
    s.trim().to_owned()
}
fn parse(row: &Name) -> Parsed {
    let mut artist = strip_channel(&row.artist);
    let mut title = if row.title.trim().is_empty() {
        row.filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_owned()
    } else {
        row.title.clone()
    };
    for ext in [
        ".mp3", ".m4a", ".wav", ".flac", ".ogg", ".aac", ".opus", ".webm", ".mp4",
    ] {
        if title.to_lowercase().ends_with(ext) {
            title.truncate(title.len() - ext.len());
            break;
        }
    }
    let mut versions = Vec::new();
    let mut featured = Vec::new();
    let mut clean = String::new();
    let mut group = String::new();
    let mut open = false;
    for c in title.chars() {
        if c == '(' || c == '[' {
            if open {
                group.push(c);
            } else {
                open = true;
                group.clear();
            }
        } else if (c == ')' || c == ']') && open {
            let (base, feat) = features(&format!(" {group}"));
            if !feat.is_empty() {
                featured.push(feat);
                if !base.trim().is_empty() {
                    clean.push_str(&base);
                }
            } else if is_version(&group) {
                versions.push(group.clone());
            } else if !junk(&group) {
                clean.push(' ');
                clean.push_str(&group);
            }
            open = false;
            clean.push(' ');
        } else if open {
            group.push(c);
        } else {
            clean.push(c);
        }
    }
    if open {
        clean.push_str(&group);
    }
    title = clean.trim().to_owned();
    // A leading track number is not an artist, and a final version is not part of the title.
    let mut parts = title
        .split(" - ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    while parts.len() > 1 && parts[0].chars().all(|c| c.is_ascii_digit()) {
        parts.remove(0);
    }
    while parts.len() > 1 && parts.last().is_some_and(|s| is_version(s) || junk(s)) {
        let last = parts.pop().unwrap_or_default();
        if is_version(&last) {
            versions.push(last);
        }
    }
    if parts.len() > 1
        && (artist.is_empty()
            || normalize(&parts[0]) == normalize(&artist)
            || row.artist.ends_with("VEVO")
            || row.artist.ends_with(" - Topic"))
    {
        artist = parts.remove(0);
    }
    title = parts.join(" - ");
    let (a, f) = features(&artist);
    artist = a;
    if !f.is_empty() {
        featured.push(f);
    }
    let (t, f) = features(&title);
    title = t;
    if !f.is_empty() {
        featured.push(f);
    }
    for suffix in [
        " official music video",
        " official video",
        " official audio",
        " lyrics",
        " lyric video",
        " hd",
        " 4k",
    ] {
        let lower = title.to_lowercase();
        if lower.ends_with(suffix) {
            title.truncate(title.len() - suffix.len());
        }
    }
    if !row.version.trim().is_empty() {
        versions.push(row.version.clone());
    }
    let version = versions
        .iter()
        .map(|s| normalize(s).replace("explicit", "dirty"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(" ");
    featured.sort();
    featured.dedup();
    Parsed {
        name: Name {
            artist: if featured.is_empty() {
                artist.clone()
            } else {
                format!("{artist} feat. {}", featured.join(" "))
            },
            title: title.trim().to_owned(),
            version: version.clone(),
            filename: row.filename.clone(),
        },
        artist: normalize(&artist),
        title: normalize(&title),
        version,
        featured: featured.join(" "),
    }
}
fn close(a: &str, b: &str) -> bool {
    if a == b {
        return !a.is_empty();
    }
    if !a.is_empty() && a.replace(' ', "") == b.replace(' ', "") {
        return true;
    }
    let a = a.chars().collect::<Vec<_>>();
    let b = b.chars().collect::<Vec<_>>();
    let cap = if a.len().min(b.len()) >= 12 {
        2
    } else if a.len().min(b.len()) >= 5 {
        1
    } else {
        return false;
    };
    if a.len().abs_diff(b.len()) > cap {
        return false;
    }
    let mut previous = (0..=b.len()).collect::<Vec<_>>();
    for (i, x) in a.iter().enumerate() {
        let mut next = vec![i + 1; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            next[j + 1] = (previous[j + 1] + 1)
                .min(next[j] + 1)
                .min(previous[j] + usize::from(x != y));
        }
        previous = next;
    }
    previous[b.len()] <= cap
}
fn artist_close(a: &str, b: &str) -> bool {
    if close(a, b) {
        return true;
    }
    [" music", "music", " tv", "tv", " official", "official"]
        .iter()
        .any(|suffix| {
            a.strip_suffix(suffix).is_some_and(|base| close(base, b))
                || b.strip_suffix(suffix).is_some_and(|base| close(a, base))
        })
}
impl Index {
    pub fn new(rows: Vec<Name>) -> Self {
        let mut index = Self::default();
        for row in rows {
            let p = parse(&row);
            let id = index.rows.len();
            index.artists.entry(p.artist.clone()).or_default().push(id);
            for token in p.title.split_whitespace().filter(|t| t.len() >= 3) {
                index.tokens.entry(token.to_owned()).or_default().push(id);
            }
            index.rows.push(p);
        }
        index
    }
    pub fn find(&self, row: &Name) -> Found {
        let found = self.lookup(parse(row));
        if found.status == "missing"
            && row.filename.is_empty()
            && let Some((artist, title)) = row.title.split_once(" - ")
        {
            let inferred = Name {
                artist: artist.into(),
                title: title.into(),
                version: row.version.clone(),
                filename: String::new(),
            };
            let mut possible = self.lookup(parse(&inferred));
            if possible.status != "missing" {
                possible.status = "maybe";
                return possible;
            }
        }
        found
    }
    fn lookup(&self, p: Parsed) -> Found {
        let mut ids: BTreeSet<usize> = BTreeSet::new();
        if let Some(v) = self.artists.get(&p.artist) {
            ids.extend(v.iter().copied());
        }
        for token in p.title.split_whitespace() {
            if let Some(v) = self.tokens.get(token)
                && v.len() < 2000
            {
                ids.extend(v.iter().copied());
            }
        }
        let mut exact = Vec::new();
        let mut possible = Vec::new();
        for id in ids {
            let q = &self.rows[id];
            if p.artist.is_empty()
                || q.artist.is_empty()
                || !artist_close(&p.artist, &q.artist)
                || !close(&p.title, &q.title)
            {
                continue;
            }
            if p.artist == q.artist
                && p.title == q.title
                && p.version == q.version
                && p.featured == q.featured
            {
                exact.push(q.name.clone());
            } else {
                possible.push(q.name.clone());
            }
        }
        if !exact.is_empty() {
            exact.truncate(3);
            Found {
                status: "have",
                matches: exact,
            }
        } else if !possible.is_empty() {
            possible.truncate(3);
            Found {
                status: "maybe",
                matches: possible,
            }
        } else {
            Found {
                status: "missing",
                matches: Vec::new(),
            }
        }
    }
    pub fn display(row: &Name) -> String {
        let p = parse(row);
        format!(
            "{} - {}{}",
            p.name.artist,
            p.name.title,
            if p.version.is_empty() {
                String::new()
            } else {
                format!(" ({})", p.version)
            }
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn n(a: &str, t: &str) -> Name {
        Name {
            artist: a.into(),
            title: t.into(),
            ..Default::default()
        }
    }
    #[test]
    fn recording_versions_features_and_junk_remain_distinct() {
        let index = Index::new(vec![
            n("Beyoncé", "Crazy in Love"),
            n("Artist", "Song (Radio Edit)"),
            n("Artist feat. Guest", "Another Song"),
            Name {
                filename: "Artist - File Song (Extended).mp3".into(),
                ..Default::default()
            },
        ]);
        assert_eq!(
            index
                .find(&n(
                    "BeyonceVEVO",
                    "Beyoncé - Crazy in Love (Official Video) [HD]"
                ))
                .status,
            "have"
        );
        assert_eq!(index.find(&n("Artist", "Song (Extended)")).status, "maybe");
        assert_eq!(index.find(&n("Artist", "Another Song")).status, "maybe");
        assert_eq!(
            index.find(&n("Artist", "File Song (Extended)")).status,
            "have"
        );
        assert_eq!(index.find(&n("Other", "Missing")).status, "missing");
    }
    #[test]
    fn typo_is_possible_but_unrelated_artist_is_not() {
        let i = Index::new(vec![n("Artist", "Beautiful Song")]);
        assert_eq!(i.find(&n("Artist", "Beautifull Song")).status, "maybe");
        assert_eq!(i.find(&n("Stranger", "Beautiful Song")).status, "missing");
    }
    #[test]
    fn shared_name_fixtures_and_playlist_budget() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/name_matches.json")).unwrap();
        let rows: Vec<Name> = serde_json::from_value(fixture["library"].clone()).unwrap();
        let index = Index::new(rows);
        for case in fixture["cases"].as_array().unwrap() {
            let row: Name = serde_json::from_value(case["name"].clone()).unwrap();
            assert_eq!(
                index.find(&row).status,
                case["status"].as_str().unwrap(),
                "{row:?}"
            );
        }
        let rows = (0..20000)
            .map(|i| Name {
                artist: format!("Artist {i}"),
                title: format!("Track {i}"),
                filename: format!("{i}.mp3"),
                ..Default::default()
            })
            .collect();
        let index = Index::new(rows);
        let started = std::time::Instant::now();
        for i in 0..200 {
            assert_eq!(
                index
                    .find(&n(&format!("Artist {i}"), &format!("Track {i}")))
                    .status,
                "have"
            );
        }
        let elapsed = started.elapsed();
        println!("200 playlist names against 20,000 cached names: {elapsed:?}");
        assert!(elapsed < std::time::Duration::from_secs(1));
    }
}
