//! Resolve station rules from the same two snapshots used by the Songs screen.
//! No file access, album art, or per-song Core requests during station preview.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
struct Row<'a> {
    id: &'a str,
    title: &'a str,
    artist: String,
    genre: String,
    energy: Option<f64>,
    bpm: Option<f64>,
    key: Option<&'a str>,
    sonic: Option<[f64; 12]>,
    added: Option<SystemTime>,
    rating: Option<f64>,
    score: f64,
    member: bool,
}

fn features(raw: Option<&Value>) -> Option<[f64; 12]> {
    let values = raw?.as_array()?;
    if values.len() != 12 {
        return None;
    }
    let mut result = [0.; 12];
    for (n, v) in result.iter_mut().zip(values) {
        *n = v.as_f64()?
    }
    result.iter().any(|v| *v > 0.).then_some(result)
}

fn distance(a: &Row<'_>, b: &Row<'_>) -> Option<f64> {
    if let (Some(x), Some(y)) = (a.sonic, b.sonic) {
        return Some(
            x.iter()
                .zip(y)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
                .sqrt(),
        );
    }
    let mut sum = 0.;
    let mut weight = 0.;
    if let (Some(x), Some(y)) = (a.energy, b.energy) {
        sum += (x - y).abs() / 9.;
        weight += 1.;
    }
    if let (Some(x), Some(y)) = (a.bpm, b.bpm) {
        sum += ((x - y).abs() / 60.).min(1.);
        weight += 1.;
    }
    if let (Some(x), Some(y)) = (a.key, b.key) {
        if !x.eq_ignore_ascii_case(y) {
            sum += 0.5
        }
        weight += 0.5;
    }
    (weight > 0.).then(|| sum / weight)
}

fn ids(v: &Value) -> HashSet<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn mood(row: &Row<'_>, name: &str) -> bool {
    row.energy.is_some_and(|energy| match name {
        "calm" => energy <= 3.5,
        "mellow" => energy > 3.5 && energy <= 5.5,
        "upbeat" => energy > 5.5 && energy < 8.,
        "intense" => energy >= 8.,
        _ => false,
    })
}

// Remap compact catalog columns into the same rule evaluator used by local tracks.
fn matches_remote(t: &CatalogTrack, rule: &data::show::SmartPlaylist) -> bool {
    if rule.filters.is_empty() {
        return true;
    }
    let mut prep = data::Preparation {
        bpm: t.bpm,
        key: t.key.clone(),
        ..Default::default()
    };
    for (key, value) in [
        ("artist", &t.artist),
        ("album", &t.album),
        ("genre", &t.genre),
        ("year", &t.year),
        ("album_artist", &t.album_artist),
        ("comment", &t.comment),
        ("grouping", &t.grouping),
    ] {
        if let Some(v) = value {
            prep.extensions.insert(key.into(), json!(v));
        }
    }
    if let Some(e) = t.energy {
        prep.extensions
            .insert("perceptual_energy".into(), json!((e - 1.) / 9.));
    }
    let track = data::Track {
        title: t.title.clone(),
        path: "stream.mp3".into(),
        preparation: prep,
    };
    use data::smart_filters::{Field, Filter};
    rule.filters.iter().all(|f| match f {
        Filter::Flag {
            field: Field::Clean,
            value,
        } => (t.rating.as_deref() == Some("all")) == *value,
        Filter::Flag {
            field: Field::AvoidExplicit,
            value,
        } => matches!(t.rating.as_deref(), Some("explicit" | "adult")) != *value,
        Filter::Flag {
            field: Field::Analyzed,
            value,
        } => {
            matches!(
                t.state(),
                Analysis::Done | Analysis::Yours | Analysis::NewCues
            ) == *value
        }
        _ => f.matches(&track),
    })
}

impl LibraryEngine {
    pub(super) fn station_matches(
        &self,
        p: &Value,
        limits: Option<ratings::Limits>,
    ) -> Result<Value, ApiError> {
        let rule: data::show::SmartPlaylist = parse(p["rule"].clone())?;
        let station = rule.station.as_ref().ok_or_else(bad)?;
        if rule.filters.len() > 64 || rule.filters.iter().any(|f| f.validate().is_err()) {
            return Err(bad());
        }
        let kind = station["kind"].as_str().ok_or_else(bad)?;
        let sources = station["sources"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(bad)?;
        let mut all = false;
        let mut folders = HashSet::new();
        let mut listed = false;
        for s in sources {
            match s["type"].as_str() {
                Some("All") => all = true,
                Some("Folder") => {
                    folders.insert(Path::new(s["path"].as_str().ok_or_else(bad)?));
                }
                Some("Playlist" | "Crate") => listed = true,
                _ => return Err(bad()),
            }
        }
        let mut members = if listed {
            ids(&p["station_ids"])
        } else {
            HashSet::new()
        };
        let mut recent = ids(&p["recent_ids"]);
        recent.extend(self.station_history.iter().map(String::as_str));
        let liked = ids(&p["liked_ids"]);
        let seed = station["seed"].as_str();
        let anchor = |id: &str| {
            seed == Some(id) || kind == "discovery" && (recent.contains(id) || liked.contains(id))
        };
        let mut rows = Vec::new();
        if !self.catalog_denied && limits.is_none() {
            for (t, copy) in self.paired.station_tracks() {
                if t.skip {
                    continue;
                }
                let id = t.id.as_str();
                if let Some(local) = copy.filter(|id| self.index.ids.contains_key(*id)) {
                    if members.contains(id) {
                        members.insert(local);
                    }
                    if !anchor(id) {
                        continue;
                    }
                }
                let active = (all || members.contains(id)) && matches_remote(t, &rule);
                if active || anchor(id) {
                    rows.push(Row {
                        id,
                        title: &t.title,
                        artist: t.artist.as_deref().unwrap_or_default().to_lowercase(),
                        genre: t.genre.as_deref().unwrap_or_default().to_lowercase(),
                        energy: t.energy,
                        bpm: t.bpm,
                        key: t.key.as_deref(),
                        member: active
                            && !self.index.ids.contains_key(id)
                            && !copy.is_some_and(|v| self.index.ids.contains_key(v)),
                        ..Default::default()
                    });
                }
            }
        }
        for (i, (loc, t)) in self
            .index
            .locations
            .iter()
            .zip(&self.index.library.tracks)
            .enumerate()
        {
            let id = loc.id.as_str();
            if self.index.skipped.contains(id) || !self.index.permits(i, limits) {
                continue;
            }
            let prep = &t.preparation;
            let active = (members.contains(id)
                || ((all || folders.contains(loc.folder.as_path()))
                    && data::media_kind::is_music(&t.path, prep)))
                && rule.filters.iter().all(|f| f.matches(t));
            if active || anchor(id) {
                rows.push(Row {
                    id,
                    title: &t.title,
                    artist: filters::field(t, "artist")
                        .unwrap_or_default()
                        .to_lowercase(),
                    genre: filters::field(t, "genre")
                        .unwrap_or_default()
                        .to_lowercase(),
                    energy: data::show::energy(prep),
                    bpm: prep.bpm,
                    key: prep.key.as_deref(),
                    sonic: features(prep.extensions.get("sonic")),
                    rating: prep.extensions.get("rating").and_then(Value::as_f64),
                    added: loc.modified,
                    member: active,
                    score: 0.,
                });
            }
        }
        rank(&mut rows, station, &recent, &liked)?;
        let total = rows.len();
        let limit = parse::<Option<usize>>(p["limit"].clone())?.unwrap_or(usize::MAX);
        let offset = parse::<Option<usize>>(p["offset"].clone())?.unwrap_or_default();
        let song_ids = rows
            .iter()
            .skip(offset)
            .take(limit)
            .map(|r| r.id)
            .collect::<Vec<_>>();
        Ok(json!({"song_ids":song_ids,"total":total}))
    }
}
fn rank(
    rows: &mut Vec<Row<'_>>,
    station: &Value,
    recent: &HashSet<&str>,
    liked: &HashSet<&str>,
) -> Result<(), ApiError> {
    let kind = station["kind"].as_str().ok_or_else(bad)?;
    let sort = station["sort"].as_str().unwrap_or("Auto");
    match kind {
        "similar" => {
            let id = station["seed"].as_str().ok_or_else(bad)?;
            let i = rows.iter().position(|r| r.id == id).ok_or_else(missing)?;
            let seed = rows.swap_remove(i);
            rows.retain_mut(|r| {
                if let Some(d) = distance(&seed, r) {
                    r.score = d;
                    d <= 0.65
                } else {
                    false
                }
            });
        }
        "genre" | "artist" => {
            let terms = station["terms"]
                .as_str()
                .ok_or_else(bad)?
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_lowercase)
                .collect::<HashSet<_>>();
            rows.retain(|r| {
                let value = if kind == "artist" {
                    &r.artist
                } else {
                    &r.genre
                };
                terms.contains(value) || value.split([',', ';']).any(|s| terms.contains(s.trim()))
            });
        }
        "mood" => {
            let name = station["mood"].as_str().ok_or_else(bad)?;
            rows.retain(|r| mood(r, name));
        }
        "discovery" => {
            let mut artists = HashSet::new();
            let mut genres = HashSet::new();
            for r in rows
                .iter()
                .filter(|r| recent.contains(r.id) || liked.contains(r.id))
            {
                if !r.artist.is_empty() {
                    artists.insert(r.artist.clone());
                }
                if !r.genre.is_empty() {
                    genres.insert(r.genre.clone());
                }
            }
            for r in rows.iter_mut() {
                r.score = if recent.contains(r.id) {
                    3.
                } else if liked.contains(r.id) {
                    2.
                } else if artists.contains(&r.artist) {
                    0.
                } else if genres.contains(&r.genre) {
                    0.5
                } else {
                    1.
                };
            }
        }
        "custom" | "energy" => {}
        _ => return Err(bad()),
    }
    rows.retain(|r| r.member);
    let num = |v: Option<f64>| v.unwrap_or(f64::INFINITY);
    rows.sort_unstable_by(|a, b| {
        match sort {
            "Title" => a.title.cmp(b.title),
            "Artist" => a.artist.cmp(&b.artist),
            "Key" => a.key.cmp(&b.key),
            "Added" => b.added.cmp(&a.added),
            "Rating" => num(a.rating.map(|n| -n)).total_cmp(&num(b.rating.map(|n| -n))),
            "Energy" => num(a.energy).total_cmp(&num(b.energy)),
            "Bpm" => num(a.bpm).total_cmp(&num(b.bpm)),
            _ => a
                .score
                .total_cmp(&b.score)
                .then_with(|| num(a.energy).total_cmp(&num(b.energy)))
                .then_with(|| num(a.bpm).total_cmp(&num(b.bpm)))
                .then_with(|| a.key.cmp(&b.key)),
        }
        .then_with(|| a.id.cmp(b.id))
    });
    if station["start"]["type"] == "Song"
        && let Some(id) = station["start"]["id"].as_str()
        && let Some(pos) = rows.iter().position(|r| r.id == id)
    {
        rows[..=pos].rotate_right(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(id: &str) -> Row<'_> {
        Row {
            id,
            member: true,
            ..Default::default()
        }
    }
    #[test]
    fn station_respects_scoped_catalog_and_membership() {
        let track = |id: &str| {
            parse(json!({"id":id,"title":id,"size":30,"energy":8,"rating":"all"})).unwrap()
        };
        let mut engine = LibraryEngine {
            paired: paired::Paired::preview(
                "test".into(),
                "Home".into(),
                vec![track("x"), track("y")],
            )
            .unwrap(),
            ..Default::default()
        };
        let q = json!({
            "rule":{"id":"query","name":"Query","style":"steady",
                "filters":[{"type":"Flag","field":"Clean","value":true}],
                "station":{"kind":"mood","mood":"intense","sources":[{"type":"Crate","id":"crate:1"}]}},
            "station_ids":["server:test:y","server:test:y"]
        });
        assert_eq!(
            engine.station_matches(&q, None).unwrap()["song_ids"],
            json!(["server:test:y"])
        );
        engine.catalog_denied = true;
        assert_eq!(engine.station_matches(&q, None).unwrap()["total"], 0);
    }

    #[test]
    fn similar_can_use_seed_outside_the_crate() {
        let mut rows = vec![
            Row {
                sonic: Some([0.; 12]),
                member: false,
                ..sample("seed")
            },
            Row {
                sonic: Some([1.; 12]),
                ..sample("far")
            },
            Row {
                sonic: Some([0.05; 12]),
                ..sample("near")
            },
            sample("unanalysed"),
        ];
        rank(
            &mut rows,
            &json!({"kind":"similar","seed":"seed"}),
            &HashSet::new(),
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "near");
    }
    #[test]
    fn discovery_prefers_unplayed_songs_by_recent_artists() {
        let mut rows = vec![
            Row {
                artist: "artist".into(),
                ..sample("a")
            },
            sample("b"),
            Row {
                artist: "artist".into(),
                ..sample("c")
            },
        ];
        rank(
            &mut rows,
            &json!({"kind":"discovery"}),
            &HashSet::from(["a"]),
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(
            rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
    }
    #[test]
    fn station_starts_on_chosen_song_after_filtering() {
        let mut rows = vec![
            Row {
                genre: "pop".into(),
                ..sample("a")
            },
            Row {
                genre: "hip hop; rock".into(),
                ..sample("b")
            },
            sample("c"),
        ];
        rank(
            &mut rows,
            &json!({"kind":"genre","terms":"Rock, Pop","start":{"type":"Song","id":"b"}}),
            &HashSet::new(),
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), ["b", "a"]);
    }
}
