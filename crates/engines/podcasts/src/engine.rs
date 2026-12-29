use crate::{
    bad,
    cache::{self, Cache},
    failed,
    feed::{self, Feed},
    missing,
    wire::*,
};
use amp_engine_sdk::*;
use amp_search::{Doc, Matcher};
use async_trait::async_trait;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[path = "profile.rs"]
mod profile;
use profile::Extras;

#[derive(Clone, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    extras: Extras,
    #[serde(default)]
    deferred_extras: BTreeMap<String, Extras>,
    feeds: BTreeMap<String, Feed>,
    progress: BTreeMap<String, f64>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    pending_positions: BTreeMap<String, Value>,
    #[serde(default)]
    deferred_positions: BTreeMap<String, BTreeMap<String, Value>>,
    offline: BTreeMap<String, Episode>,
    cache: Cache,
    #[serde(default)]
    skip_ads: bool,
    #[serde(default)]
    modes: BTreeMap<String, AdMode>,
    #[serde(default)]
    shows: BTreeMap<String, String>,
    #[serde(default)]
    analysis: BTreeMap<String, crate::ads::Analysis>,
}
#[derive(Default)]
pub struct Podcasts {
    playing: Option<String>,
    last_replay: Option<std::time::Instant>,
    analysis_gate: std::sync::Arc<tokio::sync::Mutex<()>>,
    data: State,
    pub(crate) suggestions: Option<(std::time::Instant, Vec<Found>)>,
    #[cfg(test)]
    pub(crate) fixtures: BTreeMap<String, String>,
}
fn parse<T: DeserializeOwned>(p: Value) -> Result<T, ApiError> {
    serde_json::from_value(p).map_err(|_| bad())
}
fn summary(id: &str, f: &Feed) -> Subscription {
    Subscription {
        id: id.into(),
        url: f.url.clone(),
        title: f.title.clone(),
        author: f.author.clone(),
        description: f.description.clone(),
        categories: f.categories.clone(),
        artwork: f.artwork.clone(),
        count: f.episodes.len(),
    }
}
fn document(f: &Feed, episode: Option<&Episode>) -> Doc {
    Doc::new(
        episode.map_or(&f.title, |e| &e.title),
        &f.author,
        if episode.is_some() { &f.title } else { "" },
        &f.categories.join(" "),
        "",
        None,
        None,
    )
}
fn ranked<T>(
    rows: impl Iterator<Item = T>,
    query: Option<String>,
    doc: impl Fn(&T) -> Doc,
) -> Vec<T> {
    let Some(query) = query.filter(|q| !q.trim().is_empty()) else {
        return rows.collect();
    };
    let matcher = Matcher::new(&query);
    let mut found: Vec<_> = rows
        .filter_map(|row| Some((matcher.score(&doc(&row))?, row)))
        .collect();
    found.sort_by_key(|row| std::cmp::Reverse(row.0));
    found.into_iter().map(|(_, row)| row).collect()
}
fn directory(ctx: &Ctx) -> PathBuf {
    ctx.data_dir().join("downloads")
}
fn persist(path: &Path, s: &State) -> Result<(), ApiError> {
    let mut tmp = tempfile::NamedTempFile::new_in(path).map_err(|_| failed())?;
    serde_json::to_writer(&mut tmp, s).map_err(|_| failed())?;
    tmp.as_file().sync_all().map_err(|_| failed())?;
    tmp.persist(path.join("subscriptions.json"))
        .map_err(|_| failed())?;
    Ok(())
}
impl Podcasts {
    async fn commit(&mut self, ctx: &Ctx, state: State, ids: Vec<String>) -> Result<(), ApiError> {
        let dir = ctx.data_dir();
        self.data = tokio::task::spawn_blocking(move || {
            persist(&dir, &state)?;
            Ok::<_, ApiError>(state)
        })
        .await
        .map_err(|_| failed())??;
        ctx.announce("podcasts.changed", Changed { ids });
        Ok(())
    }
    async fn feed(&self, url: &str) -> Result<Feed, ApiError> {
        #[cfg(test)]
        let body = self.fixtures.get(url).ok_or_else(missing)?.clone();
        #[cfg(not(test))]
        let body = crate::transfer::fetch(url).await?;
        let mut feed = feed::parse_feed(url, &body).map_err(|_| bad())?;
        if feed::http_url(&feed.artwork).is_err() {
            feed.artwork.clear()
        }
        Ok(feed)
    }
    fn episode(&self, id: &str) -> Result<Episode, ApiError> {
        self.data
            .offline
            .get(id)
            .or_else(|| {
                self.data
                    .feeds
                    .values()
                    .flat_map(|f| &f.episodes)
                    .find(|e| e.id == id)
            })
            .cloned()
            .ok_or_else(missing)
    }
    fn item(&self, ctx: &Ctx, e: &Episode) -> Item {
        Item {
            saved: self.data.extras.saves.contains(&e.id),
            note: self
                .data
                .extras
                .notes
                .get(&e.id)
                .cloned()
                .unwrap_or_default(),
            seconds: self.data.progress.get(&e.id).copied().unwrap_or_default(),
            downloaded: self
                .data
                .offline
                .get(&e.id)
                .is_some_and(|saved| cache::target(&directory(ctx), saved).is_file()),
            episode: e.clone(),
        }
    }
    async fn ensure(&mut self, ctx: &Ctx, e: &Episode) -> Result<PathBuf, ApiError> {
        let path = cache::target(&directory(ctx), e);
        let id = e.id.clone();
        if path.exists() {
            let cache = self.data.cache.clone();
            let file = path.clone();
            if tokio::task::spawn_blocking(move || cache.contains(&file, &id))
                .await
                .map_err(|_| failed())?
            {
                return Ok(path);
            }
            return Err(failed());
        }
        #[cfg(test)]
        tokio::fs::write(&path, b"fixture")
            .await
            .map_err(|_| failed())?;
        #[cfg(not(test))]
        crate::transfer::download(&e.url, &path, |bytes, total| {
            ctx.announce(
                "podcasts.download",
                Download {
                    episode: e.id.clone(),
                    bytes,
                    total,
                },
            )
        })
        .await?;
        let mut state = self.data.clone();
        if let Some(show) = self.show(&e.id) {
            state.shows.insert(e.id.clone(), show.to_string());
        }
        let file = path.clone();
        let episode = e.clone();
        let state = tokio::task::spawn_blocking(move || {
            state.cache.record(&file, &episode.id, &episode.title)?;
            state.offline.insert(episode.id.clone(), episode);
            Ok::<_, ApiError>(state)
        })
        .await
        .map_err(|_| failed())??;
        self.commit(ctx, state, vec![e.id.clone()]).await?;
        Ok(path)
    }
    fn show(&self, id: &str) -> Option<&str> {
        self.data.shows.get(id).map(String::as_str).or_else(|| {
            self.data.feeds.iter().find_map(|(key, f)| {
                f.episodes
                    .iter()
                    .any(|e| e.id == id)
                    .then_some(key.as_str())
            })
        })
    }
    pub(crate) fn enabled(&self, id: &str) -> bool {
        match self
            .show(id)
            .and_then(|k| self.data.modes.get(k))
            .copied()
            .unwrap_or_default()
        {
            AdMode::Default => self.data.skip_ads,
            AdMode::Off => false,
            AdMode::On => true,
        }
    }
    fn cached(&self, id: &str) -> Option<&crate::ads::Analysis> {
        let digest = self.data.cache.digest(id)?;
        self.data.analysis.get(id).filter(|a| a.current(digest))
    }
    fn segments(&self, id: &str) -> Vec<AdSegment> {
        let Some(a) = self.cached(id) else {
            return vec![];
        };
        let show = self.show(id);
        crate::ads::segments(
            a,
            self.data.analysis.keys().filter_map(|k| {
                self.cached(k)
                    .filter(|_| k != id && show.is_some() && self.show(k) == show)
            }),
        )
    }
    async fn refresh_ads(&self, ctx: &Ctx) {
        if let Some(id) = &self.playing {
            let segments = if self.enabled(id) {
                self.segments(id)
            } else {
                vec![]
            };
            let _ = ctx
                .ask(
                    "player",
                    "set_skip_segments",
                    json!({"episode":id,"segments":segments}),
                )
                .await;
        }
    }
    fn analyze(&self, ctx: &Ctx, e: Episode, path: PathBuf) {
        let Some(digest) = self.data.cache.digest(&e.id) else {
            return;
        };
        if self
            .data
            .analysis
            .get(&e.id)
            .is_some_and(|a| a.current(digest))
        {
            return;
        }
        let ctx = ctx.clone();
        let gate = self.analysis_gate.clone();
        tokio::spawn(async move {
            let _permit = gate.lock().await;
            let id = e.id.clone();
            if let Some(result) = crate::ads::analyze(e, path, digest).await {
                let _ = ctx
                    .ask(
                        "podcasts",
                        "analysis_done",
                        json!({"episode":id,"analysis":result}),
                    )
                    .await;
            }
        });
    }

    async fn profile_positions(
        &mut self,
        ctx: &Ctx,
        view: &Value,
    ) -> Result<BTreeMap<String, f64>, ApiError> {
        self.sync_profile(ctx, view, false).await
    }
    async fn sync_profile(
        &mut self,
        ctx: &Ctx,
        view: &Value,
        local: bool,
    ) -> Result<BTreeMap<String, f64>, ApiError> {
        let mut args = json!({"as_profile":view});
        if local {
            args["local_only"] = json!(true);
        }
        if !local
            && view.is_null()
            && self.data.owner.is_some()
            && !self.data.extras.pending.is_empty()
        {
            args["expected_owner"] = json!(self.data.owner);
            args["edits"] = json!(self.data.extras.pending);
            args["changes"] = json!({});
        }
        if !local
            && view.is_null()
            && !self.data.pending_positions.is_empty()
            && self.data.owner.is_some()
        {
            args["changes"] = json!(
                self.data
                    .pending_positions
                    .iter()
                    .take(1024)
                    .collect::<BTreeMap<_, _>>()
            );
            args["expected_owner"] = json!(self.data.owner);
        }
        // A sleeping server must not stall local playback or offline progress.
        let response = match tokio::time::timeout(std::time::Duration::from_secs(2), async {
            let result = ctx.ask("server", "podcast_state", &args).await;
            // A reassigned device cannot upload the former owner's pending edits.
            // Ask for the current profile without sending any edits, within the same deadline.
            if args.get("changes").is_some()
                && matches!(&result, Outcome::Error(e) if e.code == ErrorCode::Denied)
            {
                args = json!({"as_profile":null});
                return ctx.ask("server", "podcast_state", &args).await;
            }
            result
        })
        .await
        .map_err(|_| ApiError::new(ErrorCode::Timeout, "The profile server did not respond."))?
        {
            Outcome::Ok(v) => v,
            Outcome::Error(e) => return Err(e),
        };
        let owner = response["owner"].as_str().ok_or_else(bad)?;
        let positions = response["progress"]
            .as_object()
            .ok_or_else(bad)?
            .iter()
            .map(|(id, row)| Ok((id.clone(), row["seconds"].as_f64().ok_or_else(bad)?)))
            .collect::<Result<BTreeMap<_, _>, ApiError>>()?;
        if !view.is_null() {
            if view != owner {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "This profile is unavailable.",
                ));
            }
            return Ok(positions);
        }
        if self.data.owner.as_deref() == Some(owner)
            && response["revision"]
                .as_u64()
                .is_some_and(|v| v < self.data.extras.revision)
        {
            return Ok(self.data.progress.clone());
        }
        let mut state = self.data.clone();
        if let Some(previous) = self.data.owner.as_deref().filter(|old| *old != owner) {
            if !state.pending_positions.is_empty() {
                state.deferred_positions.insert(
                    previous.to_owned(),
                    std::mem::take(&mut state.pending_positions),
                );
            }
            state.pending_positions = state.deferred_positions.remove(owner).unwrap_or_default();
            state
                .deferred_extras
                .insert(previous.to_owned(), std::mem::take(&mut state.extras));
            state.extras = state.deferred_extras.remove(owner).unwrap_or_default();
            state.feeds.clear();
        }
        if self.data.owner.is_none() {
            for (id, feed) in &state.feeds {
                if response["feeds"].get(id).is_none() {
                    state.extras.follow(id, Some(feed), 1);
                }
            }
        }
        if args["expected_owner"] == owner
            && args.get("edits").is_some()
            && response.get("feeds").is_some()
        {
            state.extras.pending.clear();
        }
        if response.get("feeds").is_some() {
            state.extras.apply(&mut state.feeds, &response)?;
        }
        state.owner = Some(owner.to_string());
        // Preserve existing local progress when a device first links to an empty profile.
        if self.data.owner.is_none() {
            for (id, seconds) in &self.data.progress {
                if !positions.contains_key(id) {
                    state
                        .pending_positions
                        .insert(id.clone(), json!({"seconds":seconds,"updated":1}));
                }
            }
        }
        state.progress = positions;
        if let Some(sent) = args["changes"]
            .as_object()
            .filter(|_| args["expected_owner"] == owner)
        {
            state
                .pending_positions
                .retain(|id, _| !sent.contains_key(id));
        }
        state.pending_positions.retain(|id, row| {
            response["progress"][id]["updated"].as_u64() < row["updated"].as_u64()
        });
        for (id, row) in &state.pending_positions {
            state
                .progress
                .insert(id.clone(), row["seconds"].as_f64().ok_or_else(bad)?);
        }
        if state.progress != self.data.progress
            || state.extras != self.data.extras
            || state.owner != self.data.owner
            || state.pending_positions != self.data.pending_positions
        {
            self.commit(ctx, state, vec![]).await?;
        }
        // A first live read can discover a profile and queue pre-link follows.
        if (local || args.get("expected_owner").is_none())
            && (!self.data.pending_positions.is_empty() || !self.data.extras.pending.is_empty())
            && self
                .last_replay
                .is_none_or(|last| last.elapsed().as_secs() >= 15)
        {
            self.last_replay = Some(std::time::Instant::now());
            let ctx = ctx.clone();
            let replay = json!({"expected_owner":owner,"changes":self.data.pending_positions.iter().take(1024).collect::<BTreeMap<_,_>>(),"edits":self.data.extras.pending});
            tokio::spawn(async move {
                // The next mirror read acknowledges each edit by timestamp.
                let _ = ctx.ask("server", "podcast_state", &replay).await;
            });
        }
        Ok(self.data.progress.clone())
    }
    async fn run(&mut self, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        let p = req.params;
        let view = &p["as_profile"];
        if !view.is_null() && !matches!(req.method.as_str(), "episodes" | "downloads" | "play") {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Only your own podcast activity can be changed.",
            ));
        }
        let mut borrowed = None;
        if matches!(
            req.method.as_str(),
            "list"
                | "episodes"
                | "downloads"
                | "play"
                | "subscribe"
                | "unsubscribe"
                | "refresh"
                | "set_note"
                | "set_saved"
                | "download"
                | "set_progress"
        ) {
            if !view.is_null() && req.method != "play" {
                borrowed = Some(self.sync_profile(ctx, view, true).await?);
            } else {
                // Opening Podcasts must not wait for the combined books and playlists mirror.
                let live = (req.method == "list" && p["query"].is_null())
                    || (req.method == "subscribe" && self.data.owner.is_none());
                let result = if live {
                    match self.profile_positions(ctx, &Value::Null).await {
                        Err(e) if e.code != ErrorCode::Denied => {
                            self.sync_profile(ctx, &Value::Null, true).await
                        }
                        other => other,
                    }
                } else {
                    self.sync_profile(ctx, &Value::Null, true).await
                };
                if let Err(error) = result
                    && self.data.owner.is_some()
                {
                    return Err(error);
                }
            }
        }
        match req.method.as_str() {
            "settings" if p.is_null() || p == json!({}) => {
                return Ok(json!({"skip_ads":self.data.skip_ads}));
            }
            "settings" => return Err(bad()),
            "set_settings" => {
                if let Some(on) = parse::<GlobalSettings>(p)?.skip_ads {
                    let mut state = self.data.clone();
                    state.skip_ads = on;
                    self.commit(ctx, state, vec![]).await?;
                    self.refresh_ads(ctx).await;
                }
            }
            "show_settings" | "set_show_settings" => {
                if req.method == "show_settings" && p.get("skip_ads").is_some() {
                    return Err(bad());
                }
                let ShowSettings { id, skip_ads } = parse(p)?;
                if !self.data.feeds.contains_key(&id) {
                    return Err(missing());
                }
                if req.method == "show_settings" {
                    return Ok(
                        json!({"skip_ads":self.data.modes.get(&id).copied().unwrap_or_default()}),
                    );
                }
                if let Some(mode) = skip_ads {
                    let mut state = self.data.clone();
                    state.modes.insert(id.clone(), mode);
                    self.commit(ctx, state, vec![id]).await?;
                    self.refresh_ads(ctx).await;
                }
            }
            "transcript_ready" => {
                if !podcast_cues::sender(&req.origin) {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Bookshelf can share a transcript.",
                    ));
                }
                let id = p["episode"].as_str().ok_or_else(bad)?.to_owned();
                let entry = self.cached(&id).ok_or_else(missing)?;
                let episode = self.data.offline.get(&id).ok_or_else(missing)?;
                let digest = format!("{:x}", sha2::digest::Output::<Sha256>::from(entry.digest));
                if p["sha256"] != digest {
                    return Err(missing());
                }
                let cues = p["cues"]
                    .as_array()
                    .filter(|a| !a.is_empty() && a.len() <= 10000)
                    .ok_or_else(bad)?;
                let mut previous = 0.;
                for cue in cues {
                    previous = cue["start"]
                        .as_f64()
                        .filter(|t| *t >= previous && *t <= entry.duration)
                        .ok_or_else(bad)?;
                    let valid_text = cue["text"]
                        .as_str()
                        .is_some_and(|t| !t.is_empty() && t.len() <= 8192);
                    let marker = cue.get("text").is_none() && cue["topic_shift"] == true;
                    if !valid_text && !marker {
                        return Err(bad());
                    }
                }
                let file = cache::target(&directory(ctx), episode);
                let cache = self.data.cache.clone();
                let check_id = id.clone();
                if !tokio::task::spawn_blocking(move || cache.contains(&file, &check_id))
                    .await
                    .map_err(|_| failed())?
                {
                    return Err(missing());
                }
                let mut state = self.data.clone();
                let entry = state.analysis.get_mut(&id).ok_or_else(missing)?;
                entry.transcript = crate::ads::transcript(cues, entry.duration);
                self.commit(ctx, state, vec![id]).await?;
                self.refresh_ads(ctx).await;
            }
            "analysis_done" => {
                if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="podcasts") {
                    return Err(bad());
                }
                let id = p["episode"].as_str().ok_or_else(bad)?.to_owned();
                let mut a: crate::ads::Analysis = parse(p["analysis"].clone())?;
                if self.data.cache.digest(&id) == Some(a.digest) {
                    let mut state = self.data.clone();
                    a.keep_cues(state.analysis.get(&id));
                    state.analysis.insert(id.clone(), a);
                    self.commit(ctx, state, vec![id]).await?;
                    self.refresh_ads(ctx).await;
                }
            }
            "ad_segments" => {
                let SelectEpisode { episode } = parse(p)?;
                let e = self.episode(&episode)?;
                let path = cache::target(&directory(ctx), &e);
                let digest = self.data.cache.digest(&episode).ok_or_else(missing)?;
                if self
                    .data
                    .analysis
                    .get(&episode)
                    .is_none_or(|a| !a.current(digest))
                {
                    if !self.data.cache.contains(&path, &episode) {
                        return Err(missing());
                    }
                    let mut analysis = crate::ads::analyze(e, path, digest)
                        .await
                        .ok_or_else(failed)?;
                    let mut state = self.data.clone();
                    analysis.keep_cues(state.analysis.get(&episode));
                    state.analysis.insert(episode.clone(), analysis);
                    self.commit(ctx, state, vec![episode.clone()]).await?;
                    self.refresh_ads(ctx).await;
                }
                return Ok(json!(self.segments(&episode)));
            }
            "set_progress" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()!="player") =>
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Only Player may update listening progress.",
                ));
            }
            "search" => {
                let args: Search = parse(p)?;
                return Ok(json!(self.search(&args.query).await?));
            }
            "suggested" => return Ok(json!(self.suggested().await?)),
            "list" => {
                let preview = p["preview"] == true;
                let query = parse::<Option<List>>(p)?.and_then(|v| v.query);
                return Ok(json!(
                    ranked(self.data.feeds.iter(), query, |(_, f)| document(f, None))
                        .into_iter()
                        .map(|(id, f)| {
                            let mut row = json!(summary(id, f));
                            if preview {
                                let items: Vec<_> = f
                                    .episodes
                                    .iter()
                                    .take(10)
                                    .map(|e| self.item(ctx, e))
                                    .collect();
                                row["recent"] = json!(items);
                            }
                            row
                        })
                        .collect::<Vec<_>>()
                ));
            }
            "episodes" => {
                let Episodes { id, query } = parse(p)?;
                let f = self.data.feeds.get(&id).ok_or_else(missing)?;
                return Ok(json!(
                    ranked(f.episodes.iter(), query, |e| document(f, Some(e)))
                        .into_iter()
                        .map(|e| {
                            let mut item = self.item(ctx, e);
                            if let Some(progress) = &borrowed {
                                item.seconds = progress.get(&e.id).copied().unwrap_or_default();
                            }
                            item
                        })
                        .collect::<Vec<_>>()
                ));
            }
            "downloads" => {
                let query = parse::<Option<List>>(p)?.and_then(|v| v.query);
                let mut shows = BTreeMap::new();
                if query.as_ref().is_some_and(|q| !q.trim().is_empty()) {
                    for feed in self.data.feeds.values() {
                        for e in &feed.episodes {
                            if self.data.offline.contains_key(&e.id) {
                                shows.insert(&e.id, feed);
                            }
                        }
                    }
                }
                return Ok(json!(
                    ranked(self.data.offline.values(), query, |e| shows
                        .get(&e.id)
                        .map_or_else(|| Doc::title(&e.title), |f| document(f, Some(e))))
                    .into_iter()
                    .map(|e| {
                        let mut item = self.item(ctx, e);
                        if let Some(progress) = &borrowed {
                            item.seconds = progress.get(&e.id).copied().unwrap_or_default();
                        }
                        item
                    })
                    .collect::<Vec<_>>()
                ));
            }
            "subscribe" => {
                let Subscribe { url } = parse(p)?;
                let url = feed::http_url(&url).map_err(|_| bad())?.to_string();
                let id = format!("{:x}", Sha256::digest(url.as_bytes()));
                let feed = self.feed(&url).await?;
                let result = summary(&id, &feed);
                let mut state = self.data.clone();
                state.extras.follow(&id, Some(&feed), profile::now()?);
                state.feeds.insert(id.clone(), feed);
                self.commit(ctx, state, vec![id]).await?;
                self.flush_profile(ctx).await;
                return Ok(json!(result));
            }
            "unsubscribe" => {
                let Channel { id } = parse(p)?;
                let mut state = self.data.clone();
                state.feeds.remove(&id).ok_or_else(missing)?;
                state.extras.follow(&id, None, profile::now()?);
                self.commit(ctx, state, vec![id]).await?;
            }
            "refresh" => {
                let Refresh { id } = parse(p)?;
                let mut state = self.data.clone();
                let mut ids = vec![];
                for (key, f) in &mut state.feeds {
                    if id.as_ref().is_none_or(|i| i == key) {
                        *f = self.feed(&f.url).await?;
                        state.extras.follow(key, Some(f), profile::now()?);
                        ids.push(key.clone())
                    }
                }
                if id.is_some() && ids.is_empty() {
                    return Err(missing());
                }
                self.commit(ctx, state, ids).await?;
            }
            "set_note" | "set_saved" => {
                let id = p["episode"].as_str().ok_or_else(bad)?;
                self.episode(id)?;
                let mut state = self.data.clone();
                let (key, value) = if req.method == "set_note" {
                    let note = p["note"]
                        .as_str()
                        .filter(|n| n.len() <= 4096)
                        .ok_or_else(bad)?;
                    (
                        "notes",
                        if note.is_empty() {
                            Value::Null
                        } else {
                            json!(note)
                        },
                    )
                } else {
                    ("saves", json!(p["saved"].as_bool().ok_or_else(bad)?))
                };
                state.extras.edit(key, id, value, profile::now()?);
                self.commit(ctx, state, vec![id.to_owned()]).await?;
            }
            "set_progress" => {
                let Progress { episode, seconds } = parse(p)?;
                self.episode(&episode)?;
                if !seconds.is_finite() || seconds < 0. {
                    return Err(bad());
                }
                let mut state = self.data.clone();
                state.progress.insert(episode.clone(), seconds);
                if state.owner.is_some() {
                    let updated = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_err(|_| failed())?
                        .as_millis() as u64;
                    state.pending_positions.insert(
                        episode.clone(),
                        json!({"seconds":seconds,"updated":updated}),
                    );
                }
                self.commit(ctx, state, vec![episode]).await?;
                if self.data.owner.is_some() {
                    let _ = self.profile_positions(ctx, &Value::Null).await;
                }
            }
            "delete_download" => {
                let SelectEpisode { episode } = parse(p)?;
                let mut state = self.data.clone();
                let e = state.offline.remove(&episode).ok_or_else(missing)?;
                state.shows.remove(&episode);
                state.analysis.remove(&episode);
                let path = cache::target(&directory(ctx), &e);
                let state = tokio::task::spawn_blocking(move || {
                    state.cache.delete(&path, &e.id)?;
                    Ok::<_, ApiError>(state)
                })
                .await
                .map_err(|_| failed())??;
                self.commit(ctx, state, vec![episode]).await?;
            }
            "download" | "play" => {
                let SelectEpisode { episode } = parse(p)?;
                let e = self.episode(&episode)?;
                let path = self.ensure(ctx, &e).await?;
                let early = if req.method == "play"
                    && self.enabled(&episode)
                    && self.cached(&episode).is_none()
                {
                    let local = path.clone();
                    let source = e.clone();
                    tokio::task::spawn_blocking(move || crate::ads::initial(&source, &local))
                        .await
                        .ok()
                } else {
                    None
                };
                self.analyze(ctx, e, path.clone());
                if req.method == "play" {
                    let seconds = self
                        .data
                        .progress
                        .get(&episode)
                        .copied()
                        .unwrap_or_default();
                    if let Outcome::Error(e) = ctx
                        .ask(
                            "player",
                            "play_episode",
                            json!({"episode":episode,"path":path,"seconds":seconds}),
                        )
                        .await
                    {
                        return Err(e);
                    }
                    self.playing = Some(episode.clone());
                    if let Some(segments) = early {
                        ctx.ask(
                            "player",
                            "set_skip_segments",
                            json!({"episode":episode,"segments":segments}),
                        )
                        .await;
                    } else if self.enabled(&episode) {
                        self.refresh_ads(ctx).await
                    }
                }
            }
            _ => return Err(missing()),
        }
        if matches!(
            req.method.as_str(),
            "unsubscribe" | "refresh" | "set_note" | "set_saved"
        ) {
            self.flush_profile(ctx).await;
        }
        Ok(Value::Null)
    }
    async fn flush_profile(&mut self, ctx: &Ctx) {
        if self.data.owner.is_some() {
            let _ = self.profile_positions(ctx, &Value::Null).await;
        }
    }
}
#[async_trait]
impl Engine for Podcasts {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "podcasts".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "search",
                "suggested",
                "subscribe",
                "unsubscribe",
                "list",
                "episodes",
                "refresh",
                "download",
                "downloads",
                "delete_download",
                "play",
                "set_progress",
                "set_note",
                "set_saved",
                "settings",
                "set_settings",
                "show_settings",
                "set_show_settings",
                "ad_segments",
                "analysis_done",
                "transcript_ready",
            ]
            .into_iter()
            .map(|name| {
                let mut spec = MethodSpec::local(name);
                if name == podcast_cues::METHOD {
                    return podcast_cues::spec();
                }
                if name == "analysis_done" {
                    spec.allowed = vec![OriginKind::Engine]
                }
                if name == "set_progress" {
                    spec.allowed.push(OriginKind::Engine)
                }
                spec.timeout_ms = match name {
                    "download" | "play" | "ad_segments" => 3600000,
                    "search" | "suggested" => 65000,
                    "refresh" => 600000,
                    "subscribe" | "delete_download" => 120000,
                    _ => 5000,
                };
                spec
            })
            .collect(),
            topics: vec!["podcasts.changed".into(), "podcasts.download".into()],
            module: Some("podcasts".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec!["player".parse().unwrap()],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        let dir = directory(&ctx);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|_| failed())?;
        if dir.canonicalize().map_err(|_| failed())?
            != ctx
                .data_dir()
                .canonicalize()
                .map_err(|_| failed())?
                .join("downloads")
        {
            return Err(failed());
        }
        self.data = match tokio::fs::read(ctx.data_dir().join("subscriptions.json")).await {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| failed())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
            _ => return Err(failed()),
        };
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match self.run(req, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {}
}

#[cfg(test)]
#[tokio::test]
async fn podcast_handoff_rejects_wrong_sender_changed_file_and_stale_cues() {
    let temp = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("podcasts".parse().unwrap(), temp.path().into());
    let mut p = Podcasts::default();
    p.start(ctx.clone()).await.unwrap();
    let id = "a".repeat(64);
    let episode:Episode=parse(json!({"id":id,"title":"Fixture","date":"","url":"https://example.invalid/e.mp3","mime":"audio/mpeg"})).unwrap();
    let path = p.ensure(&ctx, &episode).await.unwrap();
    let digest = p.data.cache.digest(&id).unwrap();
    p.data.analysis.insert(id.clone(),parse(json!({"revision":1,"digest":digest,"duration":120,"bytes":7,"chapters":[],"hashes":[]})).unwrap());
    let sender = Origin::Addon {
        id: "bookshelf".parse().unwrap(),
    };
    let params = json!({"episode":id,"sha256":format!("{:x}",Sha256::digest(b"fixture")),"cues":[{"start":11,"text":"sponsored by"},{"start":45,"text":"welcome back"}]});
    let req = |origin, params| Request {
        id: 1,
        engine: "podcasts".parse().unwrap(),
        method: podcast_cues::METHOD.into(),
        origin,
        params,
    };
    for origin in [
        Origin::LocalUi,
        Origin::Addon {
            id: "community.test.fake".parse().unwrap(),
        },
    ] {
        assert_eq!(
            p.run(req(origin, params.clone()), &ctx)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    for field in ["episode", "sha256"] {
        let mut wrong = params.clone();
        wrong[field] = json!("b".repeat(64));
        assert!(p.run(req(sender.clone(), wrong), &ctx).await.is_err());
    }
    assert!(p.cached(&id).unwrap().transcript.is_empty());
    p.run(req(sender.clone(), params.clone()), &ctx)
        .await
        .unwrap();
    let segments = &p.cached(&id).unwrap().transcript;
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].start, 11.);
    assert_eq!(segments[0].end, 45.);
    assert!(
        !std::fs::read_to_string(ctx.data_dir().join("subscriptions.json"))
            .unwrap()
            .contains("sponsored by")
    );
    std::fs::write(path, b"changed").unwrap();
    assert!(p.run(req(sender, params), &ctx).await.is_err());
}

#[cfg(test)]
#[tokio::test]
async fn profile_positions_do_not_overwrite_the_viewer() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("podcasts".parse().unwrap(), dir.path().into());
    let mut pod = Podcasts::default();
    pod.start(ctx.clone()).await.unwrap();
    let reply = |owner: &str, seconds: f64| {
        core.replies.lock().unwrap().insert(
            "server.podcast_state".into(),
            Outcome::Ok(json!({"owner":owner,"progress":{"episode":{"seconds":seconds}}})),
        );
    };
    reply("mine", 10.);
    pod.profile_positions(&ctx, &Value::Null).await.unwrap();
    reply("child", 30.);
    assert_eq!(
        pod.profile_positions(&ctx, &json!("child")).await.unwrap()["episode"],
        30.
    );
    assert_eq!(pod.data.progress["episode"], 10.);
    assert!(
        pod.profile_positions(&ctx, &json!("another"))
            .await
            .is_err()
    );
    assert_eq!(pod.data.owner.as_deref(), Some("mine"));

    pod.data
        .pending_positions
        .insert("episode".into(), json!({"seconds":51,"updated":42}));
    core.replies.lock().unwrap().insert(
        "server.podcast_state".into(),
        Outcome::Error(ApiError::new(ErrorCode::Denied, "Denied")),
    );
    assert!(pod.profile_positions(&ctx, &Value::Null).await.is_err());
    assert_eq!(
        core.calls.lock().unwrap().last().unwrap().params,
        json!({"as_profile":null})
    );
    assert_eq!(pod.data.pending_positions.len(), 1);
    reply("child", 30.);
    assert_eq!(
        pod.profile_positions(&ctx, &Value::Null).await.unwrap()["episode"],
        30.
    );
    assert!(pod.data.pending_positions.is_empty());
    reply("mine", 10.);
    assert_eq!(
        pod.profile_positions(&ctx, &Value::Null).await.unwrap()["episode"],
        51.
    );
    assert_eq!(pod.data.pending_positions.len(), 1);
}

#[cfg(test)]
#[tokio::test]
async fn opening_list_pulls_new_follows_and_replays_prelink_feeds() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("podcasts".parse().unwrap(), dir.path().into());
    let mut pod = Podcasts::default();
    pod.start(ctx.clone()).await.unwrap();
    let local_url = "https://example.org/local";
    let local_id = format!("{:x}", Sha256::digest(local_url.as_bytes()));
    pod.data.feeds.insert(
        local_id.clone(),
        feed::parse_feed(local_url, include_str!("../fixtures/feed.xml")).unwrap(),
    );
    let url = "https://example.org/phone";
    let id = format!("{:x}", Sha256::digest(url.as_bytes()));
    core.replies.lock().unwrap().insert(
        "server.podcast_state".into(),
        Outcome::Ok(json!({"owner":"dad","revision":1,"progress":{},"feeds":{
            (id.clone()):{"updated":1,"value":{"title":"From phone","url":url,"episodes":[]}}
        }})),
    );
    let list = || Request {
        id: 1,
        engine: "podcasts".parse().unwrap(),
        method: "list".into(),
        params: json!({}),
        origin: Origin::LocalUi,
    };
    let mut request = list();
    request.params = json!({"preview":true});
    let shows = pod.run(request, &ctx).await.unwrap();
    let local = shows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == local_id)
        .unwrap();
    assert!(!local["recent"].as_array().unwrap().is_empty());
    assert!(shows.as_array().unwrap().iter().any(|row| row["id"] == id));
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while core.calls.lock().unwrap().len() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    {
        let calls = core.calls.lock().unwrap();
        assert_eq!(calls[0].params, json!({"as_profile":null}));
        assert_eq!(calls[1].params["expected_owner"], "dad");
        assert_eq!(
            calls[1].params["edits"]["feeds"][&local_id]["value"]["url"],
            local_url
        );
    }
    core.replies.lock().unwrap().insert(
        "server.podcast_state".into(),
        Outcome::Error(ApiError::new(ErrorCode::Denied, "Denied")),
    );
    pod.data.extras.pending.clear();
    assert_eq!(
        pod.run(list(), &ctx).await.unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(core.calls.lock().unwrap().len(), 3);
}
