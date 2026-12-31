//! Local view adapter. Only authenticated pairing replies may name a destination.
//! Verify every TLS stream before sending a ticket, cookie, WebSocket upgrade or HTTP request.
use super::*;
use axum::{
    Router,
    body::Body,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::{SinkExt, StreamExt};
use hyper_util::rt::TokioIo;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{
        ClientConfig, RootCertStore,
        pki_types::{CertificateDer, ServerName},
        version::TLS13,
    },
};
use tokio_tungstenite::tungstenite::{Message as Remote, client::IntoClientRequest};

struct Pending {
    issued: Instant,
    address: SocketAddr,
    url: String,
    fingerprint: String,
    root: Vec<u8>,
    proof: String,
}
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
fn text(v: &Value) -> Result<String> {
    v.as_str().map(str::to_owned).ok_or_else(denied)
}
fn token(s: &str) -> bool {
    s.len() == 43
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub(super) fn remember(ip: IpAddr, reply: Value) -> Result<Value> {
    let url = text(&reply["url"])?;
    let address = SocketAddr::new(ip, 18793);
    let Some(entry) = url
        .strip_prefix(&format!("https://{address}/?session="))
        .and_then(|s| s.strip_suffix("#/"))
    else {
        return Err(denied());
    };
    let proof = text(&reply["proof"])?;
    let fingerprint = text(&reply["fingerprint"])?;
    if !token(entry)
        || !token(&proof)
        || fingerprint != transport::fingerprint(&text(&reply["certificate"])?)?
    {
        return Err(denied());
    }
    let root = STANDARD
        .decode(text(&reply["authority"])?)
        .map_err(|_| denied())?;
    if root.len() > 16384 {
        return Err(denied());
    }
    *PENDING.lock().map_err(|_| failed())? = Some(Pending {
        issued: Instant::now(),
        address,
        url: url.clone(),
        fingerprint: fingerprint.clone(),
        root,
        proof,
    });
    Ok(json!({"url":url,"fingerprint":fingerprint}))
}
fn mismatch() -> ApiError {
    ApiError::new(ErrorCode::Denied, "This isn't the server you paired with.")
}
// Android and desktop both terminate TLS in this adapter before any request.
fn verify_leaf(leaf: &[u8], pin: &str) -> Result<()> {
    if transport::fingerprint(&STANDARD.encode(leaf)).map_err(|_| mismatch())? == pin {
        Ok(())
    } else {
        Err(mismatch())
    }
}
struct Target {
    addr: SocketAddr,
    tls: TlsConnector,
    fingerprint: String,
}
impl Target {
    async fn connect(&self) -> Result<TlsStream<TcpStream>> {
        timeout(Duration::from_secs(6), async {
            let tcp = TcpStream::connect(self.addr).await.map_err(|_| failed())?;
            let tls = self
                .tls
                .connect(ServerName::IpAddress(self.addr.ip().into()), tcp)
                .await
                .map_err(|_| mismatch())?;
            let leaf = tls
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|c| c.first())
                .ok_or_else(mismatch)?;
            verify_leaf(leaf.as_ref(), &self.fingerprint)?;
            Ok(tls)
        })
        .await
        .map_err(|_| failed())?
    }
    async fn request(
        &self,
        method: hyper::Method,
        path: &str,
        credential: (&'static str, &str),
    ) -> Result<hyper::Response<hyper::body::Incoming>> {
        let tls = self.connect().await?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
            .await
            .map_err(|_| failed())?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let request = hyper::Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, self.addr.to_string())
            .header(credential.0, credential.1)
            .body(Body::empty())
            .map_err(|_| failed())?;
        timeout(Duration::from_secs(6), sender.send_request(request))
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())
    }
}

type Active = std::collections::HashMap<[u8; 32], tokio::sync::watch::Sender<()>>;
static VIEWS: std::sync::LazyLock<Mutex<Active>> = std::sync::LazyLock::new(Mutex::default);
fn track(url: &str) -> Result<tokio::sync::watch::Receiver<()>> {
    let (tx, rx) = tokio::sync::watch::channel(());
    VIEWS
        .lock()
        .map_err(|_| failed())?
        .insert(web_grants::digest(url), tx);
    Ok(rx)
}
pub fn close(url: &str) {
    if let Ok(mut views) = VIEWS.lock() {
        views.remove(&web_grants::digest(url));
    }
}
struct View {
    lifetime: tokio::sync::watch::Receiver<()>,
    server: Target,
    local: SocketAddr,
    cookie: String,
    launch: Mutex<Option<String>>,
    browser: String,
}
impl View {
    fn local(&self, h: &HeaderMap) -> bool {
        let origin = format!("http://{}", self.local);
        if self.lifetime.has_changed().is_err()
            || h.get_all(header::HOST).iter().count() != 1
            || h.get_all(header::ORIGIN).iter().count() > 1
            || h.get(header::ORIGIN).is_some_and(|v| v != origin.as_str())
            || h.get("sec-fetch-site")
                .is_some_and(|v| v != "none" && v != "same-origin")
        {
            return false;
        }
        h.get(header::HOST)
            .is_some_and(|v| v == self.local.to_string().as_str())
    }
    fn authorized(&self, h: &HeaderMap) -> bool {
        self.local(h)
            && h.get(header::COOKIE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.split(';').any(|c| c.trim() == self.browser))
    }
}
async fn file(State(view): State<Arc<View>>, h: HeaderMap, uri: Uri) -> Response {
    if !view.local(&h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Ok(mut launch) = view.launch.lock()
        && launch.as_deref() == Some(uri.path())
    {
        *launch = None;
        return (
            StatusCode::SEE_OTHER,
            [
                (header::LOCATION, "/".to_owned()),
                (header::REFERRER_POLICY, "no-referrer".to_owned()),
                (header::CACHE_CONTROL, "no-store".to_owned()),
                (
                    header::SET_COOKIE,
                    format!("{}; HttpOnly; SameSite=Strict; Path=/", view.browser),
                ),
            ],
        )
            .into_response();
    }
    if !view.authorized(&h)
        || uri.query().is_some_and(|q| q.contains("session"))
        || uri.path() == "/_amp/session"
        || uri.path().starts_with("//")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(path) = uri.path_and_query() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut lifetime = view.lifetime.clone();
    let result = tokio::select! {
        _=lifetime.changed()=>return StatusCode::FORBIDDEN.into_response(),
        data=view.server.request(hyper::Method::GET,path.as_str(),("cookie",&view.cookie))=>data
    };
    let Ok(data) = result else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let status = data.status();
    if !status.is_success() {
        return status.into_response();
    }
    let mut safe = HeaderMap::new();
    safe.insert(
        "cross-origin-resource-policy",
        "same-origin".parse().unwrap(),
    );
    for key in [
        header::CONTENT_TYPE,
        header::X_CONTENT_TYPE_OPTIONS,
        header::CACHE_CONTROL,
        header::REFERRER_POLICY,
    ] {
        if let Some(v) = data.headers().get(&key) {
            safe.insert(key, v.clone());
        }
    }
    safe.insert(header::CONTENT_SECURITY_POLICY,format!("default-src 'self'; connect-src 'self' https://itunes.apple.com/search https://raw.githubusercontent.com/gitwide-cloud/amp-verse-v2/main/skins/ https://api.github.com/repos/gitwide-cloud/amp-verse-v2/contents/skins/ ws://{}/api; img-src 'self' https: data: blob:; media-src 'self' blob:; script-src 'self'; style-src 'self'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'; worker-src 'none'",view.local).parse().unwrap());
    let mut response = Response::new(Body::new(data.into_body()));
    *response.status_mut() = status;
    *response.headers_mut() = safe;
    response
}
async fn api(State(view): State<Arc<View>>, h: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    if !view.authorized(&h) || !h.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade
        .max_message_size(1536 * 1024) // A 1 MiB source chunk expands in base64.
        .on_upgrade(move |socket| async move {
            let mut lifetime = view.lifetime.clone();
            tokio::select! {
                _=lifetime.changed()=>{},
                _=forward(view,socket)=>{}
            }
        })
}
async fn forward(view: Arc<View>, mut socket: WebSocket) {
    let Ok(stream) = view.server.connect().await else {
        return;
    };
    let Ok(mut req) = format!("wss://{}/api", view.server.addr).into_client_request() else {
        return;
    };
    let Ok(cookie) = view.cookie.parse() else {
        return;
    };
    req.headers_mut().insert(header::COOKIE, cookie);
    req.headers_mut().insert(
        header::ORIGIN,
        format!("https://{}", view.server.addr).parse().unwrap(),
    );
    let Ok(Ok((mut remote, _))) = timeout(
        Duration::from_secs(6),
        tokio_tungstenite::client_async(req, stream),
    )
    .await
    else {
        return;
    };
    loop {
        tokio::select! {
            msg=socket.recv()=>match msg{
                Some(Ok(Message::Text(text)))=>if remote.send(Remote::Text(text.to_string().into())).await.is_err(){break},
                Some(Ok(Message::Ping(_)|Message::Pong(_)))=>(),
                _=>break
            },
            msg=remote.next()=>match msg{
                Some(Ok(Remote::Text(text)))=>if socket.send(Message::Text(text.to_string().into())).await.is_err(){break},
                Some(Ok(Remote::Ping(_)|Remote::Pong(_)))=>(),
                _=>break
            }
        }
    }
}
async fn serve_adapter(
    listener: TcpListener,
    app: Router,
    mut lifetime: tokio::sync::watch::Receiver<()>,
) {
    tokio::select! {
        _=lifetime.changed()=>{},
        _=tokio::time::sleep(Duration::from_secs(43200))=>{},
        _=axum::serve(listener,app).into_future()=>{}
    }
}
pub async fn open(url: &str, fingerprint: &str) -> Result<String> {
    let pending = PENDING
        .lock()
        .map_err(|_| failed())?
        .take()
        .ok_or_else(denied)?;
    let (base, fragment) = url.split_once('#').unwrap_or((url, "/"));
    if pending.issued.elapsed().as_secs() >= 60
        || pending.url.split('#').next() != Some(base)
        || fingerprint != pending.fingerprint
        || fragment.len() > 512
        || !fragment.starts_with('/')
        || fragment.chars().any(char::is_control)
    {
        return Err(mismatch());
    }
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(pending.root))
        .map_err(|_| mismatch())?;
    let config = ClientConfig::builder_with_provider(transport::provider())
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| failed())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server = Target {
        addr: pending.address,
        tls: TlsConnector::from(Arc::new(config)),
        fingerprint: pending.fingerprint,
    };
    let path = base
        .strip_prefix(&format!("https://{}", server.addr))
        .ok_or_else(denied)?;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| failed())?;
    let local = listener.local_addr().map_err(|_| failed())?;
    let reply = server
        .request(hyper::Method::GET, path, ("x-amp-proof", &pending.proof))
        .await?;
    if reply.status() != StatusCode::SEE_OTHER {
        return Err(denied());
    }
    let cookie = reply
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|c| c.to_str().ok())
        .and_then(|s| s.split(';').next())
        .filter(|s| s.strip_prefix("__Host-amp_view=").is_some_and(token))
        .ok_or_else(denied)?
        .to_owned();

    let path = format!("/{}", web_grants::secret());
    let launch_url = format!("http://{local}{path}#{fragment}");
    let browser = format!("amp_view_{}={}", local.port(), web_grants::secret());
    let lifetime = track(&launch_url)?;
    let key = web_grants::digest(&launch_url);
    let view = Arc::new(View {
        lifetime: lifetime.clone(),
        server,
        cookie,
        local,
        launch: Mutex::new(Some(path)),
        browser,
    });
    let app = Router::new()
        .route("/api", get(api))
        .fallback(get(file))
        .with_state(view.clone());
    tokio::spawn(async move {
        serve_adapter(listener, app, lifetime).await;
        if let Ok(mut views) = VIEWS.lock() {
            views.remove(&key);
        }
        // Remove the server cookie even if the window closed before its first WS.
        let _ = view
            .server
            .request(
                hyper::Method::DELETE,
                "/_amp/session",
                ("cookie", &view.cookie),
            )
            .await;
    });
    Ok(launch_url)
}
#[cfg(test)]
mod tests {
    use super::*;
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer},
    };
    #[test]
    fn remote_view_android_and_desktop_require_exact_leaf_pin() {
        // Standard SHA-256 vector, independent of the production digest function.
        let pin = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        verify_leaf(b"abc", pin).unwrap();
        for (leaf, candidate) in [
            (b"abd".as_slice(), pin),
            (b"abc", &pin[..63]),
            (b"abc", ""),
            (b"", pin),
        ] {
            let error = verify_leaf(leaf, candidate).unwrap_err();
            assert_eq!(error.code, ErrorCode::Denied);
            assert_eq!(error.message, "This isn't the server you paired with.");
        }
    }
    #[tokio::test]
    async fn window_close_ends_only_its_own_proxy() {
        let first = web_grants::secret();
        let other = web_grants::secret();
        let mut stopped = track(&first).unwrap();
        let active = track(&other).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve_adapter(listener, Router::new(), stopped.clone()));
        tokio::task::yield_now().await;
        close(&first);
        close(&first);
        assert!(
            timeout(Duration::from_secs(1), stopped.changed())
                .await
                .unwrap()
                .is_err()
        );
        timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        let _released = TcpListener::bind(addr).await.unwrap();
        assert!(active.has_changed().is_ok());
        close(&other);
    }
    #[tokio::test]
    async fn trusted_tls_still_requires_exact_leaf_before_any_http() {
        let identity = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
        let leaf = identity.cert.der().clone();
        let config = ServerConfig::builder_with_provider(transport::provider())
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.clone()],
                PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der()).into(),
            )
            .unwrap();
        let tls = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            for _ in 0..2 {
                let (tcp, _) = listener.accept().await.unwrap();
                let _ = tls.accept(tcp).await;
            }
        });
        let mut roots = RootCertStore::empty();
        roots.add(leaf.clone()).unwrap();
        let config = ClientConfig::builder_with_provider(transport::provider())
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut target = Target {
            addr,
            tls: TlsConnector::from(Arc::new(config)),
            fingerprint: "0".repeat(64),
        };
        assert!(matches!(
            target.connect().await,
            Err(ApiError {
                code: ErrorCode::Denied,
                ..
            })
        ));
        target.fingerprint = transport::fingerprint(&STANDARD.encode(&leaf)).unwrap();
        assert!(target.connect().await.is_ok());
        task.await.unwrap();
    }
}
