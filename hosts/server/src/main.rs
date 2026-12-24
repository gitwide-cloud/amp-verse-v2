use amp_api::Envelope;
use amp_common::{Topics, local_request};
use amp_core::Core;
use axum::{
    Router,
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use tokio::{sync::broadcast::error::RecvError, task::JoinSet};

#[derive(rust_embed::RustEmbed)]
#[folder = "../../ui/app/dist/"]
struct Assets;

fn allowed(headers: &HeaderMap) -> bool {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    matches!(host, Some("127.0.0.1:18790" | "localhost:18790"))
        && (!headers.contains_key(header::ORIGIN)
            || origin.and_then(|s| s.strip_prefix("http://")) == host)
}

fn stylesheet(css: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'self'",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        css,
    )
        .into_response()
}

async fn kit_css(headers: HeaderMap) -> Response {
    if !allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let tokens = include_str!("../../../ui/kit/src/tokens.css")
        .lines()
        .filter(|line| !line.trim_start().starts_with("@import"))
        .collect::<Vec<_>>()
        .join("\n");
    stylesheet(format!(
        "{tokens}\n{}",
        include_str!("../../../ui/kit/src/buttons.css")
    ))
}

async fn skin_css(
    headers: HeaderMap,
    State(core): State<Core>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
    if !allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let device = query.get("device").map_or("this", String::as_str);
    let req = amp_api::Request {
        id: 1,
        engine: "skins".parse().unwrap(),
        method: "css".into(),
        params: serde_json::json!({"device":device}),
        origin: amp_api::Origin::LocalUi,
    };
    match core.request(req, amp_api::Origin::LocalUi).await.outcome {
        amp_api::Outcome::Ok(serde_json::Value::String(css)) => stylesheet(css),
        amp_api::Outcome::Error(e) if e.code == amp_api::ErrorCode::BadParams => {
            StatusCode::BAD_REQUEST.into_response()
        }
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn asset(headers: HeaderMap, uri: Uri) -> Response {
    if !allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = match uri.path() {
        "/" | "/dev/engines" | "/dev/engines/" => "index.html",
        path => path.trim_start_matches('/'),
    };
    match Assets::get(path) {
        Some(file) => (
            [
                (
                    header::CONTENT_TYPE,
                    mime_guess::from_path(path)
                        .first_or_octet_stream()
                        .to_string(),
                ),
                (
                    header::CONTENT_SECURITY_POLICY,
                    "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'"
                        .into(),
                ),
            ],
            file.data,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn api(State(core): State<Core>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(1024 * 1024)
        .on_upgrade(move |socket| serve(socket, core))
}

async fn serve(mut socket: WebSocket, core: Core) {
    let topics = Topics::default();
    let mut announcements = core.subscribe();
    let mut pending = JoinSet::new();
    loop {
        let outgoing = tokio::select! {
            input = socket.recv() => {
                match input {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(message) = serde_json::from_str(&text) else { break };
                        match topics.receive(message) {
                            Ok(Some(req)) if pending.len()<512 => {
                                let core = core.clone();
                                pending.spawn(async move { local_request(&core,req).await });
                            }
                            Ok(None) => (),
                            _ => break,
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => (),
                    _ => break,
                }
                continue;
            }
            event = announcements.recv() => match event {
                Ok(a) if topics.accepts(&a.topic) => Envelope::Announcement(a),
                Ok(_) | Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            Some(result) = pending.join_next(), if !pending.is_empty() => match result {
                Ok(reply) => reply,
                Err(_) => break,
            },
        };
        let Ok(json) = serde_json::to_string(&outgoing) else {
            break;
        };
        if socket.send(Message::Text(json.into())).await.is_err() {
            break;
        }
    }
}

async fn health(headers: HeaderMap) -> Response {
    if !allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(serde_json::json!({
            "app": "amp-verse-v2-server",
            "version": env!("CARGO_PKG_VERSION")
        })),
    )
        .into_response()
}

async fn existing_server(url: &str) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(2))
        .build()
    else {
        return false;
    };
    let Ok(response) = client.get(url).send().await else {
        return false;
    };
    if response.status() != StatusCode::OK || !matches!(response.content_length(), Some(1..=512)) {
        return false;
    }
    let Ok(bytes) = response.bytes().await else {
        return false;
    };
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .is_ok_and(|value| value["app"] == "amp-verse-v2-server")
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--setup")) {
        return amp_common::setup::run(amp_common::Host::Server).await;
    }
    let listener = match tokio::net::TcpListener::bind("127.0.0.1:18790").await {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if existing_server("http://127.0.0.1:18790/api/health").await {
                println!("AMP Verse Server is already running at http://127.0.0.1:18790/");
                #[cfg(windows)]
                if std::env::var_os("AMP_TEST_PROFILE").is_none() {
                    std::process::Command::new("explorer.exe")
                        .arg("http://127.0.0.1:18790/")
                        .status()?;
                }
                return Ok(());
            }
            return Err(std::io::Error::new(
                e.kind(),
                "AMP Verse Server couldn't start: another program is using port 18790.",
            ));
        }
        Err(e) => return Err(e),
    };
    let core = amp_common::start(amp_common::Host::Server).await?;
    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api", get(api))
        .route("/_amp/skin.css", get(skin_css))
        .route("/_amp/kit.css", get(kit_css))
        .fallback(get(asset))
        .with_state(core.clone());
    println!(
        "AMP Verse Server {}\nOpen http://127.0.0.1:18790/\nSettings http://127.0.0.1:18790/#/settings\nPress Ctrl+C to stop.",
        env!("CARGO_PKG_VERSION")
    );
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    core.stop().await;
    result
}

#[test]
fn rejects_foreign_origins_and_hosts() {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, "127.0.0.1:18790".parse().unwrap());
    assert!(allowed(&headers));
    headers.insert(header::ORIGIN, "https://example.org".parse().unwrap());
    assert!(!allowed(&headers));
    headers.insert(header::HOST, "example.org".parse().unwrap());
    assert!(!allowed(&headers));
}

#[tokio::test]
async fn identifies_only_amp_server() {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, "127.0.0.1:18790".parse().unwrap());
    assert_eq!(health(headers.clone()).await.status(), StatusCode::OK);
    headers.insert(header::HOST, "192.168.1.1:18790".parse().unwrap());
    assert_eq!(health(headers).await.status(), StatusCode::FORBIDDEN);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route(
            "/real",
            get(move || async move {
                let mut h = HeaderMap::new();
                h.insert(header::HOST, "localhost:18790".parse().unwrap());
                health(h).await
            }),
        )
        .route("/other", get(|| async { "another service" }))
        .route(
            "/redirect",
            get(|| async { axum::response::Redirect::temporary("/real") }),
        );
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    assert!(existing_server(&format!("{base}/real")).await);
    for path in ["other", "redirect", "missing"] {
        assert!(!existing_server(&format!("{base}/{path}")).await);
    }
    task.abort();
}
