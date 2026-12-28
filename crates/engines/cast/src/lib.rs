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
mod discovery;
pub mod dlna;
mod google;
#[cfg(target_os = "android")]
pub use discovery::register_cast_discovery;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::broadcast,
    task::JoinHandle,
};
#[derive(Serialize, TS)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub kind: String,
    pub volume: f32,
    pub note: Option<String>,
    pub ms: i32,
}
#[derive(Deserialize, TS)]
pub struct Start {
    pub outputs: Vec<String>,
}
#[derive(Deserialize, TS)]
pub struct Volume {
    pub output: String,
    pub volume: f32,
}
#[derive(Deserialize, TS)]
pub struct Delay {
    pub output: String,
    pub ms: i32,
}
#[derive(Deserialize, TS)]
pub struct Forget {
    pub output: String,
}
#[derive(Deserialize, TS)]
pub struct Stop {
    pub output: Option<String>,
}
#[derive(Deserialize, TS)]
pub struct Audio {
    pub samples: Vec<i16>,
}
#[derive(Default)]
pub struct Cast {
    devices: BTreeMap<String, dlna::Renderer>,
    google: BTreeMap<String, google::Device>,
    speakers: BTreeMap<String, discovery::Speaker>,
    pins: BTreeMap<String, google::Device>,
    refresh: Option<JoinHandle<()>>,
    watch: Arc<std::sync::atomic::AtomicBool>,
    tap: Option<Ctx>,
    active: BTreeMap<String, Feed>,
    volumes: BTreeMap<String, f32>,
    delays: BTreeMap<String, i32>,
}
struct Feed {
    url: String,
    task: JoinHandle<()>,
    tx: broadcast::Sender<(usize, Arc<[u8]>)>,
    device: Option<dlna::Renderer>,
    google: Option<google::Session>,
}
impl Drop for Feed {
    fn drop(&mut self) {
        self.task.abort()
    }
}
// Google may wait for PCM before acknowledging LOAD. The player tap starts
// only after that acknowledgement. Prime at 48 kHz until the first real frame.
async fn prime_google(
    out: &mut (impl tokio::io::AsyncWrite + Unpin),
    rx: &broadcast::Receiver<(usize, Arc<[u8]>)>,
) -> std::io::Result<()> {
    let mut clock = tokio::time::interval(Duration::from_millis(20));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        clock.tick().await;
        if !rx.is_empty() || rx.is_closed() {
            return Ok(());
        }
        out.write_all(&[0; 3840]).await?;
    }
}

fn header() -> Vec<u8> {
    let mut h = b"RIFF".to_vec();
    h.extend(u32::MAX.to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend([1, 0, 2, 0]);
    h.extend(48000u32.to_le_bytes());
    h.extend(192000u32.to_le_bytes());
    h.extend([4, 0, 16, 0]);
    h.extend(b"data");
    h.extend(u32::MAX.to_le_bytes());
    h
}
fn accept_peer(amp: bool, local: IpAddr, target: IpAddr, peer: IpAddr) -> bool {
    if amp && lan::private(local) {
        lan::private(peer)
    } else {
        peer == target
    }
}
impl Feed {
    async fn open(
        amp: bool,
        device: Option<dlna::Renderer>,
        receiver: Option<google::Device>,
    ) -> Result<Self, ApiError> {
        let ip: IpAddr = if let Some(g) = &receiver {
            g.ip.into()
        } else if let Some(d) = &device {
            d.host.parse().map_err(|_| bad())?
        } else {
            Ipv4Addr::LOCALHOST.into()
        };
        let local = if amp && !cfg!(test) {
            lan::local_ip()
        } else {
            let socket = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|_| failed())?;
            socket.connect((ip, 9)).map_err(|_| failed())?;
            socket.local_addr().map_err(|_| failed())?.ip()
        };
        let listener = TcpListener::bind((local, 0)).await.map_err(|_| failed())?;
        let key = format!("/{:032x}.wav", rand::random::<u128>());
        let url = format!(
            "http://{}{}",
            listener.local_addr().map_err(|_| failed())?,
            key
        );
        let (tx, _) = broadcast::channel::<(usize, Arc<[u8]>)>(16);
        let sender = tx.clone();
        let cast_receiver = receiver.is_some();
        let task = tokio::spawn(async move {
            let mut clients = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                Some(_)=clients.join_next(),if !clients.is_empty()=>{},
                result=listener.accept()=>{
                let Ok((mut s,addr))=result else{break};
                if !accept_peer(amp,local,ip,addr.ip())||clients.len()>=4{continue}
                let prefix=format!("GET {key} HTTP/1.");let mut rx=sender.subscribe();
                clients.spawn(async move{
                let mut req=[0;4096];let mut n=0;
                tokio::time::timeout(Duration::from_secs(3),async{
                while !req[..n].windows(4).any(|w|w==b"\r\n\r\n"){let count=s.read(&mut req[n..]).await?;if count==0{return Err(std::io::ErrorKind::InvalidData.into())}n+=count}Ok::<_,std::io::Error>(())
                }).await??;
                if !req[..n].starts_with(prefix.as_bytes()){return Ok(())}
                if cast_receiver {
                    // The default media receiver runs in a browser. Access is still IP and URL gated.
                    s.write_all(b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Type: audio/wav\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n").await?;
                }else{s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n").await?;
                }
                s.write_all(&header()).await?;
                if cast_receiver { prime_google(&mut s, &rx).await?; }
                let mut applied=0;while let Ok((lag,chunk))=rx.recv().await{
                if lag>applied{s.write_all(&vec![0;lag-applied]).await?;applied=lag;}
                let skip=(applied-lag).min(chunk.len());applied-=skip;s.write_all(&chunk[skip..]).await?}
                Ok::<_,std::io::Error>(())
                });
                }
                }
            }
        });
        let mut feed = Self {
            google: None,
            url,
            task,
            tx,
            device,
        };
        if let Some(d) = feed.device.clone() {
            let u = feed.url.clone();
            tokio::task::spawn_blocking(move || dlna::play(&d, &u))
                .await
                .map_err(|_| failed())?
                .map_err(|_| failed())?;
        }
        if let Some(g) = receiver {
            feed.google = Some(google::start(g, &feed.url).await?);
        }
        Ok(feed)
    }
}
impl Cast {
    fn live(&self, id: &str) -> bool {
        self.active
            .get(id)
            .is_some_and(|f| f.google.as_ref().is_none_or(|s| !s.volume.is_closed()))
    }
    fn outputs(&self) -> Value {
        let mut devices = vec![("obs", "OBS"), ("amp", "AMP receiver")];
        devices.extend(
            self.devices
                .iter()
                .map(|(id, d)| (id.as_str(), d.name.as_str())),
        );
        devices.extend(self.google.keys().map(|id| {
            (
                id.as_str(),
                self.speakers
                    .get(id)
                    .map_or(id.as_str(), |s| s.name.as_str()),
            )
        }));
        json!(
            devices
                .into_iter()
                .map(|(id, name)| Output {
                    id: id.into(),
                    name: name.into(),
                    active: self.live(id),
                    kind: if self.google.contains_key(id) {
                        "chromecast"
                    } else if self.devices.contains_key(id) {
                        "dlna"
                    } else {
                        id
                    }
                    .into(),
                    volume: self.volumes.get(id).copied().unwrap_or(1.0),
                    note: self.speakers.get(id).and_then(discovery::Speaker::note),
                    ms: self.delays.get(id).copied().unwrap_or(0)
                })
                .collect::<Vec<_>>()
        )
    }
    fn remove(&mut self, id: &str) {
        if let Some(mut f) = self.active.remove(id)
            && let Some(d) = f.device.take()
        {
            tokio::task::spawn_blocking(move || dlna::soap(&d, "Stop", ""));
        }
    }
    fn save_pins(
        &mut self,
        pins: BTreeMap<String, google::Device>,
        ctx: &Ctx,
    ) -> Result<(), ApiError> {
        if pins.len() > 256 {
            return Err(ApiError::new(
                ErrorCode::Failed,
                "Forget an unused speaker in Cast first.",
            ));
        }
        let mut settings = ctx.settings().get();
        settings["google_pins"] = json!(pins);
        ctx.settings().set(settings)?;
        self.pins = pins;
        Ok(())
    }
    fn remember(&mut self, id: &str, device: &google::Device, ctx: &Ctx) -> Result<(), ApiError> {
        if !self.speakers.contains_key(id) {
            return Ok(());
        }
        let mut pins = self.pins.clone();
        if pins
            .get(id)
            .is_some_and(|old| !old.pin.eq_ignore_ascii_case(&device.pin))
        {
            return Err(ApiError::new(ErrorCode::Failed, google::CHANGED));
        }
        pins.insert(id.into(), device.clone());
        self.save_pins(pins, ctx)?;
        self.google.insert(id.into(), device.clone());
        Ok(())
    }
    fn reconcile(&mut self, rows: Vec<discovery::Speaker>, ctx: &Ctx) -> Result<bool, ApiError> {
        let mut speakers: BTreeMap<_, _> = rows.into_iter().map(|s| (s.id.clone(), s)).collect();
        for (id, s) in &self.speakers {
            if self.live(id) {
                speakers.entry(id.clone()).or_insert_with(|| s.clone());
            }
        }
        let mut pins = self.pins.clone();
        let mut google = self.google.clone();
        google.retain(|k, _| !self.speakers.contains_key(k));
        for (id, s) in &speakers {
            let mut pin = String::new();
            if let Some(d) = pins.get_mut(id) {
                d.ip = s.ip;
                d.port = s.port;
                pin = d.pin.clone();
            } else if s.port == 8009
                && let Some(manual) = google.get(&format!("google-{}", s.ip))
            {
                pin = manual.pin.clone();
            }
            google.insert(
                id.clone(),
                google::Device {
                    ip: s.ip,
                    port: s.port,
                    pin,
                },
            );
        }
        if pins != self.pins {
            self.save_pins(pins, ctx)?
        }
        let changed = self.speakers != speakers;
        self.speakers = speakers;
        self.google = google;
        Ok(changed)
    }
    async fn update_tap(&mut self, ctx: &Ctx) {
        let enabled = self.active.keys().any(|id| self.live(id));
        if enabled != self.tap.is_some() {
            let _ = ctx
                .ask("player", "cast_tap", json!({"enabled":enabled}))
                .await;
            self.tap = enabled.then(|| ctx.clone());
        }
    }
    async fn run(&mut self, m: &str, p: Value, ctx: &Ctx) -> Result<Value, ApiError> {
        match m {
            "refresh_google" => {
                if self.reconcile(parse(p)?, ctx)? {
                    ctx.announce("cast.outputs", self.outputs());
                }
                return Ok(Value::Null);
            }
            "outputs" => {
                self.watch.store(
                    p["watch"].as_bool().unwrap_or(true),
                    std::sync::atomic::Ordering::Relaxed,
                );
                if p["discover"] == true {
                    let before = self.outputs();
                    let (rows, dlna) = tokio::join!(
                        discovery::scan(),
                        tokio::task::spawn_blocking(dlna::discover)
                    );
                    let changed = if let Some(rows) = rows {
                        self.reconcile(rows, ctx)?
                    } else {
                        false
                    };
                    if let Ok(Ok(found)) = dlna {
                        self.devices.retain(|id, _| self.active.contains_key(id));
                        for d in found {
                            self.devices
                                .insert(format!("dlna-{:x}", Sha256::digest(&d.control)), d);
                        }
                    }
                    if changed || before != self.outputs() {
                        ctx.announce("cast.outputs", self.outputs());
                    }
                }
                return Ok(self.outputs());
            }
            "forget" => {
                let forget = parse::<Forget>(p)?;
                let id = forget.output.as_str();
                let mut pins = self.pins.clone();
                if pins.remove(id).is_none() {
                    return Err(ApiError::new(
                        ErrorCode::NotFound,
                        "No saved speaker with this ID.",
                    ));
                }
                self.save_pins(pins, ctx)?;
                self.remove(id);
                if let Some(d) = self.google.get_mut(id) {
                    d.pin.clear()
                }
                self.reconcile(self.speakers.values().cloned().collect(), ctx)?;
                ctx.announce("cast.outputs", self.outputs());
            }
            "start" => {
                let ids = parse::<Start>(p)?.outputs;
                if ids.is_empty()
                    || ids.len() > 16
                    || ids.iter().any(|id| {
                        !matches!(id.as_str(), "obs" | "amp")
                            && !self.devices.contains_key(id)
                            && !self.google.contains_key(id)
                    })
                {
                    return Err(bad());
                }
                let mut pending = tokio::task::JoinSet::new();
                for id in ids.into_iter().collect::<std::collections::BTreeSet<_>>() {
                    if !self.live(&id) {
                        let receiver = self.google.get(&id).cloned();
                        let d = self.devices.get(&id).cloned();
                        let amp = id == "amp";
                        pending.spawn(async move { (id, Feed::open(amp, d, receiver).await) });
                    }
                }
                let mut failure: Option<ApiError> = None;
                while let Some(result) = pending.join_next().await {
                    let (id, result) = result.map_err(|_| failed())?;
                    match result {
                        Ok(f) => {
                            if let Some(session) = &f.google {
                                if let Err(e) = self.remember(&id, &session.device, ctx) {
                                    failure = Some(e);
                                    continue;
                                }
                                if let Some(volume) = self.volumes.get(&id) {
                                    let _ = session.volume.send(Some(*volume));
                                }
                            }
                            self.active.insert(id, f);
                        }
                        Err(e) => {
                            if failure.is_none() || e.message == google::CHANGED {
                                failure = Some(e)
                            }
                        }
                    }
                }
                if let Some(e) = failure {
                    self.update_tap(ctx).await;
                    ctx.announce("cast.state", self.outputs());
                    return Err(e);
                }
            }
            "stop" => {
                if let Some(id) = parse::<Stop>(p)?.output {
                    self.remove(&id)
                } else {
                    for id in self.active.keys().cloned().collect::<Vec<_>>() {
                        self.remove(&id)
                    }
                }
            }
            "set_volume" => {
                let invalid = || ApiError::new(ErrorCode::BadParams, "Volume is 0 to 1.");
                let v = parse::<Volume>(p).map_err(|_| invalid())?;
                if !(0.0..=1.0).contains(&v.volume) {
                    return Err(invalid());
                }
                if !matches!(v.output.as_str(), "obs" | "amp")
                    && !self.devices.contains_key(&v.output)
                    && !self.google.contains_key(&v.output)
                {
                    return Err(ApiError::new(
                        ErrorCode::NotFound,
                        format!("No output called {}.", v.output),
                    ));
                }
                let mut next = self.volumes.clone();
                next.insert(v.output.clone(), v.volume);
                let mut s = ctx.settings().get();
                s["volumes"] = json!(next);
                ctx.settings().set(s)?;
                self.volumes = next;
                if let Some(session) = self.active.get(&v.output).and_then(|f| f.google.as_ref()) {
                    session.volume.send(Some(v.volume)).map_err(|_| failed())?;
                }
            }
            "set_delay" => {
                let d = parse::<Delay>(p)?;
                if !(-5000..=5000).contains(&d.ms)
                    || (!matches!(d.output.as_str(), "obs" | "amp")
                        && !self.devices.contains_key(&d.output)
                        && !self.google.contains_key(&d.output))
                {
                    return Err(bad());
                }
                let mut next = self.delays.clone();
                next.insert(d.output, d.ms);
                let mut s = ctx.settings().get();
                s["delays"] = json!(next);
                ctx.settings().set(s)?;
                self.delays = next;
            }
            "obs_feed_url" | "amp_feed_url" => {
                return self
                    .active
                    .get(if m == "obs_feed_url" { "obs" } else { "amp" })
                    .map(|f| json!(f.url))
                    .ok_or_else(failed);
            }
            "push_pcm" => {
                if self
                    .active
                    .values()
                    .any(|f| f.google.as_ref().is_some_and(|s| s.volume.is_closed()))
                {
                    self.active
                        .retain(|_, f| f.google.as_ref().is_none_or(|s| !s.volume.is_closed()));
                    self.update_tap(ctx).await;
                    ctx.announce("cast.state", self.outputs());
                }
                let samples = parse::<Audio>(p)?.samples;
                if samples.is_empty() || samples.len() > 96000 || !samples.len().is_multiple_of(2) {
                    return Err(bad());
                }
                let bytes: Arc<[u8]> = samples
                    .iter()
                    .copied()
                    .flat_map(i16::to_le_bytes)
                    .collect::<Vec<_>>()
                    .into();
                let min = self
                    .active
                    .keys()
                    .map(|k| self.delays.get(k).copied().unwrap_or(0))
                    .min()
                    .unwrap_or(0)
                    .min(0);
                for (id, feed) in &self.active {
                    let shift = self.delays.get(id).copied().unwrap_or(0) - min;
                    let gain = if feed.google.is_some() {
                        1.0
                    } else {
                        self.volumes.get(id).copied().unwrap_or(1.0)
                    };
                    let pcm = if gain == 1.0 {
                        bytes.clone()
                    } else {
                        samples
                            .iter()
                            .flat_map(|s| ((*s as f32 * gain).round() as i16).to_le_bytes())
                            .collect::<Vec<_>>()
                            .into()
                    };
                    let _ = feed.tx.send((shift as usize * 192, pcm));
                }
                return Ok(Value::Null);
            }
            _ => return Err(bad()),
        }
        self.update_tap(ctx).await;
        let outputs = self.outputs();
        if matches!(m, "set_volume" | "set_delay") {
            ctx.announce("cast.outputs", &outputs);
        }
        ctx.announce("cast.state", &outputs);
        Ok(outputs)
    }
}

#[async_trait::async_trait]
impl Engine for Cast {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "cast".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: vec![
                MethodSpec {
                    timeout_ms: 12000,
                    ..MethodSpec::local("outputs")
                },
                MethodSpec {
                    timeout_ms: 10000,
                    ..MethodSpec::local("start")
                },
                MethodSpec::local("stop"),
                MethodSpec::local("set_volume"),
                MethodSpec::local("set_delay"),
                MethodSpec::local("obs_feed_url"),
                MethodSpec::local("amp_feed_url"),
                MethodSpec::local("forget"),
                MethodSpec {
                    allowed: vec![OriginKind::Engine],
                    timeout_ms: 8000,
                    ..MethodSpec::local("refresh_google")
                },
                MethodSpec {
                    allowed: vec![OriginKind::LocalUi, OriginKind::Engine],
                    ..MethodSpec::local("push_pcm")
                },
            ],
            topics: vec!["cast.state".into(), "cast.outputs".into()],
            module: Some("cast".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _ctx: Ctx) -> Result<(), ApiError> {
        if let Some(config) = _ctx.settings().get().get("google") {
            let pins: BTreeMap<Ipv4Addr, String> = parse(config.clone())?;
            if pins.len() > 64 {
                return Err(bad());
            }
            for (ip, pin) in pins {
                self.google
                    .insert(format!("google-{ip}"), google::Device::configured(ip, pin)?);
            }
        }
        if let Some(v) = _ctx.settings().get().get("volumes") {
            self.volumes = parse(v.clone())?;
            if self.volumes.values().any(|v| !(0.0..=1.0).contains(v)) {
                return Err(bad());
            }
        }
        if let Some(d) = _ctx.settings().get().get("delays") {
            self.delays = parse(d.clone())?;
            if self.delays.values().any(|v| !(-5000..=5000).contains(v)) {
                return Err(bad());
            }
        }
        if let Some(pins) = _ctx.settings().get().get("google_pins") {
            self.pins = parse(pins.clone())?;
            for d in self.pins.values() {
                if d.port == 0 {
                    return Err(bad());
                }
                google::Device::configured(d.ip, d.pin.clone())?;
            }
        }
        #[cfg(not(test))]
        {
            let watch = self.watch.clone();
            self.refresh = Some(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let mut initial = true;
                loop {
                    // Browse off the engine task so Player PCM keeps flowing.
                    if (initial || watch.load(std::sync::atomic::Ordering::Relaxed))
                        && let Some(rows) = discovery::scan().await
                    {
                        let _ = _ctx.ask("cast", "refresh_google", rows).await;
                    }
                    initial = false;
                    tokio::time::sleep(Duration::from_secs(300)).await;
                }
            }));
        }
        Ok(())
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        if let Origin::Engine { engine } = &r.origin
            && !matches!(
                (r.method.as_str(), engine.as_str()),
                ("push_pcm", "player") | ("refresh_google", "cast")
            )
        {
            return Outcome::error(ErrorCode::Denied, "This engine cannot control Cast.");
        }
        match self.run(&r.method, r.params, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        if let Some(refresh) = self.refresh.take() {
            refresh.abort()
        }
        if let Some(ctx) = self.tap.take() {
            let _ = ctx
                .ask("player", "cast_tap", json!({"enabled":false}))
                .await;
        }
        for id in self.active.keys().cloned().collect::<Vec<_>>() {
            self.remove(&id)
        }
    }
}
#[cfg(test)]
mod tests;
