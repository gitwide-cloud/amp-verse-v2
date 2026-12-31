mod browser;
mod media;
use super::web_grants::Grants;
pub(super) use browser::{browser_devices, revoke_browser};
struct Session {
    device: String,
    admin: bool,
    browser: bool,
}

use super::*;
use axum::{
    extract::{
        FromRequestParts,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, task::JoinSet, time::timeout};

type Tickets = Arc<Mutex<Grants>>;
#[derive(Clone)]
struct Site {
    ctx: Ctx,
    address: SocketAddr,
    grants: Tickets,
    hostname: String,
    browsers: Arc<Mutex<browser::Browsers>>,
}
pub(super) struct Gateway {
    site: Site,
    task: tokio::task::JoinHandle<()>,
    leaf: String,
    root: String,
    started: Instant,
    setup: tokio::task::JoinHandle<()>,
}
impl Drop for Gateway {
    fn drop(&mut self) {
        if let Ok(mut tickets) = self.site.grants.lock() {
            *tickets = Grants::default()
        }
        self.task.abort();
        self.setup.abort();
        if let Ok(mut b) = self.site.browsers.lock() {
            *b = Default::default()
        }
    }
}
impl Gateway {
    pub fn root_cert(&self) -> &str {
        &self.root
    }
    pub fn pair_code(&self) -> Result<Value> {
        Ok(self.site.browsers.lock().map_err(|_| failed())?.code())
    }
    pub fn revoke(&self, id: &str) {
        if let Ok(mut b) = self.site.browsers.lock() {
            b.revoke(id)
        }
        if let Ok(mut grants) = self.site.grants.lock() {
            grants.revoke(id)
        }
    }
    fn issue(&self, device: String, ip: IpAddr, admin: bool) -> Result<Value> {
        let (token, proof) = self.site.grants.lock().map_err(|_| failed())?.issue(
            device,
            ip,
            admin,
            Instant::now(),
        )?;
        Ok(
            json!({"url":format!("https://{}/?session={token}#/",self.site.address),"fingerprint":transport::fingerprint(&self.leaf)?,"certificate":self.leaf,"authority":self.root,"proof":proof}),
        )
    }
    async fn start(ctx: Ctx, address: SocketAddr, identity: web_ca::Identity) -> Result<Self> {
        let listener = TcpListener::bind(address)
            .await
            .map_err(|_| ApiError::new(ErrorCode::Busy, "The secure web port is in use."))?;
        let site = Site {
            hostname: format!(
                "{}.local:{}",
                pair_link::slug(&discovery::name(&ctx)),
                address.port()
            ),
            browsers: Arc::new(Mutex::new(browser::Browsers::load(&ctx.data_dir())?)),
            ctx,
            address,
            grants: Default::default(),
        };
        let setup = super::web_setup::start(address, &identity.root).await?;
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(identity.config));
        let state = site.clone();
        let task = tokio::spawn(async move {
            let mut jobs = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_)=jobs.join_next()=>{},
                    incoming=listener.accept(), if jobs.len()<64=>{
                        let Ok((stream,peer))=incoming else {break};
                        if !lan(peer.ip()) && !matches!(peer.ip().to_canonical(),IpAddr::V4(a) if a.octets()[0]==100 && (64..=127).contains(&a.octets()[1])){continue}
                        let tls=acceptor.clone();
                        let state=state.clone();
                        jobs.spawn(async move {
                            let Ok(Ok(stream))=timeout(Duration::from_secs(5),tls.accept(stream)).await else{return};
                            let service=service_fn(move |req:hyper::Request<Incoming>| {
                                let state=state.clone();
                                async move {
                                    let reply=state.handle(req.map(axum::body::Body::new),peer.ip()).await;
                                    Ok::<_,std::convert::Infallible>(protect(reply,state.address,&state.hostname))
                                }
                            });
                            let _=timeout(Duration::from_secs(30),hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream),service).with_upgrades()).await;
                        });
                    }
                }
            }
        });
        Ok(Self {
            site,
            task,
            leaf: identity.leaf,
            root: identity.root,
            setup,
            started: Instant::now(),
        })
    }
}
fn protect(mut reply: Response, address: SocketAddr, hostname: &str) -> Response {
    let headers = reply.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY,format!("default-src 'self'; connect-src 'self' https://itunes.apple.com/search https://raw.githubusercontent.com/gitwide-cloud/amp-verse-v2/main/skins/ https://api.github.com/repos/gitwide-cloud/amp-verse-v2/contents/skins/ wss://{address} wss://{hostname}; img-src 'self' https: data: blob:; media-src 'self' blob:; style-src 'self'; script-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'").parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    reply
}
fn header<'a>(h: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = h.get_all(key).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}
fn same_origin(h: &HeaderMap, address: SocketAddr, hostname: &str, websocket: bool) -> bool {
    let Some(host) = header(h, "host") else {
        return false;
    };
    let origin = format!("https://{host}");
    (host == address.to_string() || host == hostname)
        && !h
            .get_all("sec-fetch-site")
            .iter()
            .any(|v| v != "same-origin" && v != "none")
        && ((!websocket && !h.contains_key("origin"))
            || header(h, "origin") == Some(origin.as_str()))
}
impl Site {
    fn session(&self, cookie: &str, ip: IpAddr) -> Option<Session> {
        if let Some(token) = cookie.strip_prefix("browser:") {
            return Some(Session {
                device: self
                    .browsers
                    .lock()
                    .ok()?
                    .get(token, &self.ctx.data_dir())?,
                admin: false,
                browser: true,
            });
        }
        let s = self.grants.lock().ok()?.get(cookie, ip, Instant::now())?;
        Some(Session {
            device: s.device,
            admin: s.admin,
            browser: false,
        })
    }
    async fn handle(&self, req: axum::extract::Request, ip: IpAddr) -> Response {
        let (mut parts, body) = req.into_parts();
        let forbidden = || StatusCode::FORBIDDEN.into_response();

        // A link from the plain HTTP certificate page is a cross-site navigation.
        // Keep strict Origin checks on POST, the websocket, assets and authenticated routes.
        if parts.method == "GET"
            && matches!(parts.uri.path(), "/" | "/web/pair")
            && parts.uri.query().is_none()
            && header(&parts.headers, "sec-fetch-mode") == Some("navigate")
            && header(&parts.headers, "sec-fetch-dest") == Some("document")
        {
            parts.headers.remove("sec-fetch-site");
        }
        let h = &parts.headers;
        let retire = parts.method == "DELETE" && parts.uri.path() == "/_amp/session";
        let pair = parts.uri.path() == "/web/pair";
        let post = pair && parts.method == "POST";
        if (parts.method != "GET" && !retire && !post)
            || !same_origin(
                h,
                self.address,
                &self.hostname,
                post || parts.uri.path() == "/api",
            )
        {
            return forbidden();
        }
        if post {
            return browser::pair(self, hyper::Request::from_parts(parts, body), ip).await;
        }
        if pair {
            return browser::form(h, discovery::easy_pair(&self.ctx, ip));
        }
        let path = parts.uri.path();
        if path == "/"
            && let Some(token) = parts.uri.query().and_then(|q| q.strip_prefix("session="))
        {
            let Some(proof) = header(h, "x-amp-proof") else {
                return forbidden();
            };
            let Some(cookie) = self
                .grants
                .lock()
                .ok()
                .and_then(|mut g| g.exchange(token, proof, ip, Instant::now()))
            else {
                return forbidden();
            };
            return (StatusCode::SEE_OTHER,[(header::LOCATION,"/".to_string()),(header::SET_COOKIE,format!("__Host-amp_view={cookie}; Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200"))]).into_response();
        }
        let cookies = header(h, "cookie").unwrap_or("");
        let get = |key: &str| {
            cookies
                .split(';')
                .find_map(|s| s.trim().strip_prefix(key))
                .filter(|v| v.len() == 43)
        };
        let Some(cookie) = get("__Host-amp_view=")
            .map(str::to_owned)
            .filter(|v| self.session(v, ip).is_some())
            .or_else(|| {
                get("amp_device=")
                    .map(|v| format!("browser:{v}"))
                    .filter(|v| self.session(v, ip).is_some())
            })
        else {
            if path == "/" || path == "/index.html" {
                return axum::response::Redirect::to("/web/pair").into_response();
            }
            return forbidden();
        };
        if path.starts_with("/media/") {
            let Some(s) = self.session(&cookie, ip) else {
                return forbidden();
            };
            let Ok(limits) = profile_limits(&self.ctx, &s.device).await else {
                return forbidden();
            };
            return media::serve_for(&self.ctx, &parts.uri, h, limits).await;
        }
        if retire {
            if cookie.starts_with("browser:") {
                return forbidden();
            }
            self.retire(&cookie);
            return StatusCode::NO_CONTENT.into_response();
        }
        if path == "/api" {
            let Ok(ws) = WebSocketUpgrade::from_request_parts(&mut parts, &()).await else {
                return forbidden();
            };
            let site = self.clone();
            return ws
                .max_message_size(1536 * 1024) // A 1 MiB source chunk expands in base64.
                .on_upgrade(move |socket| site.serve(socket, cookie, ip));
        }
        let path = if path == "/" {
            "index.html"
        } else {
            path.trim_start_matches('/')
        };
        if let Some((mime, data)) = launcher::web_asset(path) {
            return ([(header::CONTENT_TYPE, mime)], data).into_response();
        }
        StatusCode::NOT_FOUND.into_response()
    }
    fn retire(&self, cookie: &str) {
        if let Ok(mut grants) = self.grants.lock() {
            grants.retire(cookie);
        }
    }
    async fn serve(self, ws: WebSocket, cookie: String, ip: IpAddr) {
        tokio::select! {
            _=self.messages(ws,&cookie,ip)=>{},
            _=async {
                while self.session(&cookie,ip).is_some(){tokio::time::sleep(Duration::from_millis(350)).await}
            }=>{}
        }
        // The native adapter owns this session across reloads and transient
        // socket loss. Window close sends DELETE. Device revocation, role
        // changes and the original session expiry remain authoritative.
    }
    async fn messages(&self, mut ws: WebSocket, cookie: &str, ip: IpAddr) {
        use tokio::sync::broadcast::error::RecvError;
        // The host may be starting its event forwarder. Requests still work
        // without a live subscription, including on a freshly opened view.
        let mut events = launcher::web_events();
        let mut topics = std::collections::HashSet::<String>::new();

        loop {
            let frame = tokio::select! {
                event=async {
                    match events.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                }=>{
                    match event{
                        Ok(event) if (event_allowed(&event.topic,&topics) || (admin_event(&event.topic,&topics) && self.session(cookie,ip).is_some_and(|s| s.admin && !s.browser))) && (!cookie.starts_with("browser:") || event.topic=="library.changed")=>{
                            let Some(session)=self.session(cookie,ip) else{break};
                            if !matches!(event.topic.as_str(),"library.changed"|"playlists.changed"|"player.position") && !matches!(profile_limits(&self.ctx,&session.device).await,Ok(v) if v.is_null() || v["admin"]==true){continue}
                            let Ok(data)=serde_json::to_string(&Envelope::Announcement(public_event(event))) else{break};
                            if ws.send(Message::Text(data.into())).await.is_err(){break}
                        }
                        Err(RecvError::Closed)=>break,
                        _=>{}
                    }
                    continue
                },
                frame=ws.recv()=>frame,
            };
            let Some(Ok(Message::Text(text))) = frame else {
                break;
            };
            let request = match serde_json::from_str::<Envelope>(&text) {
                Ok(Envelope::Request(req)) => req,
                Ok(Envelope::Subscribe { topics: requested }) => {
                    if topics.len() + requested.len() > 512
                        || requested.iter().any(|s| s.len() > 128)
                    {
                        break;
                    }
                    topics.extend(requested);
                    continue;
                }
                Ok(Envelope::Unsubscribe { topics: requested }) => {
                    for topic in requested {
                        topics.remove(&topic);
                    }
                    continue;
                }
                _ => break,
            };
            let Some(session) = self.session(cookie, ip) else {
                break;
            };
            let id = request.id;
            let result = self.dispatch(&session, request, ip).await;
            if self.session(cookie, ip).is_none() {
                break;
            }
            let Ok(text) = serde_json::to_string(&Envelope::Reply(Reply {
                id,
                outcome: result,
            })) else {
                break;
            };
            if ws.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    }
    async fn dispatch(&self, s: &Session, req: Request, ip: IpAddr) -> Outcome {
        let engine = req.engine.as_str();
        let method = req.method.as_str();
        // This view can never own the host's first-run setup.
        if (engine, method) == ("core", "setup_status") {
            return Outcome::Ok(json!({"done":true}));
        }
        if (engine, method) == ("server", "remote_status") {
            // The ticket only caps privileges. The household role can change while open.
            let admin = s.admin && !s.browser && matches!(
                self.ctx.ask(
                    "server",
                    "web_admin",
                    json!({"device":s.device,"ip":ip,"engine":"server","method":"web_authority","params":{}}),
                ).await,
                Outcome::Ok(Value::Bool(true))
            );
            return Outcome::Ok(
                json!({"host":true,"paired":true,"admin":admin,"name":discovery::name(&self.ctx),"admin_set":self.ctx.data_dir().join(PASSWORD_FILE).exists()}),
            );
        }
        if s.browser
            && !matches!(
                (engine, method),
                ("core", "manifest" | "modules" | "ping")
                    | ("library", "songs" | "song" | "stats")
                    | ("playlists", "get" | "list")
            )
        {
            return Outcome::Error(denied());
        }
        if member_allowed(engine, method) {
            let guard = if engine == "library" {
                None
            } else {
                match profile_media::Guard::check(&self.ctx, &s.device, engine, method, &req.params)
                    .await
                {
                    Ok(g) => Some(g),
                    Err(e) => return Outcome::Error(e),
                }
            };
            // Preserve the existing controller checks and Remote's narrow playback
            // method list. Native files and credentials are never parameters here.
            if matches!(engine, "dj" | "dj.ai") || (engine == "player" && method != "set_queue") {
                let result=self.ctx.ask("remote","apply_control",json!({"ip":ip,"controller":true,"command":{"engine":engine,"method":method,"params":req.params}})).await;
                return profile_media::project(&self.ctx, guard, method, result).await;
            }
            let mut params = req.params;
            if engine == "library" {
                let limits = match profile_limits(&self.ctx, &s.device).await {
                    Ok(v) => v,
                    Err(e) => return Outcome::Error(e),
                };
                if params.is_null() {
                    params = json!({});
                }
                let Some(fields) = params.as_object_mut() else {
                    return Outcome::Error(bad());
                };
                fields.insert("_limits".into(), limits);
            }
            let mut result = self.ctx.ask(engine, method, params).await;
            if (engine, method) == ("library", "song")
                && let Outcome::Ok(Value::Object(song)) = &mut result
            {
                song.insert("path".into(), Value::String(String::new()));
            }
            return profile_media::project(&self.ctx, guard, method, result).await;
        }
        if s.admin
            && !s.browser
            && (admin_allowed(engine, method, &req.params)
                || !host_only(engine, method, &req.params))
        {
            return self.ctx.ask("server","web_admin",json!({"device":s.device,"ip":ip,"engine":engine,"method":method,"params":req.params})).await;
        }
        Outcome::Error(denied())
    }
}
fn public_event(mut event: Announcement) -> Announcement {
    // A deletion or a visibility switch can name tracks that are already private.
    // The library screens use this topic solely as a signal to reload a filtered page.
    if event.topic == "playlists.changed" {
        event.data = json!({});
    }
    if event.topic == "library.changed" {
        event.data = json!({"added":[],"changed":[],"removed":[],"ids":[]});
    }
    event
}
#[test]
fn library_change_notifications_do_not_report_private_identifiers() {
    let event = public_event(Announcement {
        engine: "library".parse().unwrap(),
        topic: "library.changed".into(),
        seq: 23,
        data: json!({"removed":["private"],"ids":["private"],"title":"private"}),
    });
    assert_eq!(event.seq, 23);
    assert_eq!(
        event.data,
        json!({"added":[],"changed":[],"removed":[],"ids":[]})
    );
}
/// An unlocked admin's remote view hears what the server's own screens hear, except host,
/// server and core messages (pairing, launcher and engine control).
fn admin_event(topic: &str, subscriptions: &std::collections::HashSet<String>) -> bool {
    !["host.", "server.", "core."]
        .iter()
        .any(|p| topic.starts_with(p))
        && subscriptions.iter().any(|s| {
            s == topic
                || s.strip_suffix(".*").is_some_and(|prefix| {
                    topic
                        .strip_prefix(prefix)
                        .is_some_and(|end| end.starts_with('.'))
                })
        })
}
fn event_allowed(topic: &str, subscriptions: &std::collections::HashSet<String>) -> bool {
    matches!(
        topic,
        "player.state"
            | "player.position"
            | "player.queue"
            | "library.changed"
            | "playlists.changed"
            | "dj.decks"
            | "dj.ai.plan"
            | "dj.ai.requests"
    ) && subscriptions.iter().any(|s| {
        s == topic
            || s.strip_suffix(".*").is_some_and(|prefix| {
                topic
                    .strip_prefix(prefix)
                    .is_some_and(|end| end.starts_with('.'))
            })
    })
}
#[test]
fn subscriptions_never_include_admin_or_host_messages() {
    let patterns = [
        "player.*",
        "host.*",
        "server.*",
        "core.*",
        "library.changed",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert!(event_allowed("player.position", &patterns));
    assert!(event_allowed("library.changed", &patterns));
    assert!(!event_allowed("server.launcher", &patterns));
    assert!(!event_allowed("host.open_file", &patterns));
    assert!(!event_allowed("core.engines", &patterns));
    assert!(!event_allowed("dj.decks", &patterns));
}
fn member_allowed(engine: &str, method: &str) -> bool {
    matches!(
        (engine, method),
        ("core", "manifest" | "modules" | "ping")
            | ("library", "songs" | "song" | "stats" | "artwork")
            | ("playlists", "get" | "list" | "play")
            | (
                "player",
                "play"
                    | "pause"
                    | "stop"
                    | "seek"
                    | "state"
                    | "position"
                    | "next"
                    | "previous"
                    | "queue"
                    | "set_queue"
                    | "enqueue"
                    | "set_volume"
            )
            | (
                "dj",
                "state"
                    | "load"
                    | "play"
                    | "pause"
                    | "cue"
                    | "sync"
                    | "set_tempo"
                    | "set_filter"
                    | "set_eq"
                    | "set_fader"
                    | "set_crossfader"
            )
            | (
                "dj.ai",
                "requests" | "plan" | "skip" | "play_next" | "mix_now" | "remove_request"
            )
    )
}
pub(super) fn admin_profile(method: &str) -> bool {
    matches!(
        method,
        "profiles"
            | "profile_capabilities"
            | "profile_create"
            | "profile_link"
            | "profile_answer_link"
            | "profile_unlink"
            | "device_rename"
            | "profile_rename"
            | "profile_set_parents"
            | "profile_set_child"
            | "profile_set_limits"
            | "profile_set_role"
            | "profile_reset_password"
            | "profile_remove"
    )
}
/// What an unlocked server admin may not do from another device's remote view (#327).
/// Everything else runs with the server's own UI rights. Keep this list explicit.
pub(super) fn host_only(engine: &str, method: &str, params: &Value) -> bool {
    let lower = method.to_ascii_lowercase();
    // Native OS actions on the server machine.
    if [
        "pick_",
        "open_",
        "reveal",
        "show_in_",
        "shutdown",
        "quit",
        "restart_host",
        "exit",
    ]
    .iter()
    .any(|w| lower.starts_with(w) || lower.contains(&format!("_{w}")))
    {
        return true;
    }
    // Secrets and key material never leave the server.
    if lower.contains("key_exchange")
        || lower.contains("offer_key")
        || lower.contains("secret")
        || lower.contains("keychain")
        || lower.contains("password_hash")
    {
        return true;
    }
    match engine {
        // Pairing, admin passwords, partners and the gateway itself stay on the server.
        "server" | "host" | "ui" => true,
        "skins" => matches!(method, "import" | "apply" | "remove"),
        // Settings of the server, genius and add-on engines carry keys and trust decisions.
        "core" => {
            !matches!(
                method,
                "manifest" | "modules" | "ping" | "settings.get" | "settings.set"
            ) || matches!(
                params["engine"].as_str(),
                Some("server" | "genius" | "addons" | "core")
            )
        }
        // Sharing podcast transcripts with an add-on needs the server's own confirmation.
        // Installing native code on the server keeps its own confirm flow on the server.
        "addons" => {
            matches!(method, "app_install" | "upload_package" | "import")
                || (method == "inspect" && params.get("path").is_some())
                || (method == "grant" && params["permission"] == "podcasts.transcript")
        }
        // Remote profile administration goes through profile_dispatch (admin_profile).
        "remote" => admin_profile(method),
        // Key setup, and playing an arbitrary file path on the server.
        "genius" => matches!(method, "setup" | "set_key"),
        "player" => method == "play_file",
        _ => false,
    }
}
fn admin_allowed(engine: &str, method: &str, params: &Value) -> bool {
    if engine == "remote" {
        return admin_profile(method);
    }
    if engine == "core" && !matches!(params["engine"].as_str(), Some("ui" | "player")) {
        return false;
    }
    matches!(
        (engine, method),
        ("core", "settings.get" | "settings.set")
            | ("library", "folders" | "rescan" | "home")
            | (
                "downloader",
                "upload_source" | "inspect_source" | "add_source"
            )
            | ("addons", "list" | "app_check" | "app_status")
            | ("server", "devices" | "backups" | "backup_now")
    )
}
impl Server {
    pub(super) async fn web_unlocked(&mut self, ctx: &Ctx, device: &str) -> Result<bool> {
        self.registry()?.controller(device)?.ok_or_else(denied)?;
        self.refresh_authority(ctx, device).await
    }
    pub(super) async fn issue_view(
        &mut self,
        ctx: &Ctx,
        device: String,
        ip: IpAddr,
    ) -> Result<Value> {
        if ctx.settings().get()["lan"] != true
            || ctx.settings().get()["web"]["lan_enabled"] == false
            || !discovery::same_lan(ip)
            || !launcher::has_web_assets()
        {
            return Err(denied());
        }
        // Only registered LAN controllers have passwordless control rights.
        // A sync partner cannot escalate those rights by opening a web view.
        let admin = self.web_unlocked(ctx, &device).await?;
        self.ensure_gateway(ctx).await?;
        self.web
            .as_ref()
            .ok_or_else(failed)?
            .issue(device, ip, admin)
    }
    pub(super) async fn ensure_gateway(&mut self, ctx: &Ctx) -> Result<()> {
        if !self.web_enabled(ctx) {
            return Err(denied());
        }
        let mut address = self.listener.as_ref().ok_or_else(failed)?.address;
        address.set_port(18793);
        if !discovery::same_lan(address.ip()) {
            return Err(denied());
        }
        if self.web.as_ref().is_none_or(|web| {
            web.task.is_finished()
                || web.site.address != address
                || web.started.elapsed().as_secs() > 366 * 86400
        }) {
            self.web = None;
            let dir = self.profile.clone();
            let name = discovery::name(ctx);
            let identity =
                tokio::task::spawn_blocking(move || web_ca::issue(&dir, &name, address.ip()))
                    .await
                    .map_err(|_| failed())??;
            self.web = Some(Gateway::start(ctx.clone(), address, identity).await?);
        }

        Ok(())
    }
}
#[test]
fn web_host_and_websocket_origin_must_match_exactly() {
    let addr = "192.168.1.2:18793".parse().unwrap();
    let mut h = HeaderMap::new();
    h.insert(header::HOST, "192.168.1.2:18793".parse().unwrap());
    assert!(same_origin(&h, addr, "test.local:18793", false));
    assert!(!same_origin(&h, addr, "test.local:18793", true));
    for value in [
        "null",
        "http://192.168.1.2:18793",
        "https://192.168.1.2:18794",
        "https://evil.example",
    ] {
        h.insert(header::ORIGIN, value.parse().unwrap());
        assert!(!same_origin(&h, addr, "test.local:18793", true));
    }
    h.insert(header::ORIGIN, "https://192.168.1.2:18793".parse().unwrap());
    assert!(same_origin(&h, addr, "test.local:18793", true));
    h.append(header::ORIGIN, "https://evil.example".parse().unwrap());
    assert!(!same_origin(&h, addr, "test.local:18793", true));
    h.remove(header::ORIGIN);
    h.insert(header::HOST, "evil.example".parse().unwrap());
    assert!(!same_origin(&h, addr, "test.local:18793", false));
}
#[test]
fn playback_session_never_gives_administration() {
    for method in ["upload_package", "inspect", "import"] {
        let p = json!({"path":"fixture.ampaddon"});
        assert!(host_only("addons", method, &p));
        assert!(!admin_allowed("addons", method, &p));
    }
    assert!(member_allowed("library", "songs"));
    for (engine, method) in [
        ("core", "settings.get"),
        ("core", "settings.set"),
        ("server", "devices"),
        ("server", "incoming"),
        ("addons", "app_install"),
        ("player", "play_file"),
    ] {
        assert!(!member_allowed(engine, method));
    }
    for (engine, method) in [
        ("server", "incoming"),
        ("server", "set_desktop_keys"),
        ("server", "admin_claim"),
        ("server", "set_admin_password"),
        ("server", "set_role"),
        ("server", "offer_key"),
        ("genius", "setup"),
        ("genius", "key_exchange"),
        ("addons", "app_install"),
    ] {
        assert!(!member_allowed(engine, method));
        assert!(!admin_allowed(engine, method, &Value::Null));
    }
    for engine in ["server", "genius", "addons", "remote", "discord", "core"] {
        assert!(!admin_allowed(
            "core",
            "settings.get",
            &json!({"engine":engine})
        ));
        assert!(!admin_allowed(
            "core",
            "settings.set",
            &json!({"engine":engine})
        ));
    }
    assert!(admin_allowed(
        "core",
        "settings.get",
        &json!({"engine":"ui"})
    ));
}

#[test]
fn unlocked_admin_reaches_screens_but_never_host_actions() {
    for (engine, method) in [
        ("addons", "list"),
        ("addons", "grant"),
        ("bookshelf", "list"),
        ("bookshelf", "server_list"),
        ("lab", "status"),
        ("downloader", "queue"),
        ("podcasts", "list"),
        ("cast", "outputs"),
        ("remote", "requests"),
        ("remote", "share_grant"),
        ("library", "set_visibility"),
        ("playlists", "rename"),
        ("genius", "analyze"),
    ] {
        assert!(!host_only(engine, method, &json!({})), "{engine}.{method}");
    }
    for (engine, method, params) in [
        ("server", "offer_key", json!({})),
        ("server", "set_admin_password", json!({})),
        ("server", "incoming", json!({})),
        ("host", "open_file", json!({})),
        ("library", "pick_folder", json!({})),
        ("library", "open_in_explorer", json!({})),
        ("genius", "key_exchange", json!({})),
        ("genius", "setup", json!({})),
        ("player", "play_file", json!({})),
        ("core", "setup_status", json!({})),
        ("core", "settings.set", json!({"engine":"server"})),
        ("core", "settings.get", json!({"engine":"genius"})),
        (
            "addons",
            "grant",
            json!({"permission":"podcasts.transcript"}),
        ),
        ("remote", "profile_set_role", json!({})),
    ] {
        assert!(host_only(engine, method, &params), "{engine}.{method}");
    }
    let subs = ["addons.*", "server.*", "bookshelf.changed"]
        .into_iter()
        .map(String::from)
        .collect();
    assert!(admin_event("addons.changed", &subs));
    assert!(admin_event("bookshelf.changed", &subs));
    assert!(!admin_event("server.launcher", &subs));
}

#[tokio::test]
async fn web_exchange_strips_ticket_and_denies_admin_and_replays() {
    let profile = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_path_buf());
    let address = "192.168.1.1:18793".parse().unwrap();
    let site = Site {
        hostname: "test.local:18793".into(),
        browsers: Default::default(),
        ctx,
        address,
        grants: Default::default(),
    };
    let ip = "192.168.1.2".parse().unwrap();
    let (ticket, proof) = site
        .grants
        .lock()
        .unwrap()
        .issue("phone".into(), ip, false, Instant::now())
        .unwrap();
    let redeem = |proof: &str| {
        hyper::Request::get(format!("/?session={ticket}"))
            .header("host", address.to_string())
            .header("x-amp-proof", proof)
            .body(axum::body::Body::empty())
            .unwrap()
    };
    assert_eq!(
        site.handle(redeem(""), ip).await.status(),
        StatusCode::FORBIDDEN
    );
    let response = site.handle(redeem(&proof), ip).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/");
    let cookie = header(response.headers(), "set-cookie").unwrap();
    for attr in ["Secure", "HttpOnly", "SameSite=Strict", "Max-Age=43200"] {
        assert!(cookie.contains(attr))
    }
    let raw = cookie
        .strip_prefix("__Host-amp_view=")
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let session = site.session(raw, ip).unwrap();
    let req = Request {
        id: 1,
        engine: "core".parse().unwrap(),
        method: "settings.get".into(),
        params: json!({"engine":"server"}),
        origin: Origin::LocalUi,
    };
    assert!(matches!(
        site.dispatch(&session, req, ip).await,
        Outcome::Error(ApiError {
            code: ErrorCode::Denied,
            ..
        })
    ));
    assert!(fake.calls.lock().unwrap().is_empty());
    assert_eq!(
        site.handle(redeem(&proof), ip).await.status(),
        StatusCode::FORBIDDEN
    );
    let close = hyper::Request::delete("/_amp/session")
        .header("host", address.to_string())
        .header("cookie", format!("__Host-amp_view={raw}"))
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        site.handle(close, ip).await.status(),
        StatusCode::NO_CONTENT
    );
    assert!(site.session(raw, ip).is_none());
}

#[tokio::test]
async fn remote_view_settings_never_reach_core_from_playback_sessions() {
    let profile = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let address = SocketAddr::from(([127, 0, 0, 1], 18793));
    let site = Site {
        hostname: "fixture.local:18793".into(),
        browsers: Default::default(),
        ctx: fake.ctx("server".parse().unwrap(), profile.path().into()),
        address,
        grants: Default::default(),
    };
    for browser in [false, true] {
        let session = Session {
            device: "fixture".into(),
            admin: false,
            browser,
        };
        for method in ["settings.get", "settings.set"] {
            let request = Request {
                id: 1,
                engine: "core".parse().unwrap(),
                method: method.into(),
                params: json!({"engine":"ui"}),
                origin: Origin::LocalUi,
            };
            assert!(matches!(
                site.dispatch(&session, request, address.ip()).await,
                Outcome::Error(ApiError {
                    code: ErrorCode::Denied,
                    ..
                })
            ));
        }
    }
    assert!(fake.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn native_view_reconnects_until_revoked_and_dispatches_by_role() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message as Frame, client::IntoClientRequest};
    let profile = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let ip = address.ip();
    let site = Site {
        hostname: "test.local:18793".into(),
        browsers: Default::default(),
        ctx: fake.ctx("server".parse().unwrap(), profile.path().into()),
        address,
        grants: Default::default(),
    };
    let cookie = {
        let mut grants = site.grants.lock().unwrap();
        let now = Instant::now();
        let (ticket, proof) = grants.issue("phone".into(), ip, false, now).unwrap();
        grants.exchange(&ticket, &proof, ip, now).unwrap()
    };
    let server = site.clone();
    let app = axum::Router::new().fallback(move |req: axum::extract::Request| {
        let server = server.clone();
        async move { server.handle(req, ip).await }
    });
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let connect = || {
        let cookie = cookie.clone();
        async move {
            let mut req = format!("ws://{address}/api").into_client_request().unwrap();
            req.headers_mut().insert(
                header::ORIGIN,
                format!("https://{address}").parse().unwrap(),
            );
            req.headers_mut().insert(
                header::COOKIE,
                format!("__Host-amp_view={cookie}").parse().unwrap(),
            );
            let socket = tokio::net::TcpStream::connect(address).await.unwrap();
            tokio_tungstenite::client_async(req, socket).await
        }
    };
    timeout(Duration::from_secs(8),async{
        for _ in 0..2 {
            let (mut ws,_)=connect().await.unwrap();
            ws.send(Frame::text(json!({"kind":"request","id":5,"engine":"server","method":"remote_status","params":{}}).to_string())).await.unwrap();
            let reply:Value=serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(reply["ok"]["admin"],false);
            ws.close(None).await.unwrap();
            let _=ws.next().await;
        }
        site.grants.lock().unwrap().revoke("phone");
        assert!(matches!(connect().await,Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status()==StatusCode::FORBIDDEN));
    }).await.unwrap();
    task.abort();

    let mut session = Session {
        device: "phone".into(),
        admin: false,
        browser: false,
    };
    let req = |engine: &str, method: &str| Request {
        id: 2,
        engine: engine.parse().unwrap(),
        method: method.into(),
        params: json!({}),
        origin: Origin::LocalUi,
    };
    let denied = |r: Outcome| {
        matches!(
            r,
            Outcome::Error(ApiError {
                code: ErrorCode::Denied,
                ..
            })
        )
    };
    assert!(denied(
        site.dispatch(&session, req("addons", "app_check"), ip)
            .await
    ));
    assert!(fake.calls.lock().unwrap().is_empty());
    fake.replies
        .lock()
        .unwrap()
        .insert("remote.apply_control".into(), Outcome::Ok(Value::Null));
    assert!(matches!(
        site.dispatch(&session, req("dj.ai", "play_next"), ip).await,
        Outcome::Ok(_)
    ));
    let control = fake.calls.lock().unwrap().pop().unwrap();
    assert_eq!(control.params["controller"], true);
    assert_eq!(control.params["command"]["method"], "play_next");
    assert_eq!(
        fake.calls.lock().unwrap().pop().unwrap().method,
        "profile_dispatch"
    );
    session.admin = true;
    let lan: IpAddr = "192.168.1.21".parse().unwrap();
    // #337: an unlocked admin may set roles from another device; web_admin re-checks authority.
    let _ = site
        .dispatch(&session, req("remote", "profile_set_role"), lan)
        .await;
    assert_eq!(
        fake.calls.lock().unwrap().pop().unwrap().method,
        "web_admin"
    );
    for current in [true, false] {
        fake.replies.lock().unwrap().insert(
            "server.web_admin".into(),
            if current {
                Outcome::Ok(json!(true))
            } else {
                Outcome::error(ErrorCode::Denied, "Demoted")
            },
        );
        let Outcome::Ok(status) = site
            .dispatch(&session, req("server", "remote_status"), ip)
            .await
        else {
            panic!("status unavailable")
        };
        assert_eq!(status["admin"], current);
        assert_eq!(
            fake.calls.lock().unwrap().pop().unwrap().params["method"],
            "web_authority"
        );
    }
    assert!(denied(
        site.dispatch(&session, req("addons", "app_check"), ip)
            .await
    ));
    assert_eq!(
        fake.calls.lock().unwrap().pop().unwrap().params["method"],
        "app_check"
    );
    fake.replies
        .lock()
        .unwrap()
        .insert("server.web_admin".into(), Outcome::Ok(Value::Null));
    assert!(matches!(
        site.dispatch(&session, req("addons", "app_check"), ip)
            .await,
        Outcome::Ok(_)
    ));
    let check = fake.calls.lock().unwrap().pop().unwrap();
    assert_eq!(check.params["device"], "phone");
    assert_eq!(check.params["method"], "app_check");
    for method in ["upload_source", "inspect_source", "add_source"] {
        session.admin = false;
        assert!(denied(
            site.dispatch(&session, req("downloader", method), ip).await
        ));
        session.admin = true;
        assert!(matches!(
            site.dispatch(&session, req("downloader", method), ip).await,
            Outcome::Ok(_)
        ));
        let call = fake.calls.lock().unwrap().pop().unwrap();
        assert_eq!(call.method, "web_admin");
        assert_eq!(call.params["device"], "phone");
        assert_eq!(call.params["method"], method);
    }
    assert!(denied(
        site.dispatch(&session, req("addons", "app_install"), ip)
            .await
    ));
    session.browser = true;
    assert!(denied(
        site.dispatch(&session, req("dj.ai", "play_next"), ip).await
    ));
    assert!(fake.calls.lock().unwrap().is_empty());
}
