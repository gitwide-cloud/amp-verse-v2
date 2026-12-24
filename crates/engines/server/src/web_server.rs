use super::web_grants::{Grants, Session};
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
}
pub(super) struct Gateway {
    site: Site,
    task: tokio::task::JoinHandle<()>,
    leaf: String,
    root: String,
    started: Instant,
}
impl Drop for Gateway {
    fn drop(&mut self) {
        if let Ok(mut tickets) = self.site.grants.lock() {
            *tickets = Grants::default()
        }
        self.task.abort();
    }
}
impl Gateway {
    pub fn revoke(&self, id: &str) {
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
            ctx,
            address,
            grants: Default::default(),
        };
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(identity.config));
        let state = site.clone();
        let task = tokio::spawn(async move {
            let mut jobs = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_)=jobs.join_next()=>{},
                    incoming=listener.accept(), if jobs.len()<64=>{
                        let Ok((stream,peer))=incoming else {break};
                        if !discovery::same_lan(peer.ip()){continue}
                        let tls=acceptor.clone();
                        let state=state.clone();
                        jobs.spawn(async move {
                            let Ok(Ok(stream))=timeout(Duration::from_secs(5),tls.accept(stream)).await else{return};
                            let service=service_fn(move |req| {
                                let state=state.clone();
                                async move {
                                    let reply=state.handle(req,peer.ip()).await;
                                    Ok::<_,std::convert::Infallible>(protect(reply,state.address))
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
            started: Instant::now(),
        })
    }
}
fn protect(mut reply: Response, address: SocketAddr) -> Response {
    let headers = reply.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY,format!("default-src 'self'; connect-src 'self' wss://{address}; img-src 'self' data: blob:; media-src 'self' blob:; style-src 'self'; script-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'").parse().unwrap());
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
fn same_origin(h: &HeaderMap, address: SocketAddr, websocket: bool) -> bool {
    let host = address.to_string();
    let origin = format!("https://{host}");
    header(h, "host") == Some(host.as_str())
        && ((!websocket && !h.contains_key("origin"))
            || header(h, "origin") == Some(origin.as_str()))
}
impl Site {
    fn session(&self, cookie: &str, ip: IpAddr) -> Option<Session> {
        self.grants.lock().ok()?.get(cookie, ip, Instant::now())
    }
    async fn handle(&self, req: hyper::Request<Incoming>, ip: IpAddr) -> Response {
        let forbidden = || StatusCode::FORBIDDEN.into_response();
        let (mut parts, _) = req.into_parts();
        let h = &parts.headers;
        if parts.method != "GET" || !same_origin(h, self.address, parts.uri.path() == "/api") {
            return forbidden();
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
        let Some(cookie) = header(h, "cookie")
            .and_then(|s| {
                s.split(';')
                    .find_map(|entry| entry.trim().strip_prefix("__Host-amp_view="))
            })
            .map(str::to_owned)
        else {
            return forbidden();
        };
        if self.session(&cookie, ip).is_none() {
            return forbidden();
        }
        if path == "/api" {
            let Ok(ws) = WebSocketUpgrade::from_request_parts(&mut parts, &()).await else {
                return forbidden();
            };
            let site = self.clone();
            return ws
                .max_message_size(1024 * 1024)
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
    async fn serve(self, mut ws: WebSocket, cookie: String, ip: IpAddr) {
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            let frame = tokio::select! {
                _=tick.tick()=>{if self.session(&cookie,ip).is_none(){break} continue},
                frame=ws.recv()=>frame,
            };
            let Some(Ok(Message::Text(text))) = frame else {
                break;
            };
            let request = match serde_json::from_str::<Envelope>(&text) {
                Ok(Envelope::Request(req)) => req,
                Ok(Envelope::Subscribe { .. } | Envelope::Unsubscribe { .. }) => continue,
                _ => break,
            };
            let Some(session) = self.session(&cookie, ip) else {
                break;
            };
            let id = request.id;
            let result = self.dispatch(&session, request, ip).await;
            if self.session(&cookie, ip).is_none() {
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
        if member_allowed(engine, method) {
            return self.ctx.ask(engine, method, req.params).await;
        }
        if s.admin && admin_allowed(engine, method) {
            return self.ctx.ask("server","web_admin",json!({"device":s.device,"ip":ip,"engine":engine,"method":method,"params":req.params})).await;
        }
        Outcome::Error(denied())
    }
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
                    | "set_key_lock"
                    | "set_eq"
                    | "set_fader"
                    | "set_crossfader"
            )
            | ("dj.ai", "requests" | "plan")
    )
}
fn admin_allowed(engine: &str, method: &str) -> bool {
    matches!(
        (engine, method),
        ("core", "settings.get" | "settings.set")
            | ("library", "folders" | "rescan" | "home")
            | ("server", "devices" | "backups" | "backup_now")
    )
}
impl Server {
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
        let admin = self.sessions.contains(&device)
            || self.registry()?.controller(&device)?.as_deref() == Some("admin");
        self.web
            .as_ref()
            .ok_or_else(failed)?
            .issue(device, ip, admin)
    }
}
#[test]
fn web_host_and_websocket_origin_must_match_exactly() {
    let addr = "192.168.1.2:18793".parse().unwrap();
    let mut h = HeaderMap::new();
    h.insert(header::HOST, "192.168.1.2:18793".parse().unwrap());
    assert!(same_origin(&h, addr, false));
    assert!(!same_origin(&h, addr, true));
    for value in [
        "null",
        "http://192.168.1.2:18793",
        "https://192.168.1.2:18794",
        "https://evil.example",
    ] {
        h.insert(header::ORIGIN, value.parse().unwrap());
        assert!(!same_origin(&h, addr, true));
    }
    h.insert(header::ORIGIN, "https://192.168.1.2:18793".parse().unwrap());
    assert!(same_origin(&h, addr, true));
    h.append(header::ORIGIN, "https://evil.example".parse().unwrap());
    assert!(!same_origin(&h, addr, true));
    h.remove(header::ORIGIN);
    h.insert(header::HOST, "evil.example".parse().unwrap());
    assert!(!same_origin(&h, addr, false));
}
#[test]
fn playback_session_never_gives_administration() {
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
    assert!(!admin_allowed("server", "incoming"));
}
