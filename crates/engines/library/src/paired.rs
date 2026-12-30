use super::*;
use amp_search::{Doc, Matcher};
use std::io::{BufRead, BufReader};

// A page at the previous end rechecks policy and sends only authorized metadata changes.
fn probe_delay(burst: u8) -> std::time::Duration {
    if burst == 0 {
        std::time::Duration::from_secs(5)
    } else {
        std::time::Duration::from_millis(50)
    }
}
fn next_burst(burst: u8, rows: usize) -> u8 {
    if rows == 100 { (burst + 1) % 9 } else { 0 }
}
#[test]
fn full_delta_pages_use_bounded_fast_catchup() {
    let mut burst = 0;
    for _ in 0..8 {
        burst = next_burst(burst, 100);
        assert!(probe_delay(burst) < probe_delay(0));
    }
    assert_eq!(next_burst(burst, 100), 0);
    assert_eq!(next_burst(3, 99), 0);
}
enum Probe {
    Reset,
    Current,
    Wait,
    Update(String, Value),
}
async fn probe(ctx: &Ctx, source: &str, revision: &str, total: u64) -> Probe {
    match ctx
        .ask(
            "server",
            "fetch_catalog",
            json!({"source":source,"since":0,"catalog_offset":total,"catalog_revision":revision,"catalog_digest":catalog::DELTA}),
        )
        .await
    {
        Outcome::Ok(page) if page["revision"] == revision => Probe::Current,
        Outcome::Ok(mut page) => {
            let Some(next) = page["revision"].as_str() else { return Probe::Reset };
            let cursor = |s: &str| s.rsplit_once("-m").and_then(|(base, n)| n.parse::<u64>().ok().map(|n| (base.to_owned(), n)));
            if let (Some((prev, a)), Some((base, b))) = (cursor(revision), cursor(next))
                && prev == base && b > a && page["total"] == total && page["songs"].as_array().is_some_and(|rows| rows.len() <= 100) {
                return Probe::Update(next.to_owned(), page["songs"].take());
            }
            Probe::Reset
        }
        Outcome::Error(e) if catalog::congestion(&e) => Probe::Wait,
        Outcome::Error(e) if matches!(e.code, ErrorCode::Denied | ErrorCode::Busy) => Probe::Reset,
        Outcome::Error(_) => Probe::Wait,
    }
}

#[cfg(test)]
#[tokio::test]
async fn policy_probe_detects_reassignment_and_revocation() {
    let temp = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), temp.path().into());
    for (reply, changed) in [
        (Outcome::Ok(json!({"revision":"r"})), false),
        (Outcome::Ok(json!({"revision":"s"})), true),
        (Outcome::error(ErrorCode::Busy, "Changed"), true),
        (Outcome::error(ErrorCode::Busy, "Engine is busy."), false),
        (
            Outcome::error(ErrorCode::Busy, "Too many reads in progress."),
            false,
        ),
        (Outcome::error(ErrorCode::Denied, "Revoked"), true),
        (Outcome::error(ErrorCode::Timeout, "Offline"), false),
    ] {
        fake.replies
            .lock()
            .unwrap()
            .insert("server.fetch_catalog".into(), reply);
        assert_eq!(
            matches!(probe(&ctx, "source", "r", 104).await, Probe::Reset),
            changed
        );
    }
    assert_eq!(fake.calls.lock().unwrap()[0].params["catalog_offset"], 104);
    let previous = "v-profile-1-m0";
    for (next, update) in [("v-profile-1-m4", true), ("v-profile-2-m4", false)] {
        fake.replies.lock().unwrap().insert(
            "server.fetch_catalog".into(),
            Outcome::Ok(json!({"revision":next,"total":104,"songs":[]})),
        );
        assert_eq!(
            matches!(
                probe(&ctx, "source", previous, 104).await,
                Probe::Update(..)
            ),
            update
        );
    }
}

#[test]
fn patches_reject_unknown_ids_before_mutating_rows() {
    let row = |id: &str, title: &str| {
        parse::<CatalogTrack>(json!({"id":id,"title":title,"size":5})).unwrap()
    };
    let mut paired = Paired::preview("a".into(), "Home".into(), vec![row("x", "old")]).unwrap();
    let id = "server:a:x";
    assert!(
        paired
            .patch(vec![row("x", "new"), row("private", "other")])
            .is_err()
    );
    assert_eq!(paired.track(id).unwrap().title, "old");
    assert_eq!(paired.patch(vec![row("x", "new")]).unwrap(), vec![id]);
    assert_eq!(paired.track(id).unwrap().title, "new");
    assert!(paired.song(id).unwrap()["analysis_revision"].is_null());
    // A grid-only edit must invalidate the DJ cache even at the same file size and BPM.
    let mut updated = row("x", "new");
    updated.analysis_revision = Some("7".into());
    updated.dj_pads.push((3, 42., "drop".into(), "Drop".into()));
    paired.patch(vec![updated]).unwrap();
    assert_eq!(paired.song(id).unwrap()["analysis_revision"], "7");
    assert_eq!(paired.song(id).unwrap()["dj_pads"][0][1], 42.);
}

#[derive(Default)]
pub(super) struct Paired {
    pub name: String,
    pub source: String,
    pub saved: std::collections::HashSet<String>,
    tracks: Vec<CatalogTrack>,
    docs: Vec<Doc>,
    ids: HashMap<String, usize>,
    copies: HashMap<String, String>,
    deferred: HashMap<String, CatalogTrack>,
}
#[test]
fn search_mirrored_tags_and_filename() {
    let track = parse::<CatalogTrack>(json!({"id":"example","title":"Example","size":5,
        "album":"Sunset","genre":"Synthwave","year":"1994","album_artist":"Ensemble",
        "filename":"Midnight-demo.mp3","grouping":"Dance","comment":"Festival","track_number":"07"})).unwrap();
    let doc = Paired::document(&track);
    for q in [
        "nigh", "sunset", "wave", "1994", "semb", "dance", "festval", "07", "mp3",
    ] {
        assert!(Matcher::new(q).score(&doc).is_some(), "{q}");
    }
}
impl Paired {
    pub fn load(dir: PathBuf, source: String, name: String) -> Result<Self, ApiError> {
        Self::load_snapshot(dir, source, name, None)
    }
    fn load_snapshot(
        dir: PathBuf,
        source: String,
        name: String,
        expected: Option<(&str, usize)>,
    ) -> Result<Self, ApiError> {
        if dir
            .join(format!("catalog-{source}.blocked"))
            .try_exists()
            .unwrap_or(true)
        {
            return Err(ratings::denied());
        }
        let path = dir.join(format!("catalog-{source}.json"));
        let file = std::fs::File::open(&path).map_err(|_| failed())?;
        let overlay = catalog::overlay(&path);
        let mut out = Self {
            source,
            name,
            ..Default::default()
        };
        for line in BufReader::new(file).lines() {
            let mut page: CatalogPage =
                serde_json::from_str(&line.map_err(|_| failed())?).map_err(|_| failed())?;
            if let Some((base, total)) = expected
                && (page.revision != base
                    || page.total != total
                    || out.len() + page.songs.len() > total)
            {
                return Err(failed());
            }
            catalog::apply_patch(overlay.as_ref(), &mut page)?;
            out.append(page.songs)?;
        }
        if let Some((_, total)) = expected
            && (out.len() != total || out.ids.len() != total)
        {
            return Err(failed());
        }
        Ok(out)
    }
    pub(super) fn preview(
        source: String,
        name: String,
        tracks: Vec<CatalogTrack>,
    ) -> Result<Self, ApiError> {
        let mut out = Self {
            source,
            name,
            ..Default::default()
        };
        out.append(tracks)?;
        Ok(out)
    }
    pub(super) fn append(&mut self, tracks: Vec<CatalogTrack>) -> Result<(), ApiError> {
        for mut track in tracks {
            if track.id.len() > 256 || track.id.is_empty() {
                return Err(failed());
            }
            track.id = format!("server:{}:{}", self.source, track.id);
            self.docs.push(Self::document(&track));
            self.ids.insert(track.id.clone(), self.tracks.len());
            self.tracks.push(track);
        }
        Ok(())
    }
    fn document(track: &CatalogTrack) -> Doc {
        Doc::new(
            &track.title,
            track.artist.as_deref().unwrap_or_default(),
            track.album.as_deref().unwrap_or_default(),
            track.genre.as_deref().unwrap_or_default(),
            &[
                &track.filename,
                &track.album_artist,
                &track.comment,
                &track.grouping,
                &track.year,
                &track.track_number,
            ]
            .into_iter()
            .filter_map(|v| v.as_deref())
            .collect::<Vec<_>>()
            .join(" "),
            track.bpm,
            track.key.as_deref(),
        )
    }
    #[cfg(test)]
    fn patch(&mut self, rows: Vec<CatalogTrack>) -> Result<Vec<String>, ApiError> {
        self.update(rows, &[])
    }

    pub(super) fn update(
        &mut self,
        mut rows: Vec<CatalogTrack>,
        active: &[String],
    ) -> Result<Vec<String>, ApiError> {
        let mut ids = Vec::new();
        for track in &mut rows {
            track.id = format!("server:{}:{}", self.source, track.id);
            if !self.ids.contains_key(&track.id) {
                return Err(failed());
            }
        }
        for track in rows {
            if active.contains(&track.id) {
                self.deferred.insert(track.id.clone(), track);
            } else {
                self.install(track, &mut ids);
            }
        }
        Ok(ids)
    }

    pub(super) fn release(&mut self, active: &[String]) -> Vec<String> {
        let mut ids = Vec::new();
        for (id, track) in std::mem::take(&mut self.deferred) {
            if active.contains(&id) {
                self.deferred.insert(id, track);
            } else {
                self.install(track, &mut ids);
            }
        }
        ids
    }

    fn install(&mut self, track: CatalogTrack, ids: &mut Vec<String>) {
        ids.push(track.id.clone());
        let i = self.ids[&track.id];
        if self.tracks[i].size != track.size
            && let Some(local) = self.copies.remove(&track.id)
        {
            ids.push(local);
        }
        self.docs[i] = Self::document(&track);
        self.tracks[i] = track;
    }
    pub(super) fn len(&self) -> usize {
        self.tracks.len()
    }
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }
    pub fn track(&self, id: &str) -> Option<&CatalogTrack> {
        self.ids.get(id).map(|&i| &self.tracks[i])
    }
    fn row(&self, i: usize) -> SongRow {
        let t = &self.tracks[i];
        SongRow {
            media_kind: None,
            rating: t.rating.clone().unwrap_or_else(|| "unrated".into()),
            rating_source: t.rating_source.clone().unwrap_or_else(|| "default".into()),
            visibility: None,
            skip: t.skip,
            album: t.album.clone(),
            genre: t.genre.clone(),
            year: t.year.clone(),
            artist: t.artist.clone(),
            bpm: t.bpm,
            key: t.key.clone(),
            energy: t.energy,
            cues: t.dj_pads.len(),
            cues_yours: false,
            analysis_error: None,
            analysis_error_code: None,
            analysis: t.state(),
            on: if self.saved.contains(&t.id) {
                vec![
                    if cfg!(target_os = "android") {
                        "This phone"
                    } else {
                        "This PC"
                    }
                    .to_owned(),
                    self.name.clone(),
                ]
            } else {
                vec![self.name.clone()]
            },
            art: None,
            matched: Match::Exact,
            id: t.id.clone(),
            title: t.title.clone(),
            path: String::new(),
            size: t.size,
        }
    }
    pub(super) fn versions(&self, index: &Index, id: &str) -> Result<Value, ApiError> {
        use super::visibility::audio_id::{AudioId, Match as AudioMatch, match_audio};
        use data::playlist_versions::Song as Name;
        let local = index.lookup(id).ok();
        let seed = local
            .map(|i| index.row(i))
            .or_else(|| self.row_by_id(id))
            .ok_or_else(bad)?;
        let (artist, title, _) =
            Name::from_name(seed.artist.as_deref().unwrap_or_default(), &seed.title).identity();
        let prep = local.map(|i| &index.library.tracks[i].preparation);
        let audio = |p: &data::Preparation| {
            p.extensions
                .get("audio_id")
                .and_then(|v| parse::<AudioId>(v.clone()).ok())
        };
        let fingerprint = prep.and_then(audio);
        let hash = prep.and_then(|p| p.extensions.get("audio_hash")?.as_u64());
        let mut results = vec![];
        for i in 0..index.library.tracks.len() + self.tracks.len() {
            let remote = i.checked_sub(index.library.tracks.len());
            let (name, singer) = if let Some(j) = remote {
                let t = &self.tracks[j];
                (t.title.as_str(), t.artist.clone().unwrap_or_default())
            } else {
                let t = &index.library.tracks[i];
                (t.title.as_str(), search::track_columns::cell(t, "artist"))
            };
            let matched = if let (None, Some(fp)) = (remote, fingerprint.as_ref()) {
                let p = &index.library.tracks[i].preparation;
                if hash
                    .zip(p.extensions.get("audio_hash").and_then(Value::as_u64))
                    .is_some_and(|(a, b)| (a ^ b).count_ones() > 16)
                {
                    AudioMatch::None
                } else {
                    audio(p).map_or(AudioMatch::None, |candidate| match_audio(fp, &candidate))
                }
            } else {
                AudioMatch::None
            };
            let (a, t, _) = Name::from_name(&singer, name).identity();
            let same_name = !artist.is_empty() && !title.is_empty() && artist == a && title == t;
            if !same_name && matched == AudioMatch::None {
                continue;
            }
            let row = remote.map_or_else(|| index.row(i), |j| self.row(j));
            if row.id == id {
                continue;
            }
            let reason = match matched {
                AudioMatch::Version => "Possible duplicate · audio match",
                AudioMatch::Recording => "Same recording · different version",
                AudioMatch::None => "Similar title and artist",
            };
            results.push(json!({"song":row,"reason":reason,"audio":matched!=AudioMatch::None}));
        }
        results.sort_by_key(|r| r["audio"] != true);
        Ok(json!(results))
    }
    pub(super) fn row_by_id(&self, id: &str) -> Option<SongRow> {
        self.ids.get(id).map(|&i| self.row(i))
    }
    pub fn song(&self, id: &str) -> Option<Value> {
        let track = self.track(id)?;
        Some(json!({
            "rating":track.rating.as_deref().unwrap_or("unrated"),"rating_source":track.rating_source.as_deref().unwrap_or("default"),"id": track.id, "title": track.title, "path": "", "size": track.size,
            "analysis_revision":track.analysis_revision,
            "tags": { "title": track.title, "artist": track.artist },
            "cues": [], "dj_pads":track.dj_pads, "analysis_error": null, "analysis_error_code": null,
            "preparation": { "energy":track.energy, "bpm": track.bpm, "key": track.key, "cue_in": 0.0, "cue_out": null }
        }))
    }
    pub(super) fn station_tracks(&self) -> impl Iterator<Item = (&CatalogTrack, Option<&str>)> {
        self.tracks
            .iter()
            .map(|t| (t, self.copies.get(&t.id).map(String::as_str)))
    }
    fn unique(&self, index: &Index, i: usize) -> bool {
        !self
            .copies
            .get(&self.tracks[i].id)
            .is_some_and(|id| index.ids.contains_key(id))
    }
    pub fn totals(&self, index: &Index) -> (usize, u64) {
        self.tracks
            .iter()
            .enumerate()
            .filter(|(i, _)| self.unique(index, *i))
            .fold((0, 0u64), |(n, s), (_, t)| {
                (n + 1, s.saturating_add(t.size))
            })
    }
    pub fn songs(&self, index: &Index, p: Songs) -> Result<Value, ApiError> {
        let Songs {
            filters,
            device,
            offset,
            limit,
            query,
            sort,
            skip,
        } = p;
        if !(1..=1000).contains(&limit) {
            return Err(bad());
        }
        let query = query.unwrap_or_default();
        let sort = sort.unwrap_or_default();
        let n = index.docs.len();
        let copies: std::collections::HashSet<_> = self.copies.values().collect();
        if query.is_empty()
            && sort.is_empty()
            && skip.is_none()
            && self.copies.is_empty()
            && device.is_none()
            && !filters.active()
        {
            let total = n + self.tracks.len();
            // Keep the first server row visible beside local music, even across page boundaries.
            let songs = (offset..offset.saturating_add(limit).min(total))
                .map(|i| {
                    if n > 1 && !self.tracks.is_empty() && (1..=n).contains(&i) {
                        if i == 1 {
                            self.row(0)
                        } else {
                            index.row(i - 1)
                        }
                    } else if i < n {
                        index.row(i)
                    } else {
                        self.row(i - n)
                    }
                })
                .collect();
            return Ok(json!(Page {
                total,
                songs,
                did_you_mean: None
            }));
        }
        let matcher = Matcher::new(&query);
        let mut hits: Vec<_> = index
            .docs
            .iter()
            .chain(&self.docs)
            .enumerate()
            .filter_map(|(i, d)| {
                if let Some(label) = device.as_deref() {
                    let local = label == index.device_label();
                    let server = label == self.name;
                    let visible = if i < n {
                        local || (server && copies.contains(&index.locations[i].id))
                    } else {
                        server || (local && self.saved.contains(&self.tracks[i - n].id))
                    };
                    if !visible {
                        return None;
                    }
                }
                let score = matcher.score(d)?;
                let skipped = if i < n {
                    index.skipped.contains(&index.locations[i].id)
                } else {
                    if !self.unique(index, i - n) {
                        return None;
                    }
                    self.tracks[i - n].skip
                };
                if filters.active()
                    && !(if i < n {
                        filters.local(&index.library.tracks[i])
                    } else {
                        filters.remote(&self.tracks[i - n])
                    })
                {
                    return None;
                }
                skip.is_none_or(|s| s == skipped).then_some((i, score))
            })
            .collect();
        // Library derives device filters from its first page. Surface both sources even on large devices.
        if query.is_empty() && sort.is_empty() {
            let first_server = hits.partition_point(|(i, _)| *i < n);
            if first_server > 1 && first_server < hits.len() {
                hits[1..=first_server].rotate_right(1);
            }
        }
        let key = sort.trim_start_matches('-');
        let value = |i: usize| {
            if i < n {
                return search::track_columns::cell(&index.library.tracks[i], key);
            }
            let t = &self.tracks[i - n];
            match key {
                "title" => t.title.clone(),
                "artist" => t.artist.clone().unwrap_or_default(),
                "key" => t.key.clone().unwrap_or_default(),
                "bpm" => t.bpm.map(|v| v.to_string()).unwrap_or_default(),
                "energy" => t.energy.map(|v| v.to_string()).unwrap_or_default(),
                _ => String::new(),
            }
        };
        if !key.is_empty() {
            hits.sort_by_cached_key(|&(i, _)| {
                let v = value(i);
                let num = if matches!(key, "bpm" | "energy") {
                    v.parse::<f64>().ok().map(|v| (v * 1000.) as i64)
                } else {
                    None
                };
                (num, v.to_lowercase())
            });
            if sort.starts_with('-') {
                hits.reverse()
            }
        }
        hits.sort_by_key(|r| std::cmp::Reverse(r.1));
        let did_you_mean = hits.first().and_then(|&(i, _)| {
            matcher.suggestion(if i < n {
                &index.docs[i]
            } else {
                &self.docs[i - n]
            })
        });
        let total = hits.len();
        let songs = hits
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(i, score)| {
                let mut row = if i < n { index.row(i) } else { self.row(i - n) };
                if copies.contains(&row.id) {
                    row.on.push(self.name.clone())
                }
                if score.fuzzy() {
                    row.matched = Match::Fuzzy
                }
                row
            })
            .collect();
        Ok(json!(Page {
            total,
            songs,
            did_you_mean
        }))
    }
}

impl LibraryEngine {
    pub(super) async fn sync_now(&mut self, ctx: &Ctx) -> Result<(String, Value), ApiError> {
        // A manual sync can arrive before the server's startup attach retry.
        let (source, scope) = catalog::source_scope(ctx).await?;
        if let Some(scope) = scope
            && scope != self.catalog_scope
        {
            self.attach(ctx, json!({"scope":scope}))?;
        }
        let path = ctx.data_dir().join(format!("catalog-{source}.json"));
        if source == self.paired.source
            && !self.catalog_denied
            && self.catalog_preview.is_none()
            && let Some((base, cursor, total)) = catalog::resume(&path, &self.catalog_scope)
            && total == self.paired.len()
            && cursor.contains("-m")
        {
            let next = match probe(ctx, &source, &cursor, total as u64).await {
                Probe::Current => Some(cursor),
                Probe::Update(next, rows) => {
                    self.paired
                        .update(parse(rows.clone())?, &self.active_tracks)?;
                    catalog::save_patch(&path, &base, &next, &rows)?;
                    Some(next)
                }
                Probe::Wait => {
                    return Err(ApiError::new(
                        ErrorCode::Timeout,
                        "Server unavailable. The saved catalog is still available.",
                    ));
                }
                Probe::Reset => {
                    std::fs::write(path.with_extension("blocked"), [])
                        .map_err(|_| ratings::denied())?;
                    self.catalog_denied = true;
                    self.replace_catalog(ctx, Default::default());
                    None
                }
            };
            if let Some(revision) = next {
                return Ok((
                    source,
                    json!({"revision":revision,"total":total,"base":base}),
                ));
            }
        }
        catalog::sync_from(ctx, source, None, &self.catalog_scope).await
    }
    pub(super) fn listen_checkouts(&mut self, ctx: &Ctx) {
        let Some(mut events) = self.events.as_ref().map(|rx| rx.resubscribe()) else {
            return;
        };
        let ctx = ctx.clone();
        self.book_listener.spawn(async move {
            let mut slots: [Option<String>; 3] = Default::default();
            loop {
                let a = match events.recv().await {
                    Ok(a) => a,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                let song = |row: &Value| {
                    row["song"]
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned)
                };
                let mut next = slots.clone();
                match (a.engine.as_str(), a.topic.as_str()) {
                    ("player", "player.state") => {
                        next[0] = if a.data["state"] == "stopped" {
                            None
                        } else {
                            song(&a.data)
                        }
                    }
                    ("dj", "dj.decks") => {
                        next[1] = song(&a.data["a"]);
                        next[2] = song(&a.data["b"]);
                    }
                    ("core", "core.engines")
                        if a.data["id"] == "dj" && a.data["state"] != "running" =>
                    {
                        next[1] = None;
                        next[2] = None;
                    }
                    _ => continue,
                }
                if next != slots {
                    let active: Vec<_> = next
                        .iter()
                        .flatten()
                        .filter(|id| id.starts_with("server:"))
                        .collect();
                    let played = if next[0] != slots[0] {
                        next[0].as_deref()
                    } else {
                        None
                    };
                    if let Outcome::Ok(_) = ctx
                        .ask(
                            "library",
                            "publish_catalog",
                            json!({"active":active,"played":played}),
                        )
                        .await
                    {
                        slots = next;
                    }
                }
            }
        });
    }

    pub(super) fn replace_catalog(&mut self, ctx: &Ctx, mut remote: Paired) {
        // Only defer edits to records still present in the authorized view.
        for id in &self.active_tracks {
            if !remote.deferred.contains_key(id)
                && let Some(&new) = remote.ids.get(id)
                && let Some(&old) = self.paired.ids.get(id)
            {
                let current = self.paired.tracks[old].clone();
                remote.docs[new] = Paired::document(&current);
                remote.deferred.insert(
                    id.clone(),
                    std::mem::replace(&mut remote.tracks[new], current),
                );
            }
        }
        self.catalog_preview = None;
        if !remote.source.is_empty() {
            self.catalog_denied = false;
        }
        self.paired = remote;
        self.paired.saved.extend(self.offline.saved.keys().cloned());
        self.compare_copies(ctx);
        self.cached_pages = Default::default();
        ctx.announce(
            "library.changed",
            json!({"added":[],"removed":[],"changed":[]}),
        );
    }

    pub(super) fn compare_copies(&mut self, ctx: &Ctx) {
        if let Some(task) = self.comparison.take() {
            task.abort()
        }
        self.copy_generation = self.copy_generation.wrapping_add(1);
        self.paired.copies.clear();
        if self.index.locations.is_empty() || self.paired.tracks.is_empty() {
            return;
        }
        let mut local: HashMap<u64, Vec<_>> = HashMap::new();
        for l in &self.index.locations {
            if l.size > 0 {
                local
                    .entry(l.size)
                    .or_default()
                    .push((l.id.clone(), l.root.join(&l.relative)));
            }
        }
        let matches: Vec<_> = self
            .paired
            .tracks
            .iter()
            .filter(|t| local.contains_key(&t.size))
            .map(|t| (t.size, t.id.clone()))
            .collect();
        let ctx = ctx.clone();
        let source = self.paired.source.clone();
        let generation = self.copy_generation;
        self.comparison = Some(tokio::spawn(async move {
            let mut hashes = HashMap::new();
            let mut copies = Vec::new();
            for (size, id) in matches {
                let Some((_, raw)) = id[7..].split_once(':') else {
                    continue;
                };
                let Outcome::Ok(Value::String(hash)) = ctx
                    .ask(
                        "server",
                        "fetch_catalog",
                        json!({"source":source,"hash_id":raw}),
                    )
                    .await
                else {
                    continue;
                };
                if let Some(files) = local.remove(&size) {
                    for (local_id, path) in files {
                        if let Ok(Some(digest)) =
                            tokio::task::spawn_blocking(move || file_hash(&path)).await
                        {
                            hashes.insert(digest, local_id);
                        }
                    }
                }
                if let Some(other) = hashes.get(&hash) {
                    copies.push((id, other.clone()));
                    if copies.len() >= 32 {
                        ctx.ask(
                            "library",
                            "publish_copies",
                            json!({"generation":generation,"copies":copies}),
                        )
                        .await;
                        copies.clear();
                    }
                }
            }
            if !copies.is_empty() {
                ctx.ask(
                    "library",
                    "publish_copies",
                    json!({"generation":generation,"copies":copies}),
                )
                .await;
            }
        }));
    }
    pub(super) fn apply_copies(&mut self, p: Value, ctx: &Ctx) -> Result<Value, ApiError> {
        if p["generation"] == self.copy_generation {
            let copies: Vec<(String, String)> = parse(p["copies"].clone())?;
            self.paired.copies.extend(copies);
            ctx.announce(
                "library.changed",
                json!({"added":[],"removed":[],"changed":[]}),
            );
        }
        Ok(Value::Null)
    }
    pub(super) fn attach(&mut self, ctx: &Ctx, p: Value) -> Result<Value, ApiError> {
        if let Some(task) = self.comparison.take() {
            task.abort()
        }
        self.copy_generation = self.copy_generation.wrapping_add(1);
        self.pending = None;
        if let Some(job) = self.refresh.take() {
            job.abort()
        }
        self.generation = self.generation.wrapping_add(1);
        self.cached_pages = Default::default();
        self.catalog_preview = None;
        self.paired = Default::default();
        let next_scope = p["scope"].as_str().unwrap_or_default();
        if self.catalog_scope != next_scope {
            self.station_history.clear();
        }
        self.catalog_scope = next_scope.to_owned();
        ctx.announce(
            "library.changed",
            json!({"added":[],"removed":[],"changed":[]}),
        );
        if let Some(label) = p["host"].as_str() {
            self.index.label = Some(label.into());
            return Ok(Value::Null);
        }
        let Some(name) = p["name"].as_str().map(str::to_owned) else {
            return Ok(Value::Null);
        };
        self.watch_catalog(ctx, name, None, p["resume"] == true);
        Ok(Value::Null)
    }
    pub(super) fn watch_catalog(
        &mut self,
        ctx: &Ctx,
        name: String,
        mut completed: Option<(String, Value)>,
        mut resume: bool,
    ) {
        let generation = self.generation;
        let ctx = ctx.clone();
        let scope = self.catalog_scope.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        self.pending = Some(rx);
        self.refresh = Some(tokio::spawn(async move {
            let mut delays = [0, 2, 5, 15, 30].into_iter();

            loop {
                let delay = delays.next().unwrap_or(30);
                tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                let Ok(source) = catalog::source(&ctx).await else {
                    continue;
                };
                let mut restored = None;
                if std::mem::take(&mut resume) {
                    let dir = ctx.data_dir();
                    let server = source.clone();
                    let label = name.clone();
                    let viewer = scope.clone();
                    if let Ok(Some((shelf, base, cursor, total))) =
                        tokio::task::spawn_blocking(move || {
                            let path = dir.join(format!("catalog-{server}.json"));
                            let (base, cursor, total) = catalog::resume(&path, &viewer)?;
                            let shelf =
                                Paired::load_snapshot(dir, server, label, Some((&base, total)))
                                    .ok()?;
                            Some((shelf, base, cursor, total))
                        })
                        .await
                    {
                        completed = Some((
                            source.clone(),
                            json!({"revision":cursor,"total":total,"base":base}),
                        ));
                        restored = Some(shelf);
                    }
                }
                let sync = match completed.take() {
                    Some((id, info)) if id == source => Ok((id, info)),
                    _ => {
                        catalog::sync_from(&ctx, source.clone(), Some((generation, &name)), &scope)
                            .await
                    }
                };
                if let Err(error) = &sync {
                    // Older servers invalidate every page revision during analysis.
                    // Keep the authenticated preview only until the next page-one response.
                    if error.code == ErrorCode::Busy
                        && !ctx
                            .data_dir()
                            .join(format!("catalog-{source}.blocked"))
                            .exists()
                    {
                        continue;
                    }
                    let denied = matches!(error.code, ErrorCode::Denied | ErrorCode::Busy);
                    let failure = json!({"generation":generation,"source":source,"failed":true,"denied":denied});
                    ctx.ask("library", "publish_catalog", failure).await;
                    // Preserve the last authorized view during network loss. No live
                    // server is required to browse, even with no audio downloaded.
                    continue;
                }
                let scanning = sync.as_ref().is_ok_and(|(_, info)| {
                    info["revision"]
                        .as_str()
                        .is_some_and(|v| v.starts_with(catalog::SCANNING))
                });
                // The host may be paired before the very first scan is scheduled.
                // Publish an empty generation, but keep checking with backoff.
                let empty = sync.as_ref().is_ok_and(|(_, info)| info["total"] == 0);
                let remote = if let Some(remote) = restored {
                    remote
                } else {
                    let dir = ctx.data_dir();
                    let label = name.clone();
                    let Ok(Ok(remote)) =
                        tokio::task::spawn_blocking(move || Paired::load(dir, source, label)).await
                    else {
                        continue;
                    };
                    remote
                };
                if tx.send(remote).await.is_ok() {
                    ctx.ask(
                        "library",
                        "publish_catalog",
                        json!({"generation":generation}),
                    )
                    .await;
                }
                if !scanning && !empty {
                    let Ok((remote_source, info)) = &sync else {
                        continue;
                    };
                    let Some(revision) = info["revision"]
                        .as_str()
                        .filter(|r| r.contains("-profile-") || r.contains("-m"))
                    else {
                        break;
                    };
                    let Some(total) = info["total"].as_u64() else {
                        break;
                    };
                    let base = info["base"].as_str().unwrap_or(revision).to_owned();
                    let mut revision = revision.to_owned();
                    let mut burst = 0;
                    let mut first = info.get("base").is_some();
                    loop {
                        if !std::mem::take(&mut first) {
                            tokio::time::sleep(probe_delay(burst)).await;
                        }
                        match probe(&ctx, remote_source, &revision, total).await {
                            Probe::Wait | Probe::Current => {
                                burst = 0;
                                continue;
                            }
                            Probe::Update(next, rows) => {
                                match ctx.ask("library","publish_catalog",json!({"generation":generation,"source":remote_source,"patch":rows})).await {
                                    Outcome::Ok(Value::Bool(true)) => {
                                        let len=rows.as_array().map_or(0,Vec::len);
                                        {
                                            let path=ctx.data_dir().join(format!("catalog-{remote_source}.json"));
                                            let snapshot=base.clone();
                                            let cursor=next.clone();
                                            if !matches!(tokio::task::spawn_blocking(move||catalog::save_patch(&path,&snapshot,&cursor,&rows)).await,Ok(Ok(()))) {
                                                // Rebuild the snapshot after a storage failure without marking access revoked.
                                                break;
                                            }
                                        }
                                        revision=next;
                                        burst=next_burst(burst,len);
                                        continue;
                                    }
                                    Outcome::Ok(Value::Null) => return, // stale watcher
                                    Outcome::Error(e) if matches!(e.code,ErrorCode::Busy | ErrorCode::Timeout) => { burst=0; continue; }
                                    _=>{}
                                }
                            }
                            Probe::Reset => {}
                        }
                        {
                            let _ = std::fs::write(
                                ctx.data_dir()
                                    .join(format!("catalog-{remote_source}.blocked")),
                                [],
                            );
                            ctx.ask("library","publish_catalog",json!({"generation":generation,"source":remote_source,"failed":true,"denied":true})).await;
                            delays = [0, 2, 5, 15, 30].into_iter();
                            break;
                        }
                    }
                }
            }
        }));
    }
}

pub(super) fn file_hash(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).ok()?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).ok()?;
    Some(format!("{:x}", hash.finalize()))
}
