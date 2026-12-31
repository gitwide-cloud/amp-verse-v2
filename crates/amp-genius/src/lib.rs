#[path = "../../audio_id.rs"]
mod audio_id;
pub use audio_id::{AudioId, Match, match_audio};
mod assist;
mod learning;
mod sharing;
mod transfer;
mod vault;
pub mod wire;
mod work;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::PathBuf};
use wire::Priority;
type Result<T> = std::result::Result<T, ApiError>;
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Genius could not complete this operation.",
    )
}
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the Genius parameters.")
}
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "This action is unavailable here.")
}
fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| bad())
}
async fn ask(ctx: &Ctx, e: &str, m: &str, p: Value) -> Result<Value> {
    match ctx.ask(e, m, p).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Server,
    Desktop,
    Phone,
}
pub struct Genius {
    role: Role,
    db: Option<learning::Db>,
    jobs: Vec<wire::Job>,
    offer_offset: usize,
    assisting: Option<String>,
    checkout_backoff: BTreeMap<String, (u8, tokio::time::Instant)>,
    task: Option<tokio::task::JoinHandle<()>>,
    serial: u64,
    inputs: BTreeMap<String, transfer::Input>,
    phone_done: usize,
    phone_uploads: std::collections::HashSet<String>,
    phone_progress: transfer::Progress,
    key_watch: Option<sharing::Watch>,
    paused: bool,
    live: bool,
    paired: bool,
}
impl Drop for Genius {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort()
        }
    }
}
#[async_trait::async_trait]
impl Engine for Genius {
    fn manifest(&self) -> Manifest {
        let mut deps = vec!["library".parse().unwrap()];
        if self.role != Role::Phone {
            deps.extend(["quick", "deep"].map(|s| s.parse::<EngineId>().unwrap()))
        }
        Manifest {
            id: "genius".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            module: Some("library".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: deps,
            topics: ["progress", "done", "relearned", "needs_check"]
                .map(|s| format!("genius.{s}"))
                .to_vec(),
            methods: [
                "queue",
                "analyze",
                "need",
                "cancel",
                "result",
                "edit_analysis",
                "preview_tags",
                "analysis_center",
                "deep_analysis",
                "set_key",
                "set_grid",
                "set_tags",
                "accept_id",
                "reject_id",
                "identify_by_sound",
                "feedback",
                "recheck",
                "learning.status",
                "setup",
                "setup_status",
                "undo",
                "relay",
                "set_live",
                "complete",
                "upload",
                "expire_input",
                "key_sync","key_exchange","assist",
            ]
            .into_iter()
            .map(|m| {
                let mut spec = MethodSpec::local(m);
                if m == "result" {
                    spec.allowed.push(OriginKind::Addon);
                    spec.permission=Some("genius.read".into());
                    spec.addon_doc=Some(AddonDoc{
                        params:json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}}),
                        reply:json!({"type":"object"}),
                        params_example:json!({"id":"example"}),
                        reply_example:json!({"bpm":{"value":120}}),
                    });
                }
                spec.timeout_ms = 125000;
                match m {
                    "relay" | "set_live" | "complete" => spec.allowed = vec![OriginKind::Engine],
                    "upload"=>spec.allowed=vec![OriginKind::PairedDevice],
                    "assist"|"expire_input"|"key_sync"|"key_exchange"=>spec.allowed=vec![OriginKind::Engine],
                    "setup"=>spec.allowed.push(OriginKind::Engine),
                    "setup_status"=>spec.allowed.push(OriginKind::PairedDevice),
                    "undo" => {}
                    _ => spec.allowed.push(OriginKind::Engine),
                }
                if matches!(
                    m,
                    "result"
                        | "analyze"
                        | "need"
                        | "queue"
                        | "cancel"
                        | "set_key"
                        | "set_tags"
                        | "set_grid"
                        | "accept_id"
                        | "reject_id"
                        | "feedback"
                        | "learning.status"
                        | "identify_by_sound"
                ) {
                    spec.allowed.push(OriginKind::PairedDevice)
                }
                spec
            })
            .collect(),
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<()> {
        fs::create_dir_all(ctx.data_dir()).map_err(|_| failed())?;
        if self.role == Role::Server {
            transfer::clean_interrupted(&ctx.data_dir())?;
        }
        self.db = Some(learning::Db::open(&ctx.data_dir())?);
        self.paired = ctx.settings().get()["paired"] == true;
        if self.role == Role::Desktop {
            self.key_watch = Some(sharing::watch(&ctx));
        }
        Ok(())
    }
    async fn stop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort()
        }
        self.jobs.clear();
        self.assisting = None;
        self.checkout_backoff.clear();
        self.phone_uploads.clear();
        self.inputs.clear();
        self.key_watch = None;
        self.db = None
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        let result = self.dispatch(r, ctx).await;
        if self
            .assisting
            .as_ref()
            .is_some_and(|id| !self.jobs.iter().any(|j| &j.id == id))
        {
            self.assisting = None;
        }
        if self.task.is_some()
            && self.jobs.len() > 1
            && self.jobs[0].stage == "deep"
            && (self.jobs[1].priority as u8) < self.jobs[0].priority as u8
        {
            self.interrupt(ctx).await;
            self.jobs.sort_by_key(|j| j.priority as u8);
        }
        self.schedule(ctx);
        match result {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
}
impl Genius {
    pub fn new(role: Role) -> Self {
        Self {
            role,
            db: None,
            jobs: vec![],
            offer_offset: 0,
            assisting: None,
            checkout_backoff: Default::default(),
            task: None,
            serial: 0,
            inputs: BTreeMap::new(),
            phone_done: 0,
            phone_uploads: Default::default(),
            phone_progress: Default::default(),
            key_watch: None,
            paused: false,
            live: false,
            paired: false,
        }
    }
    fn db(&mut self) -> Result<&mut learning::Db> {
        self.db.as_mut().ok_or_else(failed)
    }
    fn insert_next(&mut self, job: wire::Job) {
        let first = usize::from(self.task.is_some());
        let deck = self.jobs[first..]
            .iter()
            .take_while(|j| matches!(j.priority, Priority::Deck))
            .count();
        self.jobs.insert(first + deck, job);
    }
    fn enqueue(&mut self, ids: Vec<String>, priority: Priority) -> Result<Value> {
        if ids.len() > 50000 || ids.iter().any(|s| s.trim().is_empty() || s.len() > 512) {
            return Err(bad());
        }
        let mut positions: std::collections::HashMap<_, _> = self
            .jobs
            .iter()
            .enumerate()
            .map(|(i, j)| (j.id.clone(), i))
            .collect();
        for id in ids {
            if let Some(&i) = positions.get(&id) {
                let j = &mut self.jobs[i];
                if (priority as u8) < j.priority as u8 {
                    j.priority = priority
                }
            } else {
                positions.insert(id.clone(), self.jobs.len());
                self.jobs.push(wire::Job {
                    id,
                    priority,
                    stage: "quick".into(),
                })
            }
        }
        self.jobs[usize::from(self.task.is_some())..].sort_by_key(|j| j.priority as u8);
        Ok(json!({"queued":self.jobs.len()}))
    }
    async fn dispatch(&mut self, r: Request, ctx: &Ctx) -> Result<Value> {
        if matches!(r.origin, Origin::PairedDevice { .. }) && self.role != Role::Server {
            return Err(denied());
        }
        let p = r.params;
        let m = r.method.as_str();
        let caller = match &r.origin {
            Origin::Engine { engine } => engine.as_str(),
            _ => "",
        };
        if let Origin::PairedDevice { device } = &r.origin
            && p["audio"].is_object()
        {
            return self.input(ctx, device, m, &p);
        }
        if p["id"].as_str().is_some_and(transfer::uploaded) && m != "expire_input"
            || p["ids"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|v| v.as_str().is_some_and(transfer::uploaded))
            })
        {
            return Err(denied());
        }
        match m {
            "analysis_center" => {
                if !matches!(r.origin, Origin::LocalUi) {
                    return Err(denied());
                }
                match p["action"].as_str().unwrap_or("status") {
                    "status" => {
                        let active = self.task.is_some();
                        let mut current = if active {
                            json!(self.jobs.first())
                        } else {
                            Value::Null
                        };
                        if active && self.role == Role::Phone {
                            self.phone_progress.overlay(&mut current);
                        }
                        return Ok(
                            json!({"paused":self.paused,"current":current,"jobs":self.jobs}),
                        );
                    }
                    "pause" => {
                        self.paused = true;
                        if self
                            .jobs
                            .first()
                            .is_some_and(|j| !matches!(j.priority, Priority::Deck))
                        {
                            self.interrupt(ctx).await;
                        }
                    }
                    "resume" => self.paused = false,
                    "next" | "later" | "remove" => {
                        let id = p["id"].as_str().ok_or_else(bad)?;
                        let i = self.jobs.iter().position(|j| j.id == id).ok_or_else(bad)?;
                        if i < usize::from(self.task.is_some())
                            || matches!(self.jobs[i].priority, Priority::Deck)
                        {
                            return Err(ApiError::new(
                                ErrorCode::Denied,
                                "This track is already in use.",
                            ));
                        }
                        let mut job = self.jobs.remove(i);
                        if p["action"] == "remove" {
                            self.phone_uploads.remove(id);
                            self.checkout_backoff.remove(id);
                        } else if p["action"] == "later" {
                            job.priority = Priority::Normal;
                            self.jobs.push(job);
                        } else {
                            job.priority = Priority::Playlist;
                            self.insert_next(job);
                        }
                    }
                    _ => return Err(bad()),
                }
                return Ok(json!(true));
            }
            "preview_tags" | "deep_analysis" | "edit_analysis" => {
                if !matches!(r.origin, Origin::LocalUi) {
                    return Err(denied());
                }
                let id = p["id"].as_str().filter(|v| !v.is_empty()).ok_or_else(bad)?;
                if m == "preview_tags" {
                    if ctx.settings().get()["online"] != true {
                        return Err(ApiError::new(
                            ErrorCode::Denied,
                            "Enable online identification in Genius settings first.",
                        ));
                    }
                    return work::identify(ctx, self.role, id, &Value::Null, false).await;
                }
                if m == "deep_analysis" {
                    let next = p["next"] == true;
                    let ready = self.role != Role::Phone
                        && self.db()?.read(id)?["bpm"]["value"].is_number();
                    if self.task.is_some() && self.jobs.first().is_some_and(|j| j.id == id) {
                        return Err(ApiError::new(
                            ErrorCode::BadParams,
                            "This song is already being analyzed.",
                        ));
                    }
                    let upload = if self.role == Role::Phone && catalog_id(id)?.is_none() {
                        let flags = ask(ctx, "server", "has_songs", json!({"ids":[id]})).await?;
                        !flags[0].as_bool().ok_or_else(failed)?
                    } else {
                        false
                    };
                    let queued = self.enqueue(
                        vec![id.to_owned()],
                        if next {
                            Priority::Playlist
                        } else {
                            Priority::Normal
                        },
                    )?;
                    let pos = self.jobs.iter().position(|j| j.id == id).ok_or_else(bad)?;
                    let job = &mut self.jobs[pos];
                    if self.role == Role::Phone {
                        if upload {
                            self.phone_uploads.insert(id.to_owned());
                        }
                        job.stage = "queued".into();
                    } else if ready {
                        job.stage = "deep".into();
                    }
                    if next && !matches!(job.priority, Priority::Deck) {
                        let job = self.jobs.remove(pos);
                        self.insert_next(job);
                    }
                    return Ok(queued);
                }
                return self.edit_analysis(ctx, id, &p).await;
            }
            "assist" => return self.assist(caller, &p),
            "key_exchange" if caller == "server" && self.role == Role::Server => {
                return sharing::exchange(ctx, &p).await;
            }
            "key_sync" if caller == "genius" && self.role == Role::Desktop => {
                sharing::sync(ctx).await?;
                return Ok(Value::Null);
            }
            "key_sync" | "key_exchange" => return Err(denied()),
            "expire_input" if caller == "genius" => {
                return Ok(json!(self.expire(p["id"].as_str().ok_or_else(bad)?)));
            }
            "complete" => {
                if caller != "genius" {
                    return Err(denied());
                }
                return self.complete(ctx, p).await;
            }
            "set_live" => {
                if !matches!(caller, "dj" | "dj.ai") {
                    return Err(denied());
                }
                self.live = p["live"].as_bool().ok_or_else(bad)?;
                if self.live
                    && self
                        .jobs
                        .first()
                        .is_some_and(|j| j.stage == "deep" && !matches!(j.priority, Priority::Deck))
                {
                    self.interrupt(ctx).await
                }
                return Ok(json!(true));
            }
            "relay" => {
                if caller != "server" || self.role == Role::Server {
                    return Err(denied());
                }
                if let Some(b) = p["paired"].as_bool() {
                    self.paired = b;
                    if !b && self.role == Role::Phone {
                        self.interrupt(ctx).await;
                        self.jobs.clear();
                        self.phone_uploads.clear();
                    }
                    let mut s = ctx.settings().get();
                    s["paired"] = json!(b);
                    ctx.settings().set(s)?;
                    if self.role == Role::Desktop {
                        let _ = sharing::sync(ctx).await;
                    }
                }
                if let Some(id) = p["id"].as_str() {
                    self.receive(id, &p["fields"])?;
                    ctx.announce("genius.done", json!({"id":id,"stage":p["stage"]}))
                }
                return self.flush(ctx).await;
            }
            "setup_status"
                if self.role != Role::Phone && !(self.paired && p["target"] == "server") =>
            {
                return Ok(vault::status(ctx, self.role));
            }
            "setup" => {
                if !caller.is_empty() && (caller != "server" || self.role != Role::Server) {
                    return Err(denied());
                }
                if self.role == Role::Phone || self.paired && p["target"] == "server" {
                    return forward(ctx, m, p).await;
                }
                let result = vault::configure(ctx, self.role, p).await?;
                if self.role == Role::Desktop && self.paired {
                    let _ = sharing::sync(ctx).await;
                    return Ok(vault::status(ctx, self.role));
                }
                if self.role == Role::Server {
                    sharing::changed(ctx, self.role)
                }
                return Ok(result);
            }
            "undo" => return ask(ctx, "library", "undo_analysis", json!({})).await,
            _ => {}
        }
        if self.role == Role::Phone || self.paired {
            // DJ owns a profile- and source-scoped cache. Do not reuse or populate
            // ordinary phone analysis rows for ephemeral server lookups.
            if m == "result"
                && p["ephemeral"] == true
                && (caller == "dj.ai"
                    || matches!(&r.origin, Origin::Addon{id} if id.as_str()=="dj"))
                && let Some(id) = p["id"].as_str()
                && catalog_id(id)?.is_some()
            {
                return forward(ctx, m, json!({"id":id})).await;
            }
            if self.role == Role::Phone && m == "queue" {
                // An empty local queue must not turn into the server's unrelated jobs.
                let mut rows = json!(self.jobs);
                if self.task.is_some() && !self.jobs.is_empty() {
                    self.phone_progress.overlay(&mut rows[0]);
                }
                return Ok(rows);
            }
            if m == "cancel" && self.jobs.iter().any(|j| p["id"] == j.id) {
                if p["id"] == self.jobs[0].id {
                    self.interrupt(ctx).await
                }
                self.jobs.retain(|j| p["id"] != j.id);
                if let Some(id) = p["id"].as_str() {
                    self.phone_uploads.remove(id);
                    self.checkout_backoff.remove(id);
                }
                return Ok(json!(true));
            }
            if matches!(m, "analyze" | "need") {
                let ids = parse::<Vec<String>>(p["ids"].clone())?;
                if ids.len() > 50000 || ids.iter().any(|s| s.trim().is_empty() || s.len() > 512) {
                    return Err(bad());
                }
                let priority = if m == "need" {
                    Priority::Deck
                } else {
                    parse(p["priority"].clone())?
                };
                let mut local = vec![];
                let mut remote = vec![];
                // Phone catalog IDs already identify the owning server. A false
                // has_songs response must never turn these rows into upload jobs.
                let mut probe = Vec::new();
                for id in &ids {
                    if self.role != Role::Phone || catalog_id(id)?.is_none() {
                        probe.push(id);
                    }
                }
                for batch in probe.chunks(2000) {
                    let flags: Vec<bool> =
                        parse(ask(ctx, "server", "has_songs", json!({"ids":batch})).await?)?;
                    if flags.len() != batch.len() {
                        return Err(failed());
                    }
                    for (&id, known) in batch.iter().zip(flags) {
                        if known {
                            remote.push(id.clone())
                        } else {
                            local.push(id.clone())
                        }
                    }
                }
                if self.role == Role::Phone {
                    if self.jobs.is_empty() {
                        self.phone_done = 0;
                    }
                    let missing: std::collections::HashSet<_> = local.into_iter().collect();
                    let reply = self.enqueue(ids, priority)?;
                    for j in &mut self.jobs {
                        if j.stage == "quick" {
                            if missing.contains(&j.id) {
                                self.phone_uploads.insert(j.id.clone());
                            }
                            j.stage = "queued".into();
                        }
                    }
                    return Ok(reply);
                }
                for batch in remote.chunks(2000) {
                    let mut q = p.clone();
                    q["ids"] = json!(batch);
                    forward(ctx, m, q).await?;
                }
                return self.enqueue(local, priority);
            }
            return self.client(ctx, m, p).await;
        }
        match m {
            "analyze" => {
                let a: wire::Analyze = parse(p)?;
                self.enqueue(a.ids, a.priority)
            }
            "need" => {
                let a: wire::Need = parse(p)?;
                let mut reply = self.enqueue(a.ids, Priority::Deck)?;
                reply["within_s"] = json!(a.within_s);
                Ok(reply)
            }
            "queue" => Ok(json!(self.jobs)),
            "cancel" => {
                let id = parse::<wire::SongId>(p)?.id;
                if self.jobs.first().is_some_and(|j| j.id == id) {
                    self.interrupt(ctx).await
                }
                self.jobs.retain(|j| j.id != id);
                self.checkout_backoff.remove(&id);
                Ok(json!(true))
            }
            "result" if p["wait"] == true && self.jobs.iter().any(|j| j.id == p["id"]) => {
                Ok(self.pending(p["id"].as_str().ok_or_else(bad)?))
            }
            "result" => self.db()?.read(&parse::<wire::SongId>(p)?.id),
            "learning.status" => {
                let mut summary = self.db()?.status()?;
                if let Outcome::Ok(cues) = ctx.ask("library", "cue_learning", json!({})).await {
                    summary["cues"] = cues;
                }
                Ok(summary)
            }
            "recheck" => {
                let f: wire::Recheck = parse(p)?;
                if !f.filter.is_object() {
                    return Err(bad());
                }
                let ids = self.db()?.matching(&f.filter)?;
                self.enqueue(ids, Priority::Normal)
            }
            "feedback" => self.learn(ctx, parse(p)?),
            "identify_by_sound" => {
                let id = parse::<wire::SongId>(p)?.id;
                if ctx.settings().get()["online"] != true {
                    return Err(denied());
                }
                let scan = ask(ctx, "quick", "scan", json!({"id":id})).await?;
                let answer = work::identify(ctx, self.role, &id, &scan, true).await?;
                self.merge(ctx, &id, "identified", answer).await?;
                self.db()?.read(&id)
            }
            "set_key" | "set_grid" | "set_tags" | "reject_id" | "accept_id" => {
                self.manual(ctx, m, p).await
            }
            _ => Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Unknown Genius method.",
            )),
        }
    }
    fn receive(&mut self, id: &str, v: &Value) -> Result<()> {
        let _: BTreeMap<String, wire::Field> = parse(v.clone())?;
        self.db()?.save(id, v, &json!({}))
    }
    async fn flush(&mut self, ctx: &Ctx) -> Result<Value> {
        while let Some((seq, m, p)) = self.db()?.oldest()? {
            forward(ctx, &m, p).await?;
            self.db()?.ack(seq)?
        }
        self.db()?.status()
    }
    async fn client(&mut self, ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
        if matches!(
            m,
            "feedback" | "set_grid" | "set_key" | "set_tags" | "accept_id" | "reject_id"
        ) {
            // Invalid edits must never block later corrections in the durable FIFO.
            if m == "feedback" {
                learning::Db::validate_feedback(&parse(p.clone())?)?;
            } else {
                Self::validate_manual(m, &p)?;
            }
            self.db()?.enqueue(m, &p)?;
            return match self.flush(ctx).await {
                Ok(v) => Ok(v),
                Err(_) => Ok(json!({"queued":true})),
            };
        }
        if m == "result" && self.role == Role::Phone {
            let id = p["id"].as_str().ok_or_else(bad)?;
            let cached = self.db()?.read(id)?;
            if cached.as_object().is_some_and(|v| !v.is_empty()) {
                return Ok(cached);
            }
        }
        let response = forward(ctx, m, p.clone()).await;
        if m == "result" {
            let id = p["id"].as_str().ok_or_else(bad)?;
            if let Ok(v) = response {
                self.receive(id, &v)?;
                return Ok(v);
            }
            if let Some(h) = p["content_hash"].as_str() {
                return self.db()?.cached(id, h);
            }
            return self.db()?.read(id);
        }
        if response.is_err() && matches!(m, "need" | "analyze") {
            return Ok(
                json!({"analysis":"waiting","message":"Analysis runs on your AMP Verse server or computer"}),
            );
        }
        response
    }
    fn learn(&mut self, ctx: &Ctx, f: wire::Feedback) -> Result<Value> {
        let songs = self.db()?.record(&f)?;
        if !songs.is_empty() {
            ctx.announce("genius.relearned", json!({"rule":f.kind,"songs":songs}));
            self.enqueue(songs, Priority::Normal)?;
        }
        self.db()?.status()
    }
}
fn catalog_id(id: &str) -> Result<Option<(&str, &str)>> {
    let Some(raw) = id.strip_prefix("server:") else {
        return Ok(None);
    };
    let (source, song) = raw.split_once(':').ok_or_else(bad)?;
    if source.len() != 64
        || !source.bytes().all(|b| b.is_ascii_hexdigit())
        || song.trim().is_empty()
        || song.len() > 256
        || transfer::uploaded(song)
    {
        return Err(bad());
    }
    Ok(Some((source, song)))
}

async fn forward(ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
    let mut packet = json!({"method":m,"params":p});
    if let Some(id) = p["id"].as_str()
        && let Some((source, song)) = catalog_id(id)?
    {
        packet["source"] = json!(source);
        packet["params"]["id"] = json!(song);
    } else if m == "analyze"
        && p["ids"].as_array().is_some_and(|ids| ids.len() == 1)
        && let Some(id) = p["ids"][0].as_str()
        && let Some((source, song)) = catalog_id(id)?
    {
        packet["source"] = json!(source);
        packet["params"]["ids"] = json!([song]);
    }
    ask(ctx, "server", "genius_request", packet).await
}
#[cfg(test)]
mod tests;
