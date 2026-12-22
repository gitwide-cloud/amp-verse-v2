use amp_api::Envelope;
use amp_common::{Topics, local_request};
use amp_core::Core;
use axum::{
    Router,
    extract::{
        State,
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

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:18790").await?;
    let core = amp_common::start(amp_common::Host::Server).await?;
    let app = Router::new()
        .route("/api", get(api))
        .fallback(get(asset))
        .with_state(core.clone());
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
