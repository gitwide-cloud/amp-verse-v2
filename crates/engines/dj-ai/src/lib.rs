mod intro;
mod planner;
mod queue;
mod source_cache;
use source_cache::SourceCache;
use std::sync::{Arc, Mutex};
type Cache = Arc<Mutex<SourceCache>>;
type PinTask = (std::sync::Weak<Mutex<SourceCache>>, JoinHandle<()>);
#[cfg(test)]
mod tests;
pub mod wire;

use amp_engine_sdk::*;
use async_trait::async_trait;
use queue::Queue;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{collections::VecDeque, time::Duration};
use tokio::task::JoinHandle;
use wire::*;

type Result<T> = std::result::Result<T, ApiError>;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the automatic DJ parameters.")
}
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "This DJ action is not available.")
}
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Automatic DJ could not complete this action.",
    )
}
fn busy() -> ApiError {
    ApiError::new(ErrorCode::Busy, "Wait for the current mix to finish.")
}
fn valid_vibe(style: &str) -> bool {
    static VIBES: std::sync::LazyLock<Vec<Value>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../../ui/app/src/lib/vibes.json"))
            .expect("invalid DJ vibe catalogue")
    });
    VIBES.iter().any(|v| v["id"] == style)
}
fn valid(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
fn parse<T: DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| bad())
}
async fn ask(ctx: &Ctx, engine: &str, method: &str, p: Value) -> Result<Value> {
    match ctx.ask(engine, method, p).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
async fn dj(ctx: &Ctx, method: &str, p: Value) -> Result<Value> {
    ask(ctx, "dj", method, p).await
}
fn source_scope(list: &Value, id: &str, kind: Option<&str>) -> Result<Option<String>> {
    let playlist = &list["playlist"];
    let actual = match playlist["kind"].as_str() {
        None | Some("playlist") if playlist["smart"] == true => "smart",
        value => value.unwrap_or("playlist"),
    };
    // Older shared-list menus used the transport kind ("playlist") for stations.
    // Keep the verified smart scope even for those clients.
    let legacy_station =
        actual == "smart" && playlist["owner"].is_string() && kind == Some("playlist");
    if !matches!(actual, "smart" | "crate" | "playlist")
        || (kind.is_some_and(|k| k != actual) && !legacy_station)
    {
        return Err(bad());
    }
    Ok(list["dj_scope"]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(|s| json!([s, actual, id]).to_string()))
}

async fn check_scope(ctx: &Ctx, scope: &str) -> Result<()> {
    if scope.is_empty() {
        return Ok(());
    }
    let [owner, _, id]: [String; 3] = serde_json::from_str(scope).map_err(|_| denied())?;
    let current = ask(
        ctx,
        "playlists",
        "get",
        json!({"id":id,"dj_scope":true,"scope_only":true}),
    )
    .await?;
    if current["dj_scope"] != owner {
        return Err(denied());
    }
    Ok(())
}

fn local_fields(song: &str, row: &Value) -> Value {
    let p = &row["preparation"];
    json!({"id":song,"dj_pads":row["dj_pads"],"cue_in":p["cue_in"],"cue_out":p["cue_out"],
        "key":p["key"],"bpm":p["bpm"],"energy":p["energy"],"duration":p["duration"],
        "revision":row["analysis_revision"],"offline":row["path"].as_str().is_some_and(|s|!s.is_empty())})
}

async fn track(ctx: &Ctx, song: &str, cache: Option<&Cache>, online: bool) -> Result<Value> {
    // Always recheck access before consulting even an offline cache.
    let row = ask(ctx, "library", "song", json!({"id":song})).await?;
    let scope = cache
        .map(|c| c.lock().map(|c| c.scope.clone()).map_err(|_| failed()))
        .transpose()?
        .unwrap_or_default();
    check_scope(ctx, &scope).await?;
    let revision = json!([
        row["size"],
        row["modified"],
        row["revision"],
        row["analysis_revision"],
        row["dj_pads"],
        row["preparation"]
    ])
    .to_string();
    let cache = cache.filter(|_| !scope.is_empty() || !song.starts_with("server:"));
    if let Some(c) = cache
        && let Some(hit) = c.lock().map_err(|_| failed())?.get(song, &revision)
    {
        return Ok(hit);
    }
    let mut t = local_fields(song, &row);
    if !online {
        return Ok(t);
    }
    if let Ok(fields) = ask(ctx, "genius", "result", json!({"id":song,"ephemeral":true})).await {
        t["confidence"] = fields["bpm"]["confidence"].clone();
        t["manual_override"] = json!(fields["grid"]["source"] == "manual");
        for field in [
            "phrases",
            "bpm",
            "key",
            "energy",
            "beats",
            "downbeats",
            "mix_in",
            "mix_out",
            "sections",
            "duration",
            "grid",
            "beat_offset",
            "bars",
            "key_timeline",
            "vocal_map",
            "vocals",
            "energy_profile",
            "cues",
        ] {
            if let Some(value) = fields[field].get("value").filter(|v| !v.is_null()) {
                t[field] = value.clone();
            }
        }
    }
    check_scope(ctx, &scope).await?;
    if t["downbeats"][0].is_number()
        && let Some(c) = cache
    {
        // A cache write failure cannot interrupt an active deck.
        let _ = c.lock().map_err(|_| failed())?.put(song, &revision, &t);
    }
    Ok(t)
}

fn prefetch(ctx: Ctx, cache: Cache, songs: Vec<String>, need: Vec<String>) -> JoinHandle<()> {
    tokio::spawn(async move {
        if !need.is_empty() {
            let Ok(scope) = cache.lock().map(|c| c.scope.clone()) else {
                return;
            };
            if check_scope(&ctx, &scope).await.is_err() {
                return;
            }
            ctx.ask("genius", "need", json!({"ids":need,"within_s":30}))
                .await;
        }
        for song in songs {
            if let Err(e) = track(&ctx, &song, Some(&cache), true).await
                && e.code == ErrorCode::Denied
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
}

#[derive(Default)]
pub struct DjAi {
    queue: Queue,
    opening: intro::Opening,
    scope: Option<String>,
    cache: Option<Cache>,
    ahead: Option<JoinHandle<()>>,
    pins: std::collections::HashMap<String, PinTask>,
    active: Option<Value>,
    incoming_data: Option<Value>,
    style: String,
    mood_skips: std::collections::HashSet<String>,
    editable_source: Option<String>,
    current_request: bool,
    suspended: Option<String>,
    // A staged deck has no clock, transitions or queue actions until Start.
    prepared: Option<(Start, String)>,
    current: Option<String>,
    remaining: VecDeque<String>,
    on_b: bool,
    manual: bool,
    next: Vec<Transition>,
    timer: Option<JoinHandle<()>>,
    requested: std::collections::HashSet<String>,
    check_deep: Option<tokio::time::Instant>,
    retry_at: Option<tokio::time::Instant>,
    /// Filter shape for each mix (issue 360 Filter block): off, low_pass, high_pass, sweep or echo_out.
    filter: Option<String>,
    /// Hold (issue 360): stay on the song that's playing; no mix is planned until released.
    hold: bool,
}
impl Drop for DjAi {
    fn drop(&mut self) {
        self.cancel_timer();
        self.cancel_ahead();
        self.cancel_pins();
    }
}
impl DjAi {
    fn trick(&self) -> &str {
        self.filter.as_deref().unwrap_or(match self.style.as_str() {
            "hype" => "high_pass",
            "chill" => "low_pass",
            "festival" => "echo_out",
            "mashup" => "sweep",
            _ => "off",
        })
    }
    fn skip_result(&self, params: &Value, request: bool) -> Value {
        if params["dislike"] == true {
            json!({"editable_source":self.editable_source.as_ref().filter(|_| !request && params["song"].is_string())})
        } else {
            Value::Null
        }
    }
    fn cancel_ahead(&mut self) {
        if let Some(task) = self.ahead.take() {
            task.abort();
        }
    }
    fn cancel_pins(&mut self) {
        for (_, (_, task)) in self.pins.drain() {
            task.abort();
        }
    }
    async fn offline(&mut self, ctx: &Ctx, params: &Value, set: bool) -> Result<Value> {
        let id = params["playlist_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(bad)?;
        let list = ask(ctx, "playlists", "get", json!({"id":id,"dj_scope":true})).await?;
        let scope = source_scope(&list, id, params["source_type"].as_str())?.ok_or_else(denied)?;
        let dir = ctx.data_dir();
        self.pins.retain(|_, (_, task)| !task.is_finished());
        if !set {
            return Ok(json!({"offline":SourceCache::is_offline(&dir,&scope),"scope":scope}));
        }
        if params["expected_scope"].as_str() != Some(scope.as_str()) {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "The active profile changed. Check the playlist options again.",
            ));
        }
        let pin = params["offline"].as_bool().ok_or_else(bad)?;
        let cache = self
            .cache
            .as_ref()
            .filter(|_| self.scope.as_deref() == Some(scope.as_str()))
            .cloned();
        if let Some((_, task)) = self.pins.remove(&scope) {
            task.abort();
            let _ = task.await;
        }
        if pin {
            if self.pins.len() >= 2 {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Wait for another offline DJ source to finish.",
                ));
            }
            let songs: Vec<String> = parse(list["song_ids"].clone())?;
            let cache = match cache {
                Some(c) => {
                    c.lock().map_err(|_| failed())?.set_offline(true)?;
                    c
                }
                None => Arc::new(Mutex::new(SourceCache::open(&dir, &scope, true)?)),
            };
            self.pins.insert(
                scope,
                (
                    Arc::downgrade(&cache),
                    prefetch(ctx.clone(), cache, songs, vec![]),
                ),
            );
        } else if let Some(c) = cache {
            c.lock().map_err(|_| failed())?.set_offline(false)?;
        } else {
            SourceCache::unpin(&dir, &scope)?;
        }
        Ok(json!({"offline":pin}))
    }
    fn deck(&self) -> &'static str {
        if self.on_b { "b" } else { "a" }
    }
    fn incoming(&self) -> &'static str {
        if self.on_b { "a" } else { "b" }
    }
    fn plan(&self) -> Value {
        json!(Plan {
            running: self.current.is_some(),
            ready: self.prepared.is_some(),
            manual: self.manual,
            safe_mode: self.next.first().is_some_and(|t| t.safe_mode),
            current: self
                .current
                .clone()
                .or_else(|| self.prepared.as_ref().map(|(_, song)| song.clone())),
            next: if self.hold { vec![] } else { self.next.clone() },
            hold: self.hold
        })
    }
    fn announce(&self, ctx: &Ctx) {
        ctx.announce("dj.ai.plan", self.plan());
    }
    fn cancel_timer(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }
    fn halt(&mut self, ctx: &Ctx, manual: bool) {
        self.prepared = None;
        self.hold = false;
        self.cancel_timer();
        self.cancel_ahead();
        self.incoming_data = None;
        self.opening.cancel(ctx);
        if manual {
            self.suspended = self.current.take();
        } else {
            self.current = None;
            self.suspended = None;
            self.remaining.clear();
            self.opening = Default::default();
            self.active = None;
            self.scope = None;
            self.cache = None;
        }
        self.next.clear();
        self.manual = manual;
        self.requested.clear();
        self.check_deep = None;
        self.retry_at = None;
        self.announce(ctx);
    }
    fn monitor(&mut self, ctx: Ctx) {
        self.cancel_timer();
        self.timer = Some(tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if let Outcome::Error(e) = ctx.ask("dj.ai", "tick", json!({})).await
                    && matches!(e.code, ErrorCode::NotInstalled | ErrorCode::Denied)
                {
                    break;
                }
            }
        }));
    }
    async fn check_prepared(&mut self, ctx: &Ctx) -> Result<()> {
        self.check_session(ctx).await?;
        let Some((_, song)) = self.prepared.as_ref() else {
            return Err(bad());
        };
        let state = dj(ctx, "state", json!({})).await?;
        if state["manual"] != false
            || state["transitioning"] == true
            || state["scheduled"] == true
            || state["a"]["playing"] != false
            || state["b"]["playing"] != false
            || state["a"]["song"].as_str() != Some(song.as_str())
        {
            self.halt(ctx, false);
            return Err(ApiError::new(
                ErrorCode::Busy,
                "The prepared deck changed. Load the mix again.",
            ));
        }
        Ok(())
    }
    async fn begin(&mut self, ctx: &Ctx, p: Start) -> Result<Value> {
        if p.playlist_id.is_empty() || !valid_vibe(&p.energy_style) {
            return Err(bad());
        }
        if let Some((loaded, _)) = &self.prepared {
            if loaded.playlist_id == p.playlist_id
                && loaded.as_profile == p.as_profile
                && loaded.source_type == p.source_type
                && loaded.mood_skips == p.mood_skips
            {
                self.check_prepared(ctx).await?;
                self.style = p.energy_style;
                if p.prepare_only == Some(true) {
                    return Ok(self.plan());
                }
                let (_, song) = self.prepared.take().ok_or_else(bad)?;
                return self.play_loaded(ctx, song).await;
            }
            self.end(ctx).await?;
        }
        let list = ask(
            ctx,
            "playlists",
            "get",
            json!({"id":p.playlist_id,"dj_scope":true,"as_profile":p.as_profile}),
        )
        .await?;
        let scope = source_scope(&list, &p.playlist_id, p.source_type.as_deref())?;
        let mut songs: VecDeque<String> = parse(list["song_ids"].clone())?;
        // An explicit station shuffle takes precedence over a saved opening.
        if list["station"]["start"]["type"] == "Shuffle" && songs.len() > 1 {
            let offset = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos() as usize
                % songs.len();
            songs.rotate_left(offset);
        }
        let mut opening = intro::Opening::new(
            list["dj_scope"].as_str().unwrap_or_default(),
            songs.iter().any(|s| s.starts_with("server:")),
        );
        if let Some(key) = &scope {
            opening.restore(
                ctx,
                key,
                &mut songs,
                &p.energy_style,
                list["station"]["start"]["type"] == "Shuffle",
            );
        }
        let skipped: std::collections::HashSet<_> =
            p.mood_skips.iter().flatten().cloned().collect();
        if let Some(i) = songs.iter().position(|id| !skipped.contains(id))
            && i > 0
        {
            songs.swap(0, i);
        }
        let mut first = songs.pop_front().ok_or_else(|| {
            if list["playlist"]["kind"] == "smart" || list["playlist"]["smart"] == true {
                ApiError::new(
                    ErrorCode::NotFound,
                    "No songs matched this station. Check its sources and filters.",
                )
            } else {
                bad()
            }
        })?;
        if self.current.is_some() {
            self.end(ctx).await?;
        }
        dj(ctx, "set_auto", json!({"on":true})).await?;
        self.on_b = false;
        self.suspended = None;
        self.active = None;
        self.current_request = false;
        self.editable_source = (p.as_profile.is_none()
            && !p.playlist_id.starts_with("circle:")
            && list["read_only"] != true
            && list["playlist"]["owner"].is_null()
            && list["playlist"]["id"] == p.playlist_id
            && matches!(
                list["playlist"]["kind"].as_str(),
                Some("playlist" | "smart") | None
            )
            && p.source_type.as_deref() != Some("crate"))
        .then(|| p.playlist_id.clone());
        self.mood_skips = skipped;
        self.opening = opening;
        self.scope = scope;
        let dir = ctx.data_dir();
        self.cache = self
            .scope
            .as_ref()
            .and_then(|key| {
                self.pins
                    .get(key)
                    .and_then(|(cache, _)| cache.upgrade())
                    .or_else(|| {
                        SourceCache::open(&dir, key, SourceCache::is_offline(&dir, key))
                            .ok()
                            .map(|c| Arc::new(Mutex::new(c)))
                    })
            })
            .or_else(|| {
                SourceCache::open(&dir, "", false)
                    .ok()
                    .map(|c| Arc::new(Mutex::new(c)))
            });
        self.remaining = songs;
        self.manual = false;
        self.style.clone_from(&p.energy_style);
        let result = async {
            loop {
                match dj(ctx, "load", json!({"deck":"a","song":first,"prepare_vocals":matches!(self.style.as_str(),"festival"|"mashup")})).await {
                    Ok(_) => break,
                    Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::Failed) => {
                        first = self.remaining.pop_front().ok_or(e)?;
                    }
                    Err(e) => return Err(e),
                }
            }
            self.check_session(ctx).await
        }
        .await;
        if let Err(e) = result {
            let _ = dj(ctx, "set_auto", json!({"on":false})).await;
            self.halt(ctx, false);
            return Err(e);
        }
        if p.prepare_only == Some(true) {
            self.prepared = Some((p, first));
            if let Err(error) = self.check_prepared(ctx).await {
                if self.prepared.is_some() {
                    let _ = dj(ctx, "set_auto", json!({"on":false})).await;
                    self.halt(ctx, false);
                }
                return Err(error);
            }
            self.announce(ctx);
            return Ok(self.plan());
        }
        self.play_loaded(ctx, first).await
    }
    async fn play_loaded(&mut self, ctx: &Ctx, song: String) -> Result<Value> {
        self.current = Some(song);
        let result = async {
            let mut play = json!({"deck":"a"});
            if self.style == "festival"
                && let Ok(row) = track(
                    ctx,
                    self.current.as_deref().ok_or_else(bad)?,
                    self.cache.as_ref(),
                    false,
                )
                .await
                && let Some(cue) = planner::festival_opening(&row)
            {
                play["cue_seconds"] = json!(cue);
            }
            dj(ctx, "play", play).await?;
            if self.scope.is_some() {
                self.build_intro(ctx).await?;
                // Let the first deck play before the next load crosses the Android bridge.
                self.retry_at = Some(tokio::time::Instant::now());
                self.announce(ctx);
                Ok(())
            } else {
                self.schedule(ctx, false).await
            }
        }
        .await;
        if let Err(e) = result {
            let _ = dj(ctx, "set_auto", json!({"on":false})).await;
            self.halt(ctx, false);
            return Err(e);
        }
        if self.current.is_some() {
            self.monitor(ctx.clone());
        }
        Ok(self.plan())
    }
    async fn resume(&mut self, ctx: &Ctx) -> Result<Value> {
        let song = self.suspended.as_ref().ok_or_else(bad)?;
        let state = dj(ctx, "state", json!({})).await?;
        if state["transitioning"] == true {
            return Err(busy());
        }
        let active = |deck: &str| state[deck]["playing"] == true;
        let deck = match (active("a"), active("b")) {
            (true, false) => "a",
            (false, true) => "b",
            _ => return Err(busy()),
        };
        if state[deck]["song"].as_str() != Some(song.as_str()) {
            return Err(bad());
        }
        dj(ctx, "set_auto", json!({"on":true})).await?;
        self.on_b = deck == "b";
        self.current = self.suspended.take();
        self.manual = false;
        if let Err(e) = self.schedule(ctx, false).await {
            let _ = dj(ctx, "set_auto", json!({"on":false})).await;
            if self.current.is_some() {
                self.halt(ctx, true);
            }
            return Err(e);
        }
        self.monitor(ctx.clone());
        Ok(self.plan())
    }
    async fn end(&mut self, ctx: &Ctx) -> Result<()> {
        if self.current.is_some() || self.prepared.is_some() {
            dj(ctx, "set_auto", json!({"on":false})).await?;
        }
        self.halt(ctx, false);
        Ok(())
    }
    async fn check_session(&mut self, ctx: &Ctx) -> Result<()> {
        if let Some(scope) = &self.scope
            && let Err(e) = check_scope(ctx, scope).await
        {
            if e.code == ErrorCode::Denied {
                self.halt(ctx, false);
                self.cancel_pins();
                let _ = dj(ctx, "set_auto", json!({"on":false})).await;
            }
            return Err(e);
        }
        Ok(())
    }
    async fn state(&mut self, ctx: &Ctx) -> Result<Value> {
        self.check_session(ctx).await?;
        let state = dj(ctx, "state", json!({})).await?;
        if state["manual"] != false {
            self.halt(ctx, true);
            return Err(denied());
        }
        Ok(state)
    }
    async fn schedule(&mut self, ctx: &Ctx, immediate: bool) -> Result<()> {
        let state = self.state(ctx).await?;
        if state["transitioning"] == true {
            return Err(busy());
        }
        self.cancel_ahead();
        if self.hold && !immediate {
            if state["scheduled"] == true {
                dj(ctx, "cancel_transition", json!({})).await?;
            }
            return Ok(());
        }
        let current = self.current.as_deref().ok_or_else(bad)?;
        let direct = self.opening.online && self.scope.is_none();
        let mut track_now = match self.active.as_ref().filter(|v| v["id"] == current) {
            Some(snapshot) => snapshot.clone(),
            None => track(ctx, current, self.cache.as_ref(), direct).await?,
        };
        self.active = Some(track_now.clone());
        track_now["position"] = state[self.deck()]["seconds"].clone();
        for k in ["duration", "bpm"] {
            if state[self.deck()][k].as_f64().is_some_and(|n| n > 0.) {
                track_now[k] = state[self.deck()][k].clone();
            }
        }
        let (upcoming, requests, next) = loop {
            let mut upcoming = vec![];
            let mut requests = vec![];
            let skipped = |id: &&String| self.mood_skips.contains(*id);
            for id in self
                .remaining
                .iter()
                .filter(|id| !skipped(id))
                .chain(self.remaining.iter().filter(skipped))
                .take(intro::LOOKAHEAD)
            {
                if upcoming.is_empty() {
                    if let Ok(t) = track(ctx, id, self.cache.as_ref(), direct).await {
                        upcoming.push(t);
                    }
                } else {
                    // A preview needs only the ID. Hydrate distant tracks after arming the decks.
                    upcoming.push(
                        self.opening
                            .rows
                            .iter()
                            .find(|r| r["id"] == id.as_str())
                            .cloned()
                            .unwrap_or_else(|| json!({"id":id})),
                    );
                }
            }
            for r in &self.queue.pending {
                if let Ok(mut t) = track(ctx, &r.song, self.cache.as_ref(), direct).await {
                    t["request"] = json!(r.id);
                    t["play_next"] = json!(Some(&r.id) == self.queue.next.as_ref());
                    requests.push(t);
                }
            }
            let mut next: Vec<Transition> =
                planner::plan(&track_now, &upcoming, &requests, &self.style)
                    .into_iter()
                    .take(intro::LOOKAHEAD)
                    .enumerate()
                    .map(|(index, mut item)| {
                        item["deck"] = json!(if index % 2 == 0 {
                            self.incoming()
                        } else {
                            self.deck()
                        });
                        item["handoff"] = json!(match self.trick() {
                            "sweep" => "Sweep",
                            "low_pass" => "Low pass",
                            "high_pass" => "High pass",
                            "echo_out" => "Echo out",
                            _ if item["safe_mode"] == true => "Safe fade",
                            _ => "Fade",
                        });
                        parse(item)
                    })
                    .collect::<Result<_>>()?;
            if let Some(t) = next.first_mut() {
                if immediate {
                    t.at_seconds = 0.;
                }
                if state[self.incoming()]["song"] != t.song
                    && let Err(error) =
                        dj(ctx, "load", json!({"deck":self.incoming(),"song":t.song,"prepare_vocals":matches!(self.style.as_str(),"festival"|"mashup")})).await
                {
                    // One unusable playlist file must not stop a healthy playing deck.
                    // Preserve guest requests, permission failures and transient retries.
                    if t.request.is_some()
                        || !matches!(error.code, ErrorCode::NotFound | ErrorCode::Failed)
                    {
                        return Err(error);
                    }
                    let before = self.remaining.len();
                    self.remaining.retain(|id| id != &t.song);
                    if self.remaining.len() == before {
                        return Err(error);
                    }
                    continue;
                }
                if let Some(scope) = &self.scope {
                    check_scope(ctx, scope).await?;
                }
                dj(
                    ctx,
                    "transition",
                    json!({"deck":self.incoming(),"at_seconds":t.at_seconds,
                "duration":t.duration,"cue_seconds":t.cue_seconds,
                "filter":self.trick(),"blend":self.style}),
                )
                .await?;
            } else if state["scheduled"] == true {
                dj(ctx, "cancel_transition", json!({})).await?;
            }
            break (upcoming, requests, next);
        };
        self.incoming_data = next
            .first()
            .and_then(|n| {
                upcoming
                    .iter()
                    .chain(requests.iter())
                    .find(|t| t["id"] == n.song)
            })
            .cloned();
        let mut missing = Vec::new();
        for t in std::iter::once(&track_now)
            .chain(upcoming.iter().take(1))
            .chain(requests.iter())
        {
            if let Some(song) = t["id"].as_str()
                && (song == current || next.iter().any(|entry| entry.song == song))
                && !t["downbeats"][0].is_number()
                && direct
                && self.requested.insert(song.to_owned())
            {
                missing.push(song);
            }
        }
        self.check_deep = next
            .first()
            .filter(|t| t.safe_mode && !immediate)
            .map(|_| tokio::time::Instant::now() + Duration::from_secs(5));
        if !missing.is_empty() {
            let left = next.first().map_or(30., |t| {
                t.at_seconds - track_now["position"].as_f64().unwrap_or_default()
            });
            let _ = ctx
                .ask(
                    "genius",
                    "need",
                    json!({"ids":missing,"within_s":left.max(1.).floor() as u32}),
                )
                .await;
        }
        self.next = next;
        self.start_analysis(ctx);
        self.warm_audio(ctx).await;
        self.retry_at = None;
        self.announce(ctx);
        Ok(())
    }
    async fn advance(&mut self, ctx: &Ctx) -> Result<()> {
        if self.current.is_none() {
            return Ok(());
        }
        let state = self.state(ctx).await?;
        self.poll_audio(ctx).await;
        if self.opening.online
            && state["scheduled"] == true
            && state["transitioning"] != true
            && self
                .check_deep
                .is_some_and(|time| tokio::time::Instant::now() >= time)
            && let Some(t) = self.next.first()
            && t.at_seconds - state[self.deck()]["seconds"].as_f64().unwrap_or_default() > 10.
        {
            self.check_deep = Some(tokio::time::Instant::now() + Duration::from_secs(5));
            let mut ready = true;
            for id in [self.current.as_deref().ok_or_else(bad)?, &t.song] {
                if !matches!(track(ctx,id,self.cache.as_ref(),self.scope.is_none()).await, Ok(v) if v["downbeats"][0].is_number())
                {
                    ready = false;
                    break;
                }
            }
            if !ready
                && self.ahead.as_ref().is_some_and(|task| task.is_finished())
                && self.scope.is_some()
            {
                self.start_analysis(ctx);
            }
            if ready {
                // Only upgrade a provisional plan before the final ten seconds.
                self.active = None;
                return self.schedule(ctx, false).await;
            }
        }
        if state["transitioning"] == true || state["scheduled"] == true {
            return Ok(());
        }
        if let Some(done) = self.next.first().filter(|t| {
            state[self.incoming()]["song"] == t.song && state[self.incoming()]["playing"] == true
        }) {
            if let Some(id) = &done.request {
                let mut q = self.queue.clone();
                q.remove(id);
                q.save(ctx)?;
                self.queue = q;
            } else if let Some(i) = self.remaining.iter().position(|s| *s == done.song) {
                self.remaining.remove(i);
            }
            self.current_request = done.request.is_some();
            self.current = Some(done.song.clone());
            self.active = self.incoming_data.take();
            self.on_b = !self.on_b;
            self.next.clear();
            return self.prepare_following(ctx).await;
        }
        if state[self.deck()]["playing"] == false {
            return self.end(ctx).await;
        }
        if self
            .retry_at
            .is_none_or(|retry| tokio::time::Instant::now() >= retry)
            && (!self.next.is_empty() || self.retry_at.is_some())
        {
            self.prepare_following(ctx).await?;
        }
        Ok(())
    }
    async fn prepare_following(&mut self, ctx: &Ctx) -> Result<()> {
        // A transient load failure after a handoff must not strand the new deck.
        let result = self.schedule(ctx, false).await;
        if result.is_err() && self.current.is_some() {
            self.retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(2));
        }
        result
    }
    async fn queue_action(&mut self, ctx: &Ctx, method: &str, params: Value) -> Result<Value> {
        let mut queue = self.queue.clone();
        let mut result = Value::Null;
        match method {
            "add_request" => {
                let request: AddRequest = parse(params)?;
                if !valid(&request.song) || !valid(&request.from) {
                    return Err(bad());
                }
                ask(ctx, "library", "song", json!({"id":request.song})).await?;
                result = json!(queue.add(request)?);
            }
            "block" => {
                let Block { guest } = parse(params)?;
                if !valid(&guest) {
                    return Err(bad());
                }
                queue.block(guest);
            }
            "play_next" | "mix_now" | "remove_request" => {
                let SelectRequest { request } = parse(params)?;
                if !queue.pending.iter().any(|r| r.id == request) {
                    return Err(ApiError::new(
                        ErrorCode::NotFound,
                        "This request is no longer waiting.",
                    ));
                }
                if method == "remove_request" {
                    queue.remove(&request);
                } else {
                    queue.next = Some(request);
                }
            }
            _ => {
                return Err(ApiError::new(
                    ErrorCode::NotImplemented,
                    "Unknown automatic DJ method.",
                ));
            }
        }
        queue.save(ctx)?;
        self.queue = queue;
        if self.current.is_some() {
            match self.schedule(ctx, method == "mix_now").await {
                Err(e) if !self.manual && e.code != ErrorCode::Busy => return Err(e),
                _ => (),
            }
        }
        Ok(result)
    }
    async fn run(&mut self, ctx: &Ctx, req: Request) -> Result<Value> {
        if req.method == "tick" {
            if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="dj.ai") {
                return Err(denied());
            }
            self.advance(ctx).await?;
            return Ok(Value::Null);
        }
        if !matches!(&req.origin, Origin::LocalUi)
            && !matches!(&req.origin,Origin::Engine{engine} if matches!(engine.as_str(),"remote"|"discord"|"companion"))
        {
            return Err(denied());
        }
        match req.method.as_str() {
            "offline_status" | "set_offline" if matches!(req.origin, Origin::LocalUi) => {
                self.offline(ctx, &req.params, req.method == "set_offline")
                    .await
            }
            "offline_status" | "set_offline" => Err(denied()),
            "resume" => self.resume(ctx).await,
            "start" => self.begin(ctx, parse(req.params)?).await,
            "stop" => {
                self.end(ctx).await?;
                Ok(Value::Null)
            }
            "skip" => {
                if let Some(song) = req.params.get("song") {
                    self.check_session(ctx).await?;
                    if self.manual
                        || self.current.as_deref() != Some(song.as_str().ok_or_else(bad)?)
                    {
                        return Err(busy());
                    }
                }
                if self.current.is_none() {
                    return Err(bad());
                }
                let result = self.skip_result(&req.params, self.current_request);
                if self.next.is_empty() {
                    self.end(ctx).await?;
                } else {
                    self.schedule(ctx, true).await?;
                }
                Ok(result)
            }
            "plan" => {
                if self.prepared.is_some() {
                    self.check_prepared(ctx).await?;
                } else {
                    self.check_session(ctx).await?;
                }
                Ok(self.plan())
            }
            "requests" => Ok(json!(self.queue.pending)),
            "set_filter" => {
                let f = req.params["filter"].as_str().ok_or_else(bad)?;
                if !matches!(
                    f,
                    "auto" | "off" | "low_pass" | "high_pass" | "sweep" | "echo_out"
                ) {
                    return Err(bad());
                }
                let prior = self.filter.take();
                self.filter = (f != "auto").then(|| f.to_string());
                if self.current.is_some()
                    && !self.manual
                    && let Err(e) = self.schedule(ctx, false).await
                    && e.code != ErrorCode::Busy
                {
                    self.filter = prior;
                    return Err(e);
                }
                self.announce(ctx);
                Ok(json!({"filter":f}))
            }
            "filter" => Ok(json!({"filter":self.filter.as_deref().unwrap_or("auto")})),
            "hold" => {
                let on = req.params["on"].as_bool().ok_or_else(bad)?;
                let previous = self.hold;
                self.hold = on;
                if self.current.is_some()
                    && !self.manual
                    && let Err(error) = self.schedule(ctx, false).await
                {
                    if self.current.is_some() {
                        self.hold = previous;
                    }
                    return Err(error);
                }
                self.announce(ctx);
                Ok(json!({"hold":on}))
            }
            "set_vibe" => {
                self.check_session(ctx).await?;
                let style = req.params["energy_style"].as_str().ok_or_else(bad)?;
                if self.manual || self.current.is_none() || !valid_vibe(style) {
                    return Err(bad());
                }
                let old_skips = if let Some(ids) = req.params.get("mood_skips") {
                    Some(std::mem::replace(&mut self.mood_skips, parse(ids.clone())?))
                } else {
                    None
                };
                let previous = std::mem::replace(&mut self.style, style.into());
                if let Err(error) = self.schedule(ctx, false).await {
                    // An in-flight transition owns its decks. The next plan uses the new style.
                    if error.code != ErrorCode::Busy {
                        self.style = previous;
                        if let Some(old) = old_skips {
                            self.mood_skips = old;
                        }
                        return Err(error);
                    }
                }
                self.announce(ctx);
                Ok(self.plan())
            }
            "skip_next" => {
                // Legacy callers skip the next song. Review rows also identify the expected song.
                self.check_session(ctx).await?;
                if self.current.is_none() || self.manual || self.hold {
                    return Err(bad());
                }
                let index = match (req.params.get("index"), req.params.get("song")) {
                    (None, None) => 0,
                    (Some(index), Some(Value::String(song))) => {
                        let index = index
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or_else(bad)?;
                        if self.next.get(index).is_none_or(|entry| entry.song != *song) {
                            return Err(busy());
                        }
                        index
                    }
                    _ => return Err(bad()),
                };
                let lined_up = self.next.get(index).ok_or_else(bad)?;
                if let Some(id) = &lined_up.request {
                    let mut queue = self.queue.clone();
                    queue.remove(id);
                    queue.save(ctx)?;
                    let previous = std::mem::replace(&mut self.queue, queue);
                    if let Err(error) = self.schedule(ctx, false).await {
                        self.queue = previous;
                        self.queue.save(ctx)?;
                        return Err(error);
                    }
                    return Ok(self.skip_result(&req.params, true));
                }
                let pos = self
                    .remaining
                    .iter()
                    .enumerate()
                    .filter(|(_, song)| **song == lined_up.song)
                    .nth(
                        self.next[..index]
                            .iter()
                            .filter(|entry| entry.request.is_none() && entry.song == lined_up.song)
                            .count(),
                    )
                    .map(|(pos, _)| pos)
                    .ok_or_else(bad)?;
                let skipped = self.remaining.remove(pos).ok_or_else(bad)?;
                if let Err(error) = self.schedule(ctx, false).await {
                    if self.current.is_some() || self.suspended.is_some() {
                        self.remaining.insert(pos, skipped);
                    }
                    return Err(error);
                }
                self.announce(ctx);
                Ok(self.skip_result(&req.params, false))
            }
            m => self.queue_action(ctx, m, req.params).await,
        }
    }
}
#[async_trait]
impl Engine for DjAi {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "dj.ai".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "start",
                "resume",
                "set_offline",
                "offline_status",
                "stop",
                "skip",
                "plan",
                "requests",
                "add_request",
                "play_next",
                "mix_now",
                "remove_request",
                "block",
                "set_filter",
                "filter",
                "hold",
                "skip_next",
                "set_vibe",
                "tick",
            ]
            .into_iter()
            .map(|name| MethodSpec {
                allowed: if name == "tick" {
                    vec![OriginKind::Engine]
                } else if matches!(name, "set_offline" | "offline_status") {
                    vec![OriginKind::LocalUi]
                } else {
                    vec![OriginKind::LocalUi, OriginKind::Engine]
                },
                timeout_ms: 120000,
                ..MethodSpec::local(name)
            })
            .collect(),
            topics: vec!["dj.ai.plan".into(), "dj.ai.requests".into()],
            module: Some("dj".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: ["dj", "library", "playlists"]
                .into_iter()
                .map(|s| s.parse().unwrap())
                .collect(),
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<()> {
        self.queue = Queue::load(&ctx.data_dir())?;
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match self.run(ctx, req).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.prepared = None;
        self.cancel_timer();
        self.cancel_ahead();
        self.cancel_pins();
        self.cache = None;
        self.scope = None;
        self.active = None;
        self.incoming_data = None;
    }
}
