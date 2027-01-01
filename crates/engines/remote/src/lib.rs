use amp_engine_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the request parameters.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "The operation could not be completed.")
}
fn parse<T: serde::de::DeserializeOwned>(p: Value) -> Result<T, ApiError> {
    serde_json::from_value(p).map_err(|_| bad())
}
use rand::rngs::OsRng;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    net::IpAddr,
    path::Path,
};
type Result<T, E = ApiError> = std::result::Result<T, E>;
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "Guest access is disabled.")
}
const PASSWORD_FILE: &str = "remote.phc";
#[path = "../../password_guard.rs"]
mod access;
mod guest;
mod profiles;
mod shares;
#[derive(Default)]
pub struct Remote {
    last_connection: Option<u64>,
    guard: access::Guard,
    profile_guard: access::Guard,
    session: Option<Session>,
}
#[derive(Deserialize, Serialize, TS, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Switches {
    pub request: bool,
    pub see_playlists: bool,
    pub switch_playlist: bool,
    pub play_next: bool,
    pub play_now: bool,
    pub skip: bool,
    pub approve_first: bool,
}
impl Default for Switches {
    fn default() -> Self {
        Self {
            request: true,
            see_playlists: false,
            switch_playlist: false,
            play_next: false,
            play_now: false,
            skip: false,
            approve_first: false,
        }
    }
}
#[derive(Deserialize, TS)]
pub struct Start {
    #[serde(default)]
    pub switches: Switches,
}
#[derive(Deserialize, TS)]
pub struct Control {
    pub password: String,
}
#[derive(Deserialize, TS)]
pub struct Block {
    pub guest: String,
}
#[derive(Deserialize, Serialize, TS, Clone)]
pub struct Action {
    #[serde(skip)]
    discord: bool,
    #[serde(skip)]
    at: u64,
    pub guest: String,
    pub command: String,
    pub item: Option<String>,
}
#[derive(Serialize, TS)]
pub struct Link {
    pub local_only: bool,
    pub url: String,
    pub qr: String,
}
#[derive(Serialize, TS)]
pub struct Waiting {
    pub via: String,
    #[ts(type = "number")]
    pub at: u64,
    pub fit: Option<Fit>,
    pub id: String,
    pub song: String,
    pub from: String,
}
#[derive(Deserialize, TS)]
pub struct SelectRequest {
    pub request: String,
}
#[derive(Serialize, TS)]
pub struct Fit {
    pub text: String,
    pub tone: String,
}
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
struct Session {
    started: u64,
    waiting: Vec<Waiting>,
    switches: Switches,
    guests: BTreeSet<String>,
    blocked: BTreeSet<String>,
    pending: BTreeMap<String, Action>,
    web: guest::Web,
}
fn ok(o: Outcome) -> Result<Value> {
    match o {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
fn valid(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
impl Session {
    fn snapshot(&self) -> Value {
        json!({"guests":self.guests,"waiting":self.waiting,"pending":self.pending,"blocked":self.blocked})
    }
    async fn dispatch(&mut self, ctx: &Ctx, method: &str, id: &str) -> Result<Value> {
        let index = self
            .waiting
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| {
                ApiError::new(ErrorCode::NotFound, "This request is no longer waiting.")
            })?;
        let song = &self.waiting[index].song;
        match method {
            "play_next" => {
                ok(ctx
                    .ask("player", "enqueue", json!({"ids":[song],"position":"next"}))
                    .await)?;
            }
            "play_now" => {
                ok(ctx.ask("player", "play", json!({"song":song})).await)?;
            }
            "remove_request" => {}
            _ => return Err(bad()),
        }
        self.waiting.remove(index);
        Ok(json!({"accepted":true}))
    }
    async fn command(&mut self, a: Action, ctx: &Ctx, approved: bool) -> Result<Value> {
        let s = &self.switches;
        let allowed = match a.command.as_str() {
            "request" | "search" => s.request,
            "playlists" => s.see_playlists,
            "switch" => s.switch_playlist,
            "next" => s.play_next,
            "playnow" => s.play_now,
            "skip" => s.skip,
            _ => false,
        };
        if !allowed
            || !valid(&a.guest)
            || self.blocked.contains(&a.guest)
            || (!self.guests.contains(&a.guest) && self.guests.len() >= 256)
        {
            return Err(denied());
        }
        if !matches!(a.command.as_str(), "skip" | "playlists")
            && !a.item.as_deref().is_some_and(valid)
        {
            return Err(bad());
        }
        self.guests.insert(a.guest.clone());
        if a.command == "search" {
            let page = ok(ctx
                .ask(
                    "library",
                    "songs",
                    json!({"query":a.item,"offset":0,"limit":50}),
                )
                .await)?;
            let songs = page["songs"]
                .as_array()
                .ok_or_else(failed)?
                .iter()
                .map(|row| json!({"id":row["id"],"title":row["title"],"artist":row["artist"]}))
                .collect::<Vec<_>>();
            return Ok(
                json!({"songs":songs,"did_you_mean":page["did_you_mean"],"total":page["total"]}),
            );
        }
        let mut standalone = false;
        if a.command == "request" {
            ok(ctx
                .ask(
                    "library",
                    "song",
                    json!({"id":a.item.as_ref().ok_or_else(bad)?}),
                )
                .await)?;
            let queue = match ctx.ask("dj.ai", "requests", json!({})).await {
                Outcome::Error(e) if e.code == ErrorCode::NotInstalled => {
                    standalone = true;
                    json!([])
                }
                other => ok(other)?,
            };
            let waiting = self.waiting.iter().filter(|w| w.from == a.guest).count()
                + queue
                    .as_array()
                    .ok_or_else(failed)?
                    .iter()
                    .filter(|r| r["from"] == a.guest)
                    .count();
            let pending = if approved {
                0
            } else {
                self.pending.values().filter(|r| r.guest == a.guest).count()
            };
            if waiting + pending >= 3 {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "You already have three requests waiting.",
                ));
            }
        }
        if s.approve_first && !approved && a.command == "request" {
            if self.pending.len() >= 256 {
                return Err(denied());
            }
            let id = format!("{:032x}", rand::random::<u128>());
            self.pending.insert(id.clone(), a);
            return Ok(json!({"pending":id}));
        }
        if standalone {
            let song = a.item.ok_or_else(bad)?;

            let id = format!("{:032x}", rand::random::<u128>());
            self.waiting.push(Waiting {
                via: if a.discord { "discord" } else { "qr" }.into(),
                at: a.at,
                fit: None,
                id: id.clone(),
                song,
                from: a.guest,
            });
            return Ok(json!({"accepted":true,"request":id}));
        }
        if matches!(a.command.as_str(), "next" | "playnow")
            && let Some(id) = a.item.as_deref()
            && self.waiting.iter().any(|w| w.id == id)
        {
            return self
                .dispatch(
                    ctx,
                    if a.command == "next" {
                        "play_next"
                    } else {
                        "play_now"
                    },
                    id,
                )
                .await;
        }
        let (engine, m, p) = match a.command.as_str() {
            "request" => (
                "dj.ai",
                "add_request",
                json!({"song":a.item,"from":a.guest}),
            ),
            "playlists" => ("playlists", "list", json!({})),
            "switch" => ("playlists", "play", json!({"id":a.item})),
            "next" => ("dj.ai", "play_next", json!({"request":a.item})),
            "playnow" => ("dj.ai", "mix_now", json!({"request":a.item})),
            "skip" => ("dj.ai", "skip", json!({})),
            _ => return Err(denied()),
        };
        let v = match ctx.ask(engine, m, p).await {
            Outcome::Error(e) if m == "skip" && e.code == ErrorCode::NotInstalled => {
                ok(ctx.ask("player", "next", json!({})).await)?
            }
            other => ok(other)?,
        };
        if m == "list" {
            let items = v.as_array().ok_or_else(failed)?;
            return Ok(Value::Array(
                items
                    .iter()
                    .map(|i| json!({"id":i["id"],"name":i["name"]}))
                    .collect(),
            ));
        }
        Ok(json!({"accepted":true}))
    }
}
impl Remote {
    pub fn authenticate(&mut self, ctx: &Ctx, ip: IpAddr, password: &str) -> Result<()> {
        self.guard.check(
            &ctx.data_dir(),
            ip,
            password,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| failed())?
                .as_secs(),
        )?;
        self.last_connection = Some(now_ms());
        Ok(())
    }
    async fn run(&mut self, r: Request, ctx: &Ctx) -> Result<Value> {
        let m = r.method.as_str();
        let p = r.params;
        if profiles::METHODS.contains(&m) {
            return profiles::handle(ctx, &mut self.profile_guard, &r.origin, m, p).await;
        }
        if m == "apply_control" {
            if !matches!(&r.origin,Origin::Engine{engine} if engine.as_str()=="server") {
                return Err(denied());
            }
            let ip: IpAddr = parse(p["ip"].clone())?;
            let cmd = &p["command"];
            let engine = cmd["engine"].as_str().ok_or_else(bad)?;
            let method = cmd["method"].as_str().ok_or_else(bad)?;
            let allowed = match engine {
                "library" => method == "song",
                "player" => matches!(
                    method,
                    "state"
                        | "settings"
                        | "position"
                        | "queue"
                        | "play"
                        | "pause"
                        | "stop"
                        | "next"
                        | "previous"
                        | "seek"
                        | "enqueue"
                        | "set_volume"
                ),
                "playlists" => matches!(method, "list" | "play"),
                "dj" => matches!(
                    method,
                    "state"
                        | "load"
                        | "play"
                        | "pause"
                        | "cue"
                        | "sync"
                        | "set_tempo"
                        | "set_fader"
                        | "set_crossfader"
                        | "set_eq"
                        | "set_filter"
                ),
                "dj.ai" => matches!(
                    method,
                    "requests" | "plan" | "skip" | "play_next" | "mix_now" | "remove_request"
                ),
                _ => false,
            };
            if !allowed {
                return Err(denied());
            }
            if p["controller"] != true {
                self.authenticate(ctx, ip, cmd["password"].as_str().ok_or_else(denied)?)?;
            }
            if engine == "library" {
                let result = ok(ctx
                    .ask(
                        engine,
                        method,
                        json!({"id":cmd["params"]["id"],"controller":true}),
                    )
                    .await)?;
                // Never forward filesystem paths, raw tags or preparation data.
                let art = ok(ctx
                    .ask(
                        "library",
                        "artwork",
                        json!({"id":cmd["params"]["id"],"size":256}),
                    )
                    .await)
                .ok()
                .filter(|v| {
                    v.as_str()
                        .is_some_and(|s| s.starts_with("data:image/png;base64,"))
                });
                return Ok(
                    json!({"title":result["title"].as_str(),"artist":result["tags"]["artist"].as_str(),"art":art}),
                );
            }
            return ok(ctx.ask(engine, method, &cmd["params"]).await);
        }
        match &r.origin {
            Origin::LocalUi if !matches!(m, "discord_command" | "guest_command") => {}
            Origin::Engine { engine }
                if (engine.as_str() == "discord" && m == "discord_command")
                    || (engine.as_str() == "remote" && m == "guest_command") => {}
            Origin::Companion if matches!(m, "session_start" | "session_stop") => {}
            _ => return Err(denied()),
        }
        match m {
            "control_status" => Ok(
                json!({"on":ctx.data_dir().join("remote.phc").is_file(),"last_connection":self.last_connection}),
            ),
            "enable_control" => {
                std::fs::create_dir_all(ctx.data_dir()).map_err(|_| failed())?;
                access::Guard::set(&ctx.data_dir(), &parse::<Control>(p)?.password)?;
                Ok(Value::Null)
            }
            "disable_control" => {
                match std::fs::remove_file(ctx.data_dir().join("remote.phc")) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    _ => return Err(failed()),
                }
                Ok(Value::Null)
            }
            "session_start" => {
                let Start { switches } = parse(p)?;
                let web = guest::Web::start(ctx.clone()).await?;
                let link = json!(web.link);
                self.session = Some(Session {
                    started: now_ms(),
                    switches,
                    web,
                    guests: BTreeSet::new(),
                    blocked: BTreeSet::new(),
                    waiting: Vec::new(),
                    pending: BTreeMap::new(),
                });
                Ok(link)
            }
            "session_status" => Ok(match &self.session {
                Some(s) => {
                    json!({"running":true,"started":s.started,"switches":s.switches,"link":s.web.link})
                }
                None => json!({"running":false,"switches":Switches::default()}),
            }),
            "session_stop" => {
                self.session = None;
                Ok(Value::Null)
            }
            _ => {
                let session = self.session.as_mut().ok_or_else(denied)?;
                let before = session.guests.len();
                let update = matches!(
                    m,
                    "approve" | "block" | "play_next" | "play_now" | "remove_request"
                ) || (matches!(m, "discord_command" | "guest_command")
                    && p["command"] == "request");
                let result = match m {
                    "session_link" => Ok(json!(session.web.link)),
                    "session_set" => {
                        session.switches = parse(p["switches"].clone())?;
                        Ok(Value::Null)
                    }
                    "guests" => Ok(session.snapshot()),
                    "play_next" | "play_now" | "remove_request" => {
                        session
                            .dispatch(ctx, m, &parse::<SelectRequest>(p)?.request)
                            .await
                    }
                    "block" => {
                        let name = parse::<Block>(p)?.guest;
                        if !session.guests.contains(&name) {
                            return Err(bad());
                        }
                        session.pending.retain(|_, a| a.guest != name);
                        session.waiting.retain(|w| w.from != name);
                        session.blocked.insert(name);
                        Ok(Value::Null)
                    }
                    "approve" => {
                        let id = p["id"].as_str().ok_or_else(bad)?;
                        let a = session.pending.get(id).cloned().ok_or_else(bad)?;
                        let result = session.command(a, ctx, true).await?;
                        session.pending.remove(id);
                        Ok(result)
                    }
                    "discord_command" | "guest_command" => {
                        if m == "guest_command" && p["session"] != session.web.id {
                            return Err(denied());
                        }
                        if m == "guest_command" && p["command"] == "poll" {
                            return Ok(json!(session.switches));
                        }
                        let mut action: Action = parse(p)?;
                        action.discord = m == "discord_command";
                        action.at = now_ms();
                        session.command(action, ctx, false).await
                    }
                    _ => Err(bad()),
                };
                if session.guests.len() != before || (update && result.is_ok()) {
                    ctx.announce("remote.guests", session.snapshot());
                }
                result
            }
        }
    }
}
#[async_trait::async_trait]
impl Engine for Remote {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "remote".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            topics: vec![
                "remote.guests".into(),
                "remote.request_new".into(),
                "remote.share_requests_changed".into(),
            ],
            module: Some("remote".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
            methods: [
                "apply_control",
                "control_status",
                "enable_control",
                "disable_control",
                "session_start",
                "session_stop",
                "session_set",
                "session_link",
                "session_status",
                "guests",
                "approve",
                "play_next",
                "play_now",
                "remove_request",
                "block",
                "discord_command",
                "guest_command",
            ]
            .into_iter()
            .chain(profiles::METHODS.iter().copied())
            .map(|name| {
                let mut spec = MethodSpec::local(name);
                if matches!(name, "play_now" | "guest_command" | "discord_command") {
                    spec.timeout_ms = 65000;
                }
                if name == "session_start" {
                    spec.timeout_ms = 20000;
                }
                // Client profile calls await Server's 130s signed round trip.
                // Keep local server dispatch short so a blocked peer cannot stall authorization.
                if profiles::METHODS.contains(&name)
                    && !matches!(name, "profile_dispatch" | "share_register" | "share_check")
                {
                    spec.timeout_ms = 135_000;
                }
                if name == "share_items" {
                    spec.allowed.push(OriginKind::Engine);
                }
                match name {
                    "profile_dispatch" | "share_register" | "share_check" => {
                        spec.allowed = vec![OriginKind::Engine]
                    }
                    "apply_control" => {
                        spec.allowed = vec![OriginKind::Engine];
                        spec.timeout_ms = 123000;
                    }
                    "discord_command" | "guest_command" => spec.allowed = vec![OriginKind::Engine],
                    "session_start" | "session_stop" => spec.allowed.push(OriginKind::Companion),
                    _ => {}
                }
                spec
            })
            .collect(),
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<()> {
        Ok(())
    }
    async fn handle(&mut self, r: Request, c: &Ctx) -> Outcome {
        match self.run(r, c).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.session = None
    }
}
fn atomic(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
    temp.write_all(data).map_err(|_| failed())?;
    temp.as_file().sync_all().map_err(|_| failed())?;
    temp.persist(dir.join(name)).map_err(|_| failed())?;
    Ok(())
}
fn lan(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local(),
    }
}

#[cfg(test)]
mod tests;
