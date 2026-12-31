mod service;
#[cfg(test)]
mod tests;

use crate::{bad, failed};
use amp_engine_sdk::{ApiError, Ctx, Outcome};
use amp_search::normalize;
use lofty::{prelude::*, tag::ItemKey};
use serde_json::{Value, json};
use service::Lookup;
use std::path::{Path, PathBuf};

fn mbid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

#[derive(Default)]
struct Embedded {
    recording: String,
    artist: String,
    album: String,
}
fn embedded(path: &Path) -> Embedded {
    let mut ids = Embedded::default();
    if let Ok(file) = lofty::read_from_path(path) {
        for tag in file.tags() {
            for (key, target) in [
                (ItemKey::MusicBrainzRecordingId, &mut ids.recording),
                (ItemKey::MusicBrainzArtistId, &mut ids.artist),
                (ItemKey::MusicBrainzReleaseId, &mut ids.album),
            ] {
                if let Some(value) = tag.get_string(key).filter(|s| mbid(s)) {
                    *target = value.to_ascii_lowercase();
                }
            }
        }
    }
    if ids.recording.is_empty()
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("mp3"))
        && let Ok(mut f) = std::fs::File::open(path)
        && let Ok(mp3) =
            lofty::mpeg::MpegFile::read_from(&mut f, lofty::config::ParseOptions::new())
        && let Some(tag) = mp3.id3v2()
        && let Some(id) = tag
            .get_user_text("MusicBrainz Track Id")
            .filter(|id| mbid(id))
    {
        ids.recording = id.to_ascii_lowercase();
    }
    ids
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}
fn junk(s: &str) -> bool {
    let norm = normalize(s);
    matches!(
        norm.as_str(),
        "unknown artist" | "unknown" | "unknown title" | "unknown album" | "untitled"
    ) || norm
        .strip_prefix("track")
        .unwrap_or(&norm)
        .chars()
        .all(|c| c.is_ascii_digit() || c == ' ')
}
fn clean(s: &str) -> String {
    if junk(s) {
        String::new()
    } else {
        s.chars().filter(|c| !c.is_control()).take(240).collect()
    }
}
struct Query {
    title: String,
    artist: String,
    album: String,
    track: String,
    duration: Option<f64>,
}
impl Query {
    fn new(song: &Value, duration: Option<f64>) -> Self {
        let tags = &song["tags"];
        let mut title = clean(text(&tags["title"]));
        let mut artist = clean(text(&tags["artist"]));
        let mut album = clean(text(&tags["album"]));
        let mut track = text(&tags["track"])
            .split('/')
            .next()
            .unwrap_or("")
            .to_owned();
        if title.is_empty() || artist.is_empty() {
            let path = Path::new(text(&song["path"]));
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let mut label = stem;
            if let Some((n, rest)) = stem.split_once(' ')
                && n.parse::<u16>().is_ok()
            {
                track = n.to_owned();
                label = rest.strip_prefix("- ").unwrap_or(rest);
            }
            if let Some((a, t)) = label.split_once(" - ") {
                if artist.is_empty() {
                    artist = clean(a);
                }
                if title.is_empty() || title == stem {
                    title = clean(t);
                }
            } else if title.is_empty() || title == stem {
                title = clean(label);
            }
            if album.is_empty() {
                album = clean(
                    path.parent()
                        .and_then(Path::file_name)
                        .and_then(|n| n.to_str())
                        .unwrap_or(""),
                );
            }
        }
        Self {
            title,
            artist,
            album,
            track,
            duration,
        }
    }
    fn lucene(&self) -> String {
        let mut parts = Vec::new();
        for (k, s) in [
            ("recording", &self.title),
            ("artist", &self.artist),
            ("release", &self.album),
        ] {
            if !s.is_empty() {
                let mut escaped = String::new();
                for ch in s.chars() {
                    if "+-&|!(){}[]^\"~*?:\\/".contains(ch) {
                        escaped.push('\\');
                    }
                    escaped.push(ch);
                }
                parts.push(format!("{k}:\"{escaped}\""));
            }
        }
        if let Ok(n) = self.track.parse::<u16>() {
            parts.push(format!("tnum:{n}"));
        }
        parts.join(" AND ")
    }
    fn score(&self, title: &str, artist: &str, album: &str, seconds: Option<f64>) -> f64 {
        let duration = self
            .duration
            .zip(seconds)
            .map_or(0., |(a, b)| ((10. - (a - b).abs()) / 7.).clamp(0., 1.));
        let title_score = similarity(&self.title, title);
        let artist_score = similarity(&self.artist, artist);
        let album_score = if !self.album.is_empty() && normalize(album) == normalize(&self.album) {
            1.
        } else {
            0.
        };
        let score = (4. * title_score + 3. * artist_score + 2. * duration + album_score) / 10.;
        if versions(&self.title) != versions(title) {
            score.min(0.6)
        } else {
            score
        }
    }
}
fn similarity(a: &str, b: &str) -> f64 {
    let a = normalize(a);
    let b = normalize(b);
    let words = |s: &str| {
        s.split_whitespace()
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let (a, b) = (words(&a), words(&b));
    if a.is_empty() || b.is_empty() {
        return 0.;
    }
    2. * a.intersection(&b).count() as f64 / (a.len() + b.len()) as f64
}
fn versions(title: &str) -> Vec<&'static str> {
    let title = normalize(title);
    ["remix", "live", "edit", "extended", "acoustic", "radio"]
        .into_iter()
        .filter(|v| title.split_whitespace().any(|s| s == *v))
        .collect()
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], |a| a.as_slice())
}
fn candidate(r: &Value, q: &Query, source: &str, confidence: Option<f64>) -> Option<Value> {
    let id = text(&r["id"]);
    let title = text(&r["title"]);
    if !mbid(id) || title.is_empty() {
        return None;
    }
    let mut artist = String::new();
    for credit in items(&r["artist-credit"]) {
        let name = text(&credit["name"]);
        artist.push_str(if name.is_empty() {
            text(&credit["artist"]["name"])
        } else {
            name
        });
        artist.push_str(credit["joinphrase"].as_str().unwrap_or_default());
    }
    let releases = items(&r["releases"]);
    let release = releases
        .iter()
        .find(|v| normalize(text(&v["title"])) == normalize(&q.album))
        .or_else(|| releases.first())
        .unwrap_or(&Value::Null);
    let album = text(&release["title"]);
    let seconds = r["length"].as_f64().map(|n| n / 1000.);
    let score = confidence.unwrap_or_else(|| q.score(title, &artist, album, seconds));
    let version = versions(&format!("{title} {}", text(&r["disambiguation"]))).join(" ");
    Some(
        json!({"score":score,"source":source,"mbid":id,"title":title,"artist":artist,"album":album,
        "year":text(&release["date"]).get(..4),"release_mbid":release["id"],"artist_mbid":r["artist-credit"][0]["artist"]["id"],"duration":seconds,
        "isrc":r["isrcs"][0],"genre":r["genres"][0]["name"],"version":version}),
    )
}
fn ranked(candidates: &mut Vec<Value>) -> f64 {
    let score = |v: &Value| v["score"].as_f64().unwrap_or_default();
    candidates.sort_by(|a, b| score(b).total_cmp(&score(a)));
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|v| seen.insert(text(&v["mbid"]).to_owned()));
    candidates.truncate(10);
    candidates.first().map_or(0., score)
}

async fn run(
    params: &Value,
    song: &Value,
    ids: Embedded,
    api: &mut Lookup,
) -> Result<Value, ApiError> {
    let q = Query::new(song, params["duration"].as_f64());
    let online = params["online"] == true;
    if !ids.recording.is_empty() {
        let mut entry = json!({"score":1.0,"mbid":ids.recording,"source":"embedded_id","title":q.title,
            "artist":q.artist,"album":q.album,"artist_mbid":ids.artist,"release_mbid":ids.album});
        if online
            && let Ok(recording) = api.brainz(&ids.recording, None, true).await
            && let Some(value) = candidate(&recording, &q, "embedded_id", Some(1.))
        {
            entry = value;
        }
        return Ok(json!({"identify":"matched","candidates":[entry]}));
    }
    if !online {
        return Ok(json!({"identify":"offline","candidates":[]}));
    }
    let mut choices = Vec::new();
    let sound = params["by_sound"] == true;
    if !sound && !q.title.is_empty() {
        let result = api.brainz(&q.lucene(), q.duration, false).await?;
        choices.extend(
            items(&result["recordings"])
                .iter()
                .take(10)
                .filter_map(|r| candidate(r, &q, "tag_search", None)),
        );
    }
    if ranked(&mut choices) < 0.6 {
        let key = text(&params["key"]);
        if key.is_empty() {
            choices.retain(|v| v["score"].as_f64().is_some_and(|s| s >= 0.4));
            return Ok(
                json!({"identify":"no_key","candidates":choices,"needs_check":!choices.is_empty()}),
            );
        }
        let result = api
            .acoustic(
                key,
                text(&params["fingerprint"]),
                q.duration.ok_or_else(bad)?,
            )
            .await?;
        if result["status"] != "ok" {
            return Err(failed());
        }
        let mut ids = Vec::new();
        for hit in items(&result["results"]) {
            let Some(score) = hit["score"].as_f64().filter(|s| (0.0..=1.0).contains(s)) else {
                continue;
            };
            for rec in items(&hit["recordings"]) {
                let id = text(&rec["id"]);
                if mbid(id) {
                    ids.push((id, score));
                }
            }
        }
        ids.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (id, score) in ids.into_iter().take(5) {
            let r = api.brainz(id, None, true).await?;
            if let Some(choice) = candidate(&r, &q, "fingerprint", Some(score)) {
                choices.push(choice);
            }
        }
    }
    let score = ranked(&mut choices);
    let status = if score >= 0.9 {
        "matched"
    } else if score >= 0.6 {
        "needs_check"
    } else {
        "unidentified"
    };
    Ok(json!({"identify":status,"candidates":choices}))
}

pub async fn identify(params: Value, ctx: &Ctx) -> Result<Value, ApiError> {
    let id = params["id"].as_str().ok_or_else(bad)?;
    let song = match ctx.ask("library", "song", json!({"id":id})).await {
        Outcome::Ok(v) => v,
        Outcome::Error(e) => return Err(e),
    };
    let path = PathBuf::from(song["path"].as_str().ok_or_else(failed)?);
    let ids = tokio::task::spawn_blocking(move || embedded(&path))
        .await
        .map_err(|_| failed())?;
    run(
        &params,
        &song,
        ids,
        &mut Lookup::new(ctx.data_dir().join("musicbrainz")),
    )
    .await
}

pub async fn validate_key(params: Value) -> Result<Value, ApiError> {
    check(text(&params["key"]), &mut Lookup::new(PathBuf::new())).await
}

async fn check(key: &str, api: &mut Lookup) -> Result<Value, ApiError> {
    // Synthetic Chromaprint test2 fixture, 104 identical zero words.
    const TEST: &str = "AQAAaAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let result = api.acoustic(key, TEST, 16.).await?;
    if result["status"] == "ok" {
        return Ok(json!({"valid":true,"message":"Key works ✓"}));
    }
    let reason = text(&result["error"]["message"]);
    let message = if reason.is_empty()
        || reason.contains(key)
        || reason.len() > 128
        || reason.chars().any(char::is_control)
    {
        "AcoustID could not validate this key."
    } else {
        reason
    };
    Ok(json!({"valid":false,"message":message}))
}
