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
        *n = v.as_f64().filter(|x| (0.0..=1.0).contains(x))?
    }
    result.iter().any(|v| *v > 0.).then_some(result)
}

pub(super) fn descriptor(raw: Option<&Value>) -> Option<[u8; 12]> {
    features(raw).map(|values| values.map(|v| (v * 255.).round() as u8))
}

// Use the previous pick as the next reference. Probe both sides of its
// projection so large libraries do not require an all-pairs comparison.
fn sonic_order(rows: &mut [Row<'_>], station: &Value, recent: &HashSet<&str>, last: Option<&str>) {
    use std::collections::BTreeSet;
    let projection = |r: &Row<'_>| -> u32 {
        if let Some(v) = r.sonic {
            return (v.iter().sum::<f64>() * 10_000.) as u32;
        }
        200_000 + (r.energy.unwrap_or(11.) * 1000. + r.bpm.unwrap_or(0.)) as u32
    };
    let mut previous = [
        (station["start"]["type"] == "Song")
            .then(|| station["start"]["id"].as_str())
            .flatten(),
        station["seed"].as_str(),
    ]
    .into_iter()
    .flatten()
    .find_map(|id| rows.iter().position(|r| r.id == id));
    if let Some(i) = previous {
        rows[i].score = -1.;
    } else if let Some(last) = last {
        previous = rows.iter().position(|r| r.id == last);
    }
    let mut order = 0;
    for replay in [false, true] {
        let mut pool: BTreeSet<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.member && r.score >= 0. && recent.contains(r.id) == replay)
            .map(|(i, r)| (projection(r), i))
            .collect();
        while let Some(&first) = pool.first() {
            let next = if let Some(i) = previous {
                let pivot = (projection(&rows[i]), i);
                // Equal projections can hide the seed's closest match. Scan the pool once.
                let limit = if order == 0 { pool.len() } else { 64 };
                let candidates = pool
                    .range(..pivot)
                    .rev()
                    .take(limit)
                    .chain(pool.range(pivot..).take(limit));
                candidates
                    .map(|&candidate| {
                        let row = &rows[candidate.1];
                        let d = distance(&rows[i], row).unwrap_or(f64::INFINITY);
                        // Metadata alone should not outrank a measured sound match.
                        let cost = if rows[i].sonic.is_some() && row.sonic.is_none() {
                            4. + d
                        } else {
                            d
                        };
                        (candidate, cost)
                    })
                    .min_by(|(a, da), (b, db)| {
                        da.total_cmp(db)
                            .then_with(|| rows[a.1].id.cmp(rows[b.1].id))
                    })
                    .map(|(candidate, _)| candidate)
                    .unwrap_or(first)
            } else {
                first
            };
            pool.remove(&next);
            rows[next.1].score = order as f64;
            order += 1;
            previous = Some(next.1);
        }
    }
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
    pub(super) fn station_genres(
        &self,
        limits: Option<ratings::Limits>,
    ) -> std::collections::BTreeSet<String> {
        let mut genres = std::collections::BTreeSet::new();
        for (i, t) in self.index.library.tracks.iter().enumerate() {
            if self.index.permits(i, limits) {
                genres.extend(data::genres::values(&t.preparation));
            }
        }
        if !self.catalog_denied && limits.is_none() {
            for (t, _) in self.paired.station_tracks() {
                if let Some(value) = &t.genre {
                    genres.extend(value.split([',', ';', '/']).map(data::genres::canonical));
                }
            }
        }
        genres.remove("");
        genres
    }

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
        if limits.is_none() {
            recent.extend(self.station_history.iter().map(String::as_str));
        }
        let liked = ids(&p["liked_ids"]);
        let seed = station["seed"].as_str();
        let last = self
            .station_history
            .front()
            .filter(|_| limits.is_none())
            .map(String::as_str);
        let anchor = |id: &str| {
            if kind == "sonic" && last == Some(id) {
                return true;
            }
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
                        sonic: t
                            .sonic
                            .filter(|v| *v != [0; 12])
                            .map(|v| v.map(|n| f64::from(n) / 255.)),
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
        let excluded = ids(&station["excluded"]);
        if !excluded.is_empty() {
            rows.retain(|r| !excluded.contains(r.id));
        }
        if kind == "sonic" && station["sort"].as_str().unwrap_or("Auto") == "Auto" {
            sonic_order(&mut rows, station, &recent, last);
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
        "custom" | "energy" | "sonic" => {}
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
    if station["radio"].is_object() {
        tune(rows, &station["radio"], recent, liked);
    }
    if station["start"]["type"] == "Song"
        && let Some(id) = station["start"]["id"].as_str()
        && let Some(pos) = rows.iter().position(|r| r.id == id)
    {
        rows[..=pos].rotate_right(1);
    }
    Ok(())
}

// Start with Genius order. Preferences only rank eligible tracks, never widen access.
fn tune(rows: &mut [Row<'_>], r: &Value, recent: &HashSet<&str>, liked: &HashSet<&str>) {
    let discovery = r["discovery"].as_f64().unwrap_or(50.) / 50. - 1.;
    let target = r["energy"].as_f64().unwrap_or(5.);
    let variety = match r["variety"].as_str() {
        Some("wide") => 0.35,
        Some("focused") => 1.8,
        _ => 1.,
    };
    let seeds = r["seeds"]
        .as_array()
        .into_iter()
        .flatten()
        .take(24)
        .map(|s| {
            (
                s["type"].as_str().unwrap_or_default(),
                s["value"].as_str().unwrap_or_default().to_lowercase(),
            )
        })
        .collect::<Vec<_>>();
    let votes = r["feedback"]
        .as_array()
        .into_iter()
        .flatten()
        .take(128)
        .filter_map(|v| Some((v["id"].as_str()?, v["like"].as_bool()?)))
        .collect::<std::collections::HashMap<_, _>>();
    let mut weights = vec![0.; rows.len()];
    for (i, row) in rows.iter().enumerate() {
        let known = recent.contains(row.id) || liked.contains(row.id);
        let mut score = i as f64 / rows.len() as f64 + if known { discovery } else { 0. };
        score += row.energy.map_or(0.5, |n| (n - target).abs() / 7.);
        if mood(row, r["mood"].as_str().unwrap_or_default()) {
            score -= 0.8;
        }
        if r["avoid"] == true && recent.contains(row.id) {
            score += 10.;
        }
        if votes.get(row.id) == Some(&false) {
            score += 20.;
        }
        let mut affinity = 0.0_f64;
        for (kind, value) in &seeds {
            let strength = match *kind {
                "genre" if row.genre.contains(value) => 1.,
                "artist" if row.artist.contains(value) => 1.,
                "bpm" => value
                    .parse::<f64>()
                    .ok()
                    .zip(row.bpm)
                    .map_or(0., |(b, n)| (1. - (b - n).abs() / 25.).max(0.)),
                "song" if row.id.eq_ignore_ascii_case(value) => 1.2,
                _ => 0.,
            };
            affinity = affinity.max(strength);
        }
        weights[i] = score - 2. * variety * affinity;
    }
    for seed in rows.iter().filter(|s| {
        votes.contains_key(s.id)
            || seeds
                .iter()
                .any(|(k, v)| *k == "song" && s.id.eq_ignore_ascii_case(v))
    }) {
        let sign = if votes.get(seed.id) == Some(&false) {
            1.
        } else {
            -1.
        };
        for (row, w) in rows.iter().zip(&mut weights) {
            let sound = distance(row, seed).map_or(0., |n| 1. / (1. + 4. * n));
            let artist = !seed.artist.is_empty() && seed.artist == row.artist;
            let genre = !seed.genre.is_empty() && seed.genre == row.genre;
            *w += sign
                * variety
                * (sound
                    + if artist {
                        0.7
                    } else if genre {
                        0.35
                    } else {
                        0.
                    });
        }
    }
    for (row, w) in rows.iter_mut().zip(weights) {
        row.score = w;
    }
    rows.sort_by(|a, b| a.score.total_cmp(&b.score));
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
    fn radio_feedback_and_repeat_control() {
        let mut rows = [sample("a"), sample("b"), sample("c")];
        rows[0].artist = "artist".into();
        rows[2].artist = "artist".into();
        let mut r = json!({"feedback":[{"id":"c","like":true}]});
        tune(&mut rows, &r, &HashSet::new(), &HashSet::new());
        assert_eq!(rows[1].id, "c");
        r["avoid"] = json!(true);
        r["feedback"][0]["like"] = json!(false);
        tune(&mut rows, &r, &HashSet::from(["a"]), &HashSet::new());
        assert_eq!(rows[0].id, "b");
        assert_eq!(rows[2].id, "c");
    }
    #[test]
    fn sonic_seed_finds_match_beyond_equal_projections() {
        let mut sound = [0.; 12];
        sound[0] = 1.;
        let mut other = sound;
        other.swap(0, 1);
        let ids: Vec<_> = (0..65).map(|i| i.to_string()).collect();
        let mut rows = vec![sample("seed")];
        rows[0].sonic = Some(sound);
        rows.extend(ids.iter().map(|id| Row {
            sonic: Some(other),
            ..sample(id)
        }));
        rows.push(Row {
            sonic: Some(sound),
            ..sample("twin")
        });
        sonic_order(&mut rows, &json!({"seed":"seed"}), &HashSet::new(), None);
        assert_eq!(rows.last().unwrap().score, 0.);
    }
    #[test]
    fn sonic_station_follows_each_pick_after_source_and_filter_selection() {
        let track = |id: &str, sound: u8, rating: &str| {
            let genre = match id {
                "high" => "House",
                "low" => "EDM",
                _ => "Jazz",
            };
            parse(json!({"id":id,"title":id,"size":30,"genre":genre,"energy":8,"rating":rating,"sonic":[sound,sound,sound,sound,sound,sound,sound,sound,sound,sound,sound,sound]})).unwrap()
        };
        let mut engine = LibraryEngine {
            paired: paired::Paired::preview(
                "test".into(),
                "Home".into(),
                vec![
                    track("seed", 100, "all"),
                    track("far", 145, "all"),
                    track("low", 70, "all"),
                    track("high", 120, "all"),
                    track("hidden", 101, "explicit"),
                    track("outside", 102, "all"),
                    parse(json!({"id":"legacy","title":"old","size":30,"energy":8,"rating":"all"}))
                        .unwrap(),
                ],
            )
            .unwrap(),
            ..Default::default()
        };
        let mut q = json!({
            "rule":{"id":"query","name":"Query","style":"steady",
                "filters":[{"type":"Flag","field":"Clean","value":true}],
                "station":{"kind":"sonic","seed":"server:test:seed","sources":[{"type":"Playlist","id":"a"}]}},
            "station_ids":["server:test:high","server:test:low","server:test:far","server:test:hidden","server:test:legacy"]
        });
        let play = |engine: &LibraryEngine, q: &Value| {
            engine.station_matches(q, None).unwrap()["song_ids"].clone()
        };
        // Far is closer to high than low is, despite low being closer to the initial seed.
        assert_eq!(
            play(&engine, &q),
            json!([
                "server:test:high",
                "server:test:far",
                "server:test:low",
                "server:test:legacy"
            ])
        );
        assert_eq!(
            engine.station_genres(None).into_iter().collect::<Vec<_>>(),
            ["edm", "house", "jazz"]
        );
        let mut filtered = q.clone();
        filtered["rule"]["filters"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "type":"Text","field":"Genre","terms":"House, EDM, Trance","exact":true
            }));
        assert_eq!(
            play(&engine, &filtered),
            json!(["server:test:high", "server:test:low"])
        );
        filtered["rule"]["station"]["excluded"] = json!(["server:test:high"]);
        assert_eq!(play(&engine, &filtered), json!(["server:test:low"]));
        q["limit"] = json!(1);
        q["offset"] = json!(1);
        assert_eq!(play(&engine, &q), json!(["server:test:far"]));
        q["offset"] = json!(0);
        engine.station_history.push_front("server:test:high".into());
        assert_eq!(play(&engine, &q), json!(["server:test:low"]));
        q["rule"]["station"]["seed"] = Value::Null;
        assert_eq!(play(&engine, &q), json!(["server:test:far"]));
        q["rule"]["station"]["start"] = json!({"type":"Song","id":"server:test:high"});
        assert_eq!(play(&engine, &q), json!(["server:test:high"]));
        q["rule"]["station"]["start"] = Value::Null;
        q["rule"]["station"]["sort"] = json!("Title");
        assert_eq!(play(&engine, &q), json!(["server:test:far"]));
    }

    #[test]
    fn sonic_wire_uses_bounded_optional_features() {
        assert_eq!(descriptor(Some(&json!(vec![0.5; 12]))), Some([128; 12]));
        assert!(descriptor(Some(&json!(vec![0.; 12]))).is_none());
        assert!(descriptor(Some(&json!(vec![1.4; 12]))).is_none());
        assert!(descriptor(None).is_none());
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
