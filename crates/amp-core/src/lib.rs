pub use amp_engine_sdk::Engine as DynEngine;
use amp_engine_sdk::*;
use futures_util::{FutureExt, StreamExt, stream::FuturesUnordered};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

mod access;
mod output;
pub use access::{AddonAccess, compatible};
pub use amp_process as process;

type Job = (Request, oneshot::Sender<Outcome>);
struct Entry {
    access: Option<access::Access>,
    manifest: Manifest,
    state: &'static str,
    removal: Option<watch::Sender<bool>>,
    tx: Option<mpsc::Sender<Job>>,
}
struct Inner {
    edition: Edition,
    server_profile: bool,
    profile: PathBuf,
    settings: Mutex<Value>,
    registry: Mutex<BTreeMap<EngineId, Entry>>,
    bus: broadcast::Sender<Announcement>,
    seq: Mutex<BTreeMap<EngineId, u64>>,
    log: Mutex<()>,
    output: Mutex<BTreeMap<EngineId, output::History>>,
}
#[derive(Clone)]
pub struct Core(Arc<Inner>);
fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn core_id() -> EngineId {
    "core".parse().unwrap()
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "The operation failed.")
}
impl Core {
    pub fn new(profile: PathBuf) -> io::Result<Self> {
        Self::with_edition(profile, Edition::Lite)
    }
    pub fn with_edition(profile: PathBuf, edition: Edition) -> io::Result<Self> {
        let server = matches!(edition, Edition::Server);
        Self::with_host(profile, edition, server)
    }
    pub fn with_host(profile: PathBuf, edition: Edition, server_profile: bool) -> io::Result<Self> {
        fs::create_dir_all(profile.join("logs"))?;
        let settings = match fs::read(profile.join("settings.json")) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(e),
        };
        if !settings.is_object() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let manifest = Manifest {
            id: core_id(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "manifest",
                "modules",
                "ping",
                "setup_status",
                "set_setup_done",
                "settings.get",
                "settings.set",
                "log.tail",
            ]
            .map(|name| {
                let mut spec = MethodSpec::local(name);
                if matches!(
                    name,
                    "manifest" | "modules" | "ping" | "settings.get" | "settings.set"
                ) {
                    spec.allowed.push(OriginKind::Engine);
                }
                spec
            })
            .into(),
            topics: vec!["core.engines".into()],
            module: None,
            topic_permissions: Default::default(),
            depends_on: vec![],
        };
        let registry = BTreeMap::from([(
            core_id(),
            Entry {
                manifest,
                access: None,
                state: "running",
                removal: None,
                tx: None,
            },
        )]);
        Ok(Self(Arc::new(Inner {
            profile,
            edition,
            server_profile,
            settings: Mutex::new(settings),
            registry: Mutex::new(registry),
            bus: broadcast::channel(1024).0,
            seq: Mutex::default(),
            log: Mutex::default(),
            output: Mutex::default(),
        })))
    }
    pub fn is_server_profile(&self) -> bool {
        self.0.server_profile
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Announcement> {
        self.0.bus.subscribe()
    }
    pub fn addon_unavailable(&self, id: &EngineId) {
        let mut registry = self.0.registry.lock().unwrap();
        if let Some(entry) = registry.get_mut(id)
            && entry.access.is_some()
            && entry.state == "running"
            && entry.removal.as_ref().is_some_and(|s| !*s.borrow())
        {
            entry.state = "unavailable";
            entry.tx = None;
            self.announce(
                &core_id(),
                "core.engines",
                json!({"id":id,"state":"unavailable"}),
            );
        }
    }
    fn state(&self, id: &EngineId, state: &'static str) {
        let mut registry = self.0.registry.lock().unwrap();
        let entry = registry.get_mut(id).unwrap();
        if entry.state == "unavailable" && state == "stopped" {
            return;
        }
        entry.state = state;
        if state == "failed" {
            entry.tx = None
        }
        self.announce(&core_id(), "core.engines", json!({"id":id,"state":state}));
    }
    pub async fn install<E: Engine>(
        &self,
        make: impl Fn() -> E + Send + 'static,
    ) -> Result<(), ApiError> {
        self.install_factory(move || Box::new(make())).await
    }
    /// Compiled-in engine factories only. External proxies use install_addon.
    pub async fn install_factory(
        &self,
        make: impl Fn() -> Box<dyn Engine> + Send + 'static,
    ) -> Result<(), ApiError> {
        self.spawn(make(), Some(Box::new(make)), None).await
    }
    pub async fn install_dyn(&self, engine: Box<dyn DynEngine>) -> Result<(), ApiError> {
        self.spawn(engine, None, None).await
    }
    pub async fn install_addon(
        &self,
        engine: Box<dyn DynEngine>,
        access: AddonAccess,
    ) -> Result<(), ApiError> {
        if !access.grants.is_subset(&access.requested) {
            return Err(ApiError::new(ErrorCode::Denied, "Undeclared add-on grant"));
        }
        self.spawn(engine, None, Some(access)).await
    }
    pub fn grant(&self, id: &EngineId, permission: &str, on: bool) -> Result<(), ApiError> {
        let mut registry = self.0.registry.lock().unwrap();
        let access = registry
            .get_mut(id)
            .and_then(|e| e.access.as_mut())
            .ok_or_else(|| ApiError::new(ErrorCode::NotInstalled, "Add-on is not installed."))?;
        if on {
            if !access.policy.requested.contains(permission) {
                return Err(ApiError::new(ErrorCode::Denied, "Undeclared add-on grant"));
            }
            access.policy.grants.insert(permission.into());
        } else {
            access.policy.grants.remove(permission);
        }
        Ok(())
    }
    pub async fn remove(&self, id: &EngineId) -> Result<(), ApiError> {
        let signal = {
            let reg = self.0.registry.lock().unwrap();
            let entry = reg.get(id).ok_or_else(|| {
                ApiError::new(ErrorCode::NotInstalled, "Engine is not installed.")
            })?;
            let signal = entry.removal.clone().ok_or_else(|| {
                ApiError::new(ErrorCode::Denied, "Built-in engines cannot be removed.")
            })?;
            signal.send_replace(true);
            signal
        };
        signal.closed().await;
        let mut reg = self.0.registry.lock().unwrap();
        if reg
            .get(id)
            .and_then(|e| e.removal.as_ref())
            .is_some_and(|s| s.same_channel(&signal))
        {
            reg.remove(id);
        }
        Ok(())
    }
    async fn spawn(
        &self,
        engine: Box<dyn Engine>,
        restart: Option<Box<dyn Fn() -> Box<dyn Engine> + Send>>,
        access: Option<AddonAccess>,
    ) -> Result<(), ApiError> {
        let (signal, mut removed) = watch::channel(false);
        let manifest = engine.manifest();
        let id = manifest.id.clone();
        let dir = self.0.profile.join("engines").join(id.as_str());
        fs::create_dir_all(&dir).map_err(|_| failed())?;
        let ctx = Ctx::new(id.clone(), dir, Arc::new(self.clone()));
        let (tx, mut rx) = mpsc::channel::<Job>(256);
        {
            let mut reg = self.0.registry.lock().unwrap();
            if reg.contains_key(&id)
                || manifest
                    .depends_on
                    .iter()
                    .any(|d| !reg.get(d).is_some_and(|r| r.state == "running"))
            {
                return Err(failed());
            }
            reg.insert(
                id.clone(),
                Entry {
                    manifest,
                    state: "starting",
                    access: access.map(access::Access::new),
                    removal: restart.is_none().then_some(signal),
                    tx: Some(tx),
                },
            );
        }
        let core = self.clone();
        let (ready, wait) = oneshot::channel();
        tokio::spawn(async move {
            let mut ready = Some(ready);
            let dynamic = restart.is_none();
            let mut previous = None;
            let mut engine = engine;
            loop {
                let mut job = None;
                let supervised = async {
                    let run = async {
                        engine.start(ctx.clone()).await?;
                        core.state(&id, "running");
                        if let Some(signal) = ready.take() {
                            let _ = signal.send(Ok(()));
                        }
                        let mut reads = FuturesUnordered::new();
                        loop {
                            let (req, reply) = tokio::select! {
                                biased;
                                _ = reads.next(), if !reads.is_empty() => continue,
                                item = rx.recv() => match item {Some(item)=>item,None=>break},
                            };
                            if reply.is_closed() {
                                continue;
                            }
                            if let Some(read) = engine.read_task(&req, &ctx) {
                                if reads.len() >= 8 {
                                    let _ = reply.send(Outcome::error(
                                        ErrorCode::Busy,
                                        "Too many reads in progress.",
                                    ));
                                } else {
                                    reads.push(async move {
                                        let mut reply = reply;
                                        tokio::select! {
                                            _=reply.closed()=>(),
                                            result=read=>{let _=reply.send(result);}
                                        }
                                    });
                                }
                                continue;
                            }
                            job = Some(reply);
                            let result = engine.handle(req, &ctx).await;
                            let _ = job.take().unwrap().send(result);
                        }

                        Ok::<(), ApiError>(())
                    };

                    tokio::select! {
                        biased;
                        _ = removed.changed(), if dynamic => (),
                        status = run => status?,
                    }
                    rx.close();
                    while rx.try_recv().is_ok() {}
                    drop(job.take());
                    engine.stop().await;
                    Ok::<(), ApiError>(())
                };
                match std::panic::AssertUnwindSafe(supervised)
                    .catch_unwind()
                    .await
                {
                    Ok(Ok(())) => {
                        core.state(&id, "stopped");
                        break;
                    }
                    Err(_)
                        if restart.is_some()
                            && previous.is_none_or(|t: Instant| {
                                t.elapsed() >= Duration::from_secs(60)
                            }) =>
                    {
                        previous = Some(Instant::now());
                        core.state(&id, "restarting");
                        engine = restart.as_ref().unwrap()();
                    }
                    _ => {
                        core.state(&id, "failed");
                        break;
                    }
                }
            }
        });
        wait.await.unwrap_or_else(|_| Err(failed()))
    }
    pub async fn stop(&self) {
        let mut events = self.subscribe();
        {
            for e in self.0.registry.lock().unwrap().values_mut() {
                e.tx = None
            }
        }
        while self.0.registry.lock().unwrap().iter().any(|(id, e)| {
            id.as_str() != "core" && !matches!(e.state, "stopped" | "failed" | "unavailable")
        }) {
            let _ = events.recv().await;
        }
    }
    pub async fn request(&self, mut req: Request, origin: Origin) -> Reply {
        req.origin = origin;
        let id = req.id;
        let start = Instant::now();
        let mut record = json!({"engine":req.engine,"origin":req.origin.kind()});
        let addon = if let Origin::Addon { id } = &req.origin {
            let registry = self.0.registry.lock().unwrap();
            let method = registry
                .get(&req.engine)
                .filter(|entry| entry.removal.is_none())
                .and_then(|entry| entry.manifest.methods.iter().find(|m| m.name == req.method))
                .map_or_else(
                    || "unlisted".into(),
                    |spec| format!("{}.{}", req.engine, spec.name),
                );
            Some((id.clone(), method, unix_ms()))
        } else {
            None
        };
        let outcome = self.route(req, &mut record).await;
        record["elapsed_ms"] = json!(start.elapsed().as_millis());
        record["outcome"] = match &outcome {
            Outcome::Ok(_) => json!("ok"),
            Outcome::Error(e) => json!(e.code),
        };
        if let Some((addon, method, unix_ms)) = addon {
            let call = AddonCall {
                unix_ms,
                method,
                outcome: record["outcome"].as_str().unwrap_or("failed").into(),
                elapsed_ms: record["elapsed_ms"].as_u64().unwrap_or_default(),
            };
            if self
                .log("addons.log", json!({"addon":addon,"call":call}))
                .is_err()
            {
                eprintln!("Could not write the add-on log.")
            }
        }
        if self.log("core.log", record).is_err() {
            eprintln!("Could not write the Core log.")
        }
        Reply { id, outcome }
    }
    async fn route(&self, req: Request, record: &mut Value) -> Outcome {
        let (tx, ms, removal) = {
            let mut reg = self.0.registry.lock().unwrap();
            if let Origin::Addon { id } = &req.origin
                && let Err(outcome) = access::authorize(&mut reg, id, &req)
            {
                return outcome;
            }
            let Some(entry) = reg.get(&req.engine) else {
                return Outcome::error(ErrorCode::NotInstalled, "Engine is not installed.");
            };
            if entry.removal.as_ref().is_some_and(|s| *s.borrow()) {
                return Outcome::error(ErrorCode::NotInstalled, "Engine is not installed.");
            }
            let Some(spec) = entry.manifest.methods.iter().find(|m| m.name == req.method) else {
                return Outcome::error(ErrorCode::NotImplemented, "Method is not implemented.");
            };
            record["method"] = json!(spec.name);
            if !spec.allowed.contains(&req.origin.kind()) {
                return Outcome::error(ErrorCode::Denied, "Permission denied.");
            }
            if !matches!(entry.state, "running" | "restarting") {
                return Outcome::Error(failed());
            }
            (entry.tx.clone(), spec.timeout_ms, entry.removal.clone())
        };
        let work = async {
            if req.engine.as_str() == "core" {
                return self.builtin(req);
            }
            let Some(tx) = tx else {
                return Outcome::Error(failed());
            };
            let (reply, wait) = oneshot::channel();
            match tx.try_send((req, reply)) {
                Ok(()) => wait.await.unwrap_or_else(|_| Outcome::Error(failed())),
                Err(mpsc::error::TrySendError::Full(_)) => {
                    Outcome::error(ErrorCode::Busy, "Engine is busy.")
                }
                Err(_) => Outcome::Error(failed()),
            }
        };
        let outcome = tokio::time::timeout(Duration::from_millis(ms), work)
            .await
            .unwrap_or_else(|_| Outcome::error(ErrorCode::Timeout, "Request timed out."));
        if removal.is_some_and(|s| *s.borrow()) {
            return Outcome::error(ErrorCode::NotInstalled, "Engine is not installed.");
        }
        outcome
    }
    pub fn engine_status(&self, id: &EngineId) -> Option<(String, &'static str)> {
        self.0
            .registry
            .lock()
            .unwrap()
            .get(id)
            .map(|e| (e.manifest.version.clone(), e.state))
    }
    fn modules(&self) -> Vec<ModuleInfo> {
        let registry = self.0.registry.lock().unwrap();
        let mut modules = Vec::new();
        for entry in registry.values() {
            let Some(id) = &entry.manifest.module else {
                continue;
            };
            let (owner, name, group, order) = match id.as_str() {
                "music" => ("player", "Music", MenuGroup::Main, 0),
                "library" => ("library", "Library", MenuGroup::Main, 1),
                "dj" => ("dj", "DJ", MenuGroup::Main, 2),
                "lab" => ("lab", "Labs", MenuGroup::Addons, 100),
                "settings" => ("ui", "Settings", MenuGroup::Bottom, 1000),
                "cast" if entry.removal.is_none() => ("cast", "Cast", MenuGroup::Main, 3),
                "remote" if entry.removal.is_none() => ("remote", "Remote", MenuGroup::Main, 4),
                other => (other, other, MenuGroup::Addons, 100),
            };
            if entry.manifest.id.as_str() != owner {
                continue;
            }
            let engines = registry
                .values()
                .filter(|e| e.manifest.module.as_ref() == Some(id) && e.state == "running")
                .map(|e| e.manifest.id.clone())
                .collect();
            modules.push(ModuleInfo {
                edition: self.0.edition.clone(),
                id: id.clone(),
                name: name.into(),
                title: name.to_uppercase(),
                kind: if group == MenuGroup::Addons {
                    ModuleKind::Addon
                } else {
                    ModuleKind::BuiltIn
                },
                state: entry.state.into(),
                engines,
                menu: ModuleMenu { group, order },
                contributions_in: Vec::new(),
            });
        }
        modules.sort_by_key(|m| m.menu.order);
        modules
    }
    fn builtin(&self, req: Request) -> Outcome {
        if matches!(&req.origin, Origin::Engine { engine }
            if engine.as_str() != "server"
                && !(engine.as_str() == "library" && req.method == "manifest"))
        {
            return Outcome::error(ErrorCode::Denied, "Access was denied.");
        }
        let p = req.params;
        match req.method.as_str() {
            "setup_status" | "set_setup_done" => {
                let mut state = self.get(&core_id());
                let folders = self.get(&"library".parse().unwrap())["folders"]
                    .as_array()
                    .is_some_and(|f| !f.is_empty());
                let admin = !self.0.server_profile
                    || self.0.profile.join("engines/server/admin.phc").is_file();
                if req.method == "setup_status" {
                    return Outcome::Ok(
                        json!({"done":admin && state["setup_done"].as_bool().unwrap_or(folders)}),
                    );
                }
                if !admin || !folders {
                    return Outcome::error(ErrorCode::BadParams, "Finish setup first.");
                }
                state["setup_done"] = json!(true);
                match self.set(&core_id(), state) {
                    Ok(()) => Outcome::Ok(Value::Null),
                    Err(e) => Outcome::Error(e),
                }
            }
            "modules" => Outcome::Ok(json!(self.modules())),
            "ping" => Outcome::Ok(json!("pong")),
            "manifest" => Outcome::Ok(Value::Array(
                self.0
                    .registry
                    .lock()
                    .unwrap()
                    .values()
                    .map(|entry| {
                        let mut m = json!(entry.manifest);
                        m["state"] = json!(entry.state);
                        m
                    })
                    .collect(),
            )),
            "log.tail" => {
                let _lock = self.0.log.lock().unwrap();
                let log =
                    fs::read_to_string(self.0.profile.join("logs/core.log")).unwrap_or_default();
                let mut lines: Vec<Value> = log
                    .lines()
                    .rev()
                    .take(p["limit"].as_u64().unwrap_or(100).min(1000) as usize)
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect();
                lines.reverse();
                Outcome::Ok(json!(lines))
            }
            _ => {
                let Ok(id) = serde_json::from_value::<EngineId>(p["engine"].clone()) else {
                    return Outcome::error(ErrorCode::BadParams, "Choose an engine.");
                };
                if req.method == "settings.get" {
                    return Outcome::Ok(self.get(&id));
                }
                if matches!(id.as_str(), "genius" | "server") {
                    return Outcome::error(ErrorCode::Denied, "Use engine setup.");
                }
                if !p["value"].is_object() {
                    return Outcome::error(ErrorCode::BadParams, "Settings must be an object.");
                }
                match self.set(&id, p["value"].clone()) {
                    Ok(()) => Outcome::Ok(Value::Null),
                    Err(e) => Outcome::Error(e),
                }
            }
        }
    }
    pub fn addon_stderr(&self, id: &EngineId, bytes: u64) {
        // Child diagnostics can contain credentials. Never store arbitrary stderr text.
        let _ = self.log(
            "addons.log",
            json!({"addon":id,"unix_ms":unix_ms(),"stderr_bytes":bytes}),
        );
    }

    pub fn addon_log(&self, id: &EngineId) -> io::Result<Vec<AddonCall>> {
        let mut calls = Vec::new();
        for name in ["addons.log", "addons.log.1", "addons.log.2"] {
            let content = {
                let _lock = self.0.log.lock().unwrap();
                match fs::read_to_string(self.0.profile.join("logs").join(name)) {
                    Ok(s) => s,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                }
            };
            for line in content.lines().rev() {
                if let Ok(mut event) = serde_json::from_str::<Value>(line)
                    && event.get("addon").and_then(Value::as_str) == Some(id.as_str())
                    && let Some(value) = event.get_mut("call")
                    && let Ok(call) = serde_json::from_value(value.take())
                {
                    calls.push(call);
                    if calls.len() == 500 {
                        return Ok(calls);
                    }
                }
            }
        }
        Ok(calls)
    }
    fn log(&self, name: &str, record: Value) -> io::Result<()> {
        let _lock = self.0.log.lock().unwrap();
        let path = self.0.profile.join("logs").join(name);
        let line = record.to_string();
        if path
            .metadata()
            .is_ok_and(|m| m.len() + line.len() as u64 + 1 > 5_000_000)
        {
            let old = path.with_extension("log.1");
            if old.exists() {
                fs::rename(&old, path.with_extension("log.2"))?
            }
            fs::rename(&path, old)?;
        }
        writeln!(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?,
            "{line}"
        )
    }
}
#[async_trait::async_trait]
impl Backend for Core {
    fn announce(&self, id: &EngineId, topic: &str, data: Value) {
        if !matches!(topic.rsplit_once('.'),Some((owner,name)) if owner==id.as_str() && !name.is_empty())
        {
            return;
        }
        let mut seq = self.0.seq.lock().unwrap();
        let n = seq.entry(id.clone()).or_default();
        *n += 1;
        let _ = self.0.bus.send(Announcement {
            engine: id.clone(),
            topic: topic.into(),
            seq: *n,
            data,
        });
    }
    async fn ask(&self, from: &EngineId, engine: EngineId, method: &str, params: Value) -> Outcome {
        let origin = {
            let registry = self.0.registry.lock().unwrap();
            match registry.get(from) {
                Some(entry) if entry.removal.is_some() => Origin::Addon { id: from.clone() },
                Some(_) => Origin::Engine {
                    engine: from.clone(),
                },
                None => return Outcome::error(ErrorCode::NotInstalled, "Engine is not installed."),
            }
        };
        self.request(
            Request {
                id: 0,
                engine,
                method: method.into(),
                params,
                origin: origin.clone(),
            },
            origin,
        )
        .await
        .outcome
    }
    async fn companion(&self, from: &EngineId, request: Request) -> Outcome {
        if from.as_str() != "server" {
            return Outcome::error(ErrorCode::Denied, "Companion authorization required.");
        }
        self.request(request, Origin::Companion).await.outcome
    }
    async fn local_admin(&self, from: &EngineId, request: Request) -> Outcome {
        // Only Server, after it has checked the device's unlocked admin session and its
        // host-only denylist (crates/engines/server/src/web_server.rs, host_only).
        if from.as_str() != "server" {
            return Outcome::error(ErrorCode::Denied, "Admin authorization required.");
        }
        self.request(request, Origin::LocalUi).await.outcome
    }
    async fn paired(&self, from: &EngineId, device: String, request: Request) -> Outcome {
        if from.as_str() != "server" || device.is_empty() {
            return Outcome::error(ErrorCode::Denied, "Device authentication required.");
        }
        self.request(request, Origin::PairedDevice { device })
            .await
            .outcome
    }
    fn get(&self, id: &EngineId) -> Value {
        self.0
            .settings
            .lock()
            .unwrap()
            .get(id.as_str())
            .cloned()
            .unwrap_or(json!({}))
    }
    fn set(&self, id: &EngineId, value: Value) -> Result<(), ApiError> {
        let mut settings = self.0.settings.lock().unwrap();
        let mut next = settings.clone();
        next[id.as_str()] = value;
        let mut file = tempfile::NamedTempFile::new_in(&self.0.profile).map_err(|_| failed())?;
        serde_json::to_writer(&mut file, &next).map_err(|_| failed())?;
        file.as_file().sync_all().map_err(|_| failed())?;
        file.persist(self.0.profile.join("settings.json"))
            .map_err(|_| failed())?;
        *settings = next;
        Ok(())
    }
}

#[cfg(test)]
#[tokio::test]
async fn setup_upgrade_and_local_authority() {
    let dir = tempfile::tempdir().unwrap();
    let status = |method: &str| Request {
        id: 1,
        engine: core_id(),
        method: method.into(),
        params: json!({}),
        origin: Origin::LocalUi,
    };
    let server = Core::with_edition(dir.path().to_path_buf(), Edition::Server).unwrap();
    let library = Origin::Engine {
        engine: "library".parse().unwrap(),
    };
    for (method, allowed) in [
        ("manifest", true),
        ("settings.get", false),
        ("settings.set", false),
    ] {
        let mut request = status(method);
        request.origin = library.clone();
        let result = server.request(request, library.clone()).await.outcome;
        assert_eq!(matches!(result, Outcome::Ok(_)), allowed, "{method}");
    }
    let get = || server.request(status("setup_status"), Origin::LocalUi);
    let ready = Outcome::Ok(json!({"done":true}));
    let incomplete = Outcome::Ok(json!({"done":false}));
    assert_eq!(get().await.outcome, incomplete);
    server
        .set(&"library".parse().unwrap(), json!({"folders":[dir.path()]}))
        .unwrap();
    assert_eq!(get().await.outcome, incomplete);
    let desktop = Core::new(dir.path().to_path_buf()).unwrap();
    assert_eq!(
        desktop
            .request(status("setup_status"), Origin::LocalUi)
            .await
            .outcome,
        ready
    );
    let admin = dir.path().join("engines/server");
    fs::create_dir_all(&admin).unwrap();
    fs::File::create(admin.join("admin.phc")).unwrap();
    assert_eq!(get().await.outcome, ready);
    assert!(matches!(
        server
            .request(
                status("set_setup_done"),
                Origin::Guest {
                    session: "test".into()
                }
            )
            .await
            .outcome,
        Outcome::Error(ApiError {
            code: ErrorCode::Denied,
            ..
        })
    ));
    assert_eq!(
        server
            .request(status("set_setup_done"), Origin::LocalUi)
            .await
            .outcome,
        Outcome::Ok(Value::Null)
    );
    assert_eq!(server.get(&core_id())["setup_done"], true);
}
