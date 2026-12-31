use super::*;
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
};
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
pub(super) struct Web {
    pub id: String,
    pub link: Link,
    task: tokio::task::JoinHandle<()>,
    _child: Option<Child>,
}
impl Drop for Web {
    fn drop(&mut self) {
        self.task.abort()
    }
}
fn quick_url(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|s| {
            s.strip_prefix("https://")
                .and_then(|s| s.strip_suffix(".trycloudflare.com"))
                .is_some_and(|name| {
                    !name.is_empty()
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
        })
        .map(str::to_owned)
}
async fn tunnel(mut cmd: Command, local: &str) -> Result<(Child, String)> {
    use std::process::Stdio;
    let mut child = cmd
        .args(["tunnel", "--no-autoupdate", "--url", local])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| failed())?;
    let mut lines = BufReader::new(child.stderr.take().ok_or_else(failed)?).lines();
    let url = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while let Some(line) = lines.next_line().await.map_err(|_| failed())? {
            if let Some(url) = quick_url(&line) {
                return Ok(url);
            }
        }
        Err(failed())
    })
    .await
    .map_err(|_| failed())??;
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    Ok((child, url))
}
impl Web {
    pub async fn start(ctx: Ctx) -> Result<Self> {
        let tunnel_path = std::env::var_os("AMP_CLOUDFLARED").filter(|_| !cfg!(test));
        let ip = if cfg!(test) || tunnel_path.is_some() {
            IpAddr::from([127, 0, 0, 1])
        } else {
            lan::local_ip()
        };
        let socket = match TcpListener::bind((ip, 0)).await {
            Ok(socket) => socket,
            Err(_) => TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|_| failed())?,
        };
        let local = format!("http://{}", socket.local_addr().map_err(|_| failed())?);
        let (child, base) = if let Some(path) = tunnel_path {
            if !Path::new(&path).is_absolute() {
                return Err(bad());
            }
            let (child, url) = tunnel(Command::from(amp_process::command(path)), &local).await?;
            (Some(child), url)
        } else {
            (None, local)
        };
        let id = format!("{:032x}", rand::random::<u128>());
        let prefix = format!("/guest/{id}");
        let link = Link {
            local_only: child.is_none()
                && socket
                    .local_addr()
                    .map_err(|_| failed())?
                    .ip()
                    .is_loopback(),
            url: format!("{base}{prefix}"),
            qr: format!("{base}{prefix}/qr.svg"),
        };
        let svg = qrcode::QrCode::new(&link.url)
            .map_err(|_| failed())?
            .render::<qrcode::render::svg::Color>()
            .build();
        let session = id.clone();
        let poll = ctx.clone();
        let pid = id.clone();
        let app = Router::new()
            .route(
                &format!("{prefix}/qr.svg"),
                get(move || async move { ([("content-type", "image/svg+xml")], svg) }),
            )
            .route(
                &prefix,
                get(move |headers: HeaderMap| {
                    let c = poll.clone();
                    let k = pid.clone();
                    async move {
                        if headers
                            .get("accept")
                            .and_then(|h| h.to_str().ok())
                            .is_some_and(|v| v.contains("text/html"))
                        {
                            return Ok(Html(include_str!("guest.html")).into_response());
                        }
                        match c
                            .ask(
                                "remote",
                                "guest_command",
                                json!({"session":k,"command":"poll"}),
                            )
                            .await
                        {
                            Outcome::Ok(v) => Ok(Json(v).into_response()),
                            _ => Err(StatusCode::FORBIDDEN),
                        }
                    }
                }),
            )
            .route(
                &format!("{prefix}/command"),
                post(move |Json(mut a): Json<Action>| {
                    let c = ctx.clone();
                    let k = session.clone();
                    async move {
                        if !(16..=128).contains(&a.guest.len()) {
                            return Err(StatusCode::BAD_REQUEST);
                        }
                        a.guest = digest(&format!("{k}:{}", a.guest));
                        let mut p = json!(a);
                        p["session"] = json!(k);
                        match c.ask("remote", "guest_command", p).await {
                            Outcome::Ok(v) => Ok(Json(v)),
                            _ => Err(StatusCode::FORBIDDEN),
                        }
                    }
                }),
            )
            .layer(axum::extract::DefaultBodyLimit::max(4096))
            .layer(axum::middleware::from_fn(
                |axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<
                    std::net::SocketAddr,
                >,
                 request: axum::extract::Request,
                 next: axum::middleware::Next| async move {
                    if !lan(peer.ip()) {
                        return Err(StatusCode::FORBIDDEN);
                    }
                    Ok(next.run(request).await)
                },
            ))
            .layer(axum::middleware::map_response(
                |mut response: axum::response::Response| async move {
                    response.headers_mut().insert(
                        axum::http::header::CACHE_CONTROL,
                        axum::http::HeaderValue::from_static("no-store"),
                    );
                    response
                },
            ));
        let task = tokio::spawn(async move {
            let _ = axum::serve(
                socket,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await;
        });
        Ok(Self {
            id,
            link,
            task,
            _child: child,
        })
    }
}
#[cfg(test)]
#[test]
fn filter_tunnel_hosts() {
    assert!(quick_url("https://wrong.trycloudflare.com.example.com").is_none());
    assert!(quick_url("https://fake-example.trycloudflare.com").is_some())
}

#[cfg(test)]
#[tokio::test]
async fn fake_tunnel_process() {
    #[cfg(windows)]
    let cmd = {
        let mut c = Command::from(amp_process::command("cmd.exe"));
        c.args(["/d", "/c", "echo https://fixture.trycloudflare.com 1>&2"]);
        c
    };
    #[cfg(not(windows))]
    let cmd = {
        let mut c = Command::from(amp_process::command("sh"));
        c.args(["-c", "echo https://fixture.trycloudflare.com >&2"]);
        c
    };
    let (_child, url) = tunnel(cmd, "http://127.0.0.1:1234").await.unwrap();
    assert_eq!(url, "https://fixture.trycloudflare.com");
}

#[cfg(test)]
#[tokio::test]
async fn guest_command_responses_are_not_cacheable() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("remote".parse().unwrap(), dir.path().into());
    let web = Web::start(ctx).await.unwrap();
    let page = web.link.url.clone();
    core.replies.lock().unwrap().insert(
        "remote.guest_command".into(),
        Outcome::Ok(json!({"request":true})),
    );
    let url = format!("{page}/command");
    tokio::task::spawn_blocking(move || {
        let mut html = ureq::get(&page)
            .header("accept", "text/html,application/xhtml+xml")
            .call()
            .unwrap();
        assert_eq!(html.headers()["cache-control"], "no-store");
        assert!(
            html.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert!(
            html.body_mut()
                .read_to_string()
                .unwrap()
                .contains("Request a song")
        );
        let mut poll = ureq::get(&page)
            .header("accept", "application/json")
            .call()
            .unwrap();
        assert_eq!(
            poll.body_mut().read_to_string().unwrap(),
            r#"{"request":true}"#
        );
        let response = ureq::post(url)
            .config()
            .http_status_as_error(false)
            .build()
            .header("content-type", "application/json")
            .send("!")
            .unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(response.headers()["cache-control"], "no-store");
    })
    .await
    .unwrap();
}
