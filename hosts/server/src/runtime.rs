use super::*;
use amp_api::{Origin, Outcome, Request};
use serde_json::{Value, json};
use std::{
    io,
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU16, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub static PORT: AtomicU16 = AtomicU16::new(18790);
pub static SHOW: AtomicBool = AtomicBool::new(false);

#[allow(dead_code, reason = "The headless build does not send tray commands.")]
pub enum Command {
    Stop,
    Restart,
    Settings(Value),
    Update,
    Listener(TcpListener),
}
pub struct Shared {
    #[cfg(any(feature = "server", feature = "full"))]
    web_events: Mutex<Option<tokio::sync::broadcast::Receiver<amp_api::Announcement>>>,
    pub status: Mutex<Value>,
    pub profile: PathBuf,
    pub done: AtomicBool,
    #[allow(dead_code, reason = "The headless Lite build has no launcher.")]
    pub tx: UnboundedSender<Command>,
    info: Mutex<Value>,
    pub console: bool,
}
#[cfg(any(feature = "server", feature = "full"))]
impl amp_common::launcher::LauncherHost for Shared {
    fn web_events(&self) -> Option<tokio::sync::broadcast::Receiver<amp_api::Announcement>> {
        self.web_events
            .lock()
            .ok()?
            .as_ref()
            .map(|receiver| receiver.resubscribe())
    }
    fn web_asset(&self, path: &str) -> Option<(String, Vec<u8>)> {
        if path.contains("..") || path.contains('\\') || path.starts_with('/') {
            return None;
        }
        let file = Assets::get(path)?;
        Some((
            mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string(),
            file.data.into_owned(),
        ))
    }
    fn snapshot(&self) -> Value {
        self.info.lock().unwrap().clone()
    }
    fn startup(&self, set: Option<bool>) -> io::Result<bool> {
        startup::configure(set)
    }
    fn replace(&self, listener: TcpListener) {
        let _ = self.tx.send(Command::Listener(listener));
    }
}
pub fn base() -> String {
    format!("http://127.0.0.1:{}/", PORT.load(Ordering::Acquire))
}
pub fn handoff(headers: HeaderMap) -> StatusCode {
    if !allowed(&headers)
        || headers.contains_key(header::ORIGIN)
        || headers.get("x-amp-launcher").and_then(|h| h.to_str().ok()) != Some("show")
    {
        return StatusCode::FORBIDDEN;
    }
    SHOW.store(true, Ordering::Release);
    StatusCode::NO_CONTENT
}
async fn call(core: &Core, engine: &str, method: &str, params: Value) -> Option<Value> {
    let request = Request {
        id: 0,
        engine: engine.parse().ok()?,
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match core.request(request, Origin::LocalUi).await.outcome {
        Outcome::Ok(v) => Some(v),
        _ => None,
    }
}
fn http(listener: tokio::net::TcpListener, core: Core) -> tokio::task::JoinHandle<io::Result<()>> {
    tokio::spawn(async move {
        let app = Router::new()
            .route("/api/health", get(health))
            .route(
                "/api/launcher",
                get(|headers| async move { handoff(headers) }),
            )
            .route("/api", get(api))
            .route("/_amp/skin.css", get(skin_css))
            .route("/_amp/kit.css", get(kit_css))
            .fallback(get(asset))
            .with_state(core);
        axum::serve(listener, app).await
    })
}
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_update(
    installer: amp_updater::Installer,
    tx: &UnboundedSender<Command>,
) -> Result<(), amp_api::ApiError> {
    let prompt = format!(
        "AMP Verse Server {} is ready. The installer is unsigned. Its SHA-256 matches GitHub. Disconnect clients and stop the server to install now?",
        installer.tag()
    );
    if rfd::MessageDialog::new()
        .set_title("AMP Verse Server")
        .set_description(prompt)
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show()
        == rfd::MessageDialogResult::Ok
    {
        installer.launch()?;
        let _ = tx.send(Command::Stop);
    } else {
        return Err(amp_api::ApiError::new(
            amp_api::ErrorCode::Failed,
            "Installation cancelled on the server. Retry when ready.",
        ));
    }
    Ok(())
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn install_update(
    _: amp_updater::Installer,
    _: &UnboundedSender<Command>,
) -> Result<(), amp_api::ApiError> {
    Err(amp_api::ApiError::new(
        amp_api::ErrorCode::NotImplemented,
        "Install this update manually from GitHub Releases.",
    ))
}
async fn check_update() -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("amp-verse-server")
        .build()
        .ok()?;
    let response = client
        .get("https://api.github.com/repos/gitwide-cloud/amp-verse-v2/releases?per_page=100")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let releases: Value = serde_json::from_slice(&response.bytes().await.ok()?).ok()?;
    latest(&releases, std::env::consts::OS, std::env::consts::ARCH)
}
fn latest(releases: &Value, os: &str, arch: &str) -> Option<String> {
    let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] == false)
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let v = semver::Version::parse(tag.strip_prefix('v')?).ok()?;
            let installer = match (os, arch) {
                ("windows", "x86_64") => format!("AMP-Verse-Server-{tag}-x64-setup.exe"),
                ("linux", "x86_64") => format!("amp-server-{tag}-linux-x86_64.tar.gz"),
                _ => return None,
            };
            (v > current
                && r["assets"]
                    .as_array()?
                    .iter()
                    .any(|asset| asset["name"] == installer.as_str()))
            .then_some(v)
        })
        .max()
        .map(|v| v.to_string())
}
async fn show_existing() -> bool {
    if existing_server(&format!("{}api/health", base())).await {
        if let Ok(client) = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()
        {
            let _ = client
                .get(format!("{}api/launcher", base()))
                .header("x-amp-launcher", "show")
                .send()
                .await;
        }
        return true;
    }

    false
}
async fn session(state: &Arc<Shared>, rx: &mut UnboundedReceiver<Command>) -> io::Result<bool> {
    let port = PORT.load(Ordering::Acquire);
    let listener = match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
        Ok(l) => l,
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            if show_existing().await {
                return Ok(false);
            }
            return Err(io::Error::new(
                e.kind(),
                format!("AMP Verse Server couldn't start: another program is using port {port}."),
            ));
        }
        Err(e) => return Err(e),
    };
    #[cfg(feature = "lite")]
    {
        let logs = state.profile.join("logs");
        amp_common::set_scan_logger(move |line| {
            log::warning(&logs, line);
        });
    }
    let core = amp_common::start_at(amp_common::Host::Server, state.profile.clone()).await?;
    let tx = state.tx.clone();
    core.install(move || {
        let tx = tx.clone();
        amp_updater::Updater::server(env!("CARGO_PKG_VERSION"), move |installer| {
            install_update(installer, &tx)
        })
    })
    .await
    .map_err(|_| io::Error::other("Server updater failed to start"))?;
    let mut serving = http(listener, core.clone());
    let mut status = tokio::time::interval(Duration::from_secs(3));
    status.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut events = core.subscribe();
    #[cfg(any(feature = "server", feature = "full"))]
    {
        *state.web_events.lock().unwrap() = Some(events.resubscribe());
    }
    let mut count = true;
    log::write(
        state,
        &format!(
            "AMP Verse server {} listening at {}",
            env!("CARGO_PKG_VERSION"),
            base()
        ),
    );
    let result = loop {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>break Ok(false),
            joined=&mut serving=>break joined.map_err(io::Error::other)?.map(|_|false),
            msg=rx.recv()=>match msg {
                Some(Command::Stop)|None=>break Ok(false),
                Some(Command::Restart)=>break Ok(true),
                Some(Command::Settings(p))=>{
                    if call(&core,"server","set_launcher",p).await.is_none(){log::write(state,"Could not change launcher settings.")}
                    status.reset_immediately();
                }
                Some(Command::Update)=>{
                    let shared=state.clone();
                    tokio::spawn(async move{
                        let update=check_update().await;
                        shared.info.lock().unwrap()["update"]=json!(update);
                    });
                }
                Some(Command::Listener(listener))=>{
                    let next=listener.local_addr()?.port();
                    let listener=tokio::net::TcpListener::from_std(listener)?;
                    PORT.store(next,Ordering::Release);
                    serving.abort();
                    serving=http(listener,core.clone());
                    log::write(state,&format!("Moved local launcher to {}",base()));
                    status.reset_immediately();
                }
            },
            event=events.recv()=>match event{
                Ok(a) if a.topic=="library.changed"=>count=true,
                Ok(a) if a.topic=="server.launcher"=>status.reset_immediately(),
                Err(RecvError::Lagged(_))=>count=true,
                Err(RecvError::Closed)=>break Ok(false),
                _=>{}
            },
            _=status.tick()=>{
                if count && let Some(stats)=call(&core,"library","stats",json!({})).await {
                    count=false;
                    state.info.lock().unwrap()["songs"]=stats["songs"].clone();
                }
                let report=call(&core,"server","launcher_status",json!({})).await.unwrap_or_else(||json!({"state":"running","port":PORT.load(Ordering::Acquire),"devices":0}));
                *state.status.lock().unwrap()=report;
            }
        }
    };
    serving.abort();
    core.stop().await;
    result
}
fn worker(
    state: Arc<Shared>,
    mut rx: UnboundedReceiver<Command>,
    interactive: bool,
) -> io::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(async {
        loop {
            *state.status.lock().unwrap() = json!({"state":"starting"});
            match session(&state, &mut rx).await {
                Ok(true) => log::write(&state, "Restarting server."),
                Ok(false) => break Ok(()),
                Err(error) => {
                    let message = if error.kind() == io::ErrorKind::AddrInUse {
                        error.to_string()
                    } else {
                        "AMP Verse server couldn't start. Check the server profile and port.".into()
                    };
                    log::write(&state, &message);
                    if !interactive {
                        break Err(error);
                    }
                    *state.status.lock().unwrap() = json!({"state":"error","message":message});
                    while let Some(command) = rx.recv().await {
                        match command {
                            Command::Restart => break,
                            Command::Stop => return Ok(()),
                            _ => {}
                        }
                    }
                }
            }
        }
    });
    log::write(&state, "Server stopped.");
    drop(runtime);
    state.done.store(true, Ordering::Release);
    result
}
pub fn launch() -> io::Result<()> {
    let profile = amp_common::profile(amp_common::Host::Server)?;
    let settings = std::fs::read(profile.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_default();
    let port = settings["server"]["launcher_port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p >= 1024)
        .unwrap_or(18790);
    PORT.store(port, Ordering::Release);
    // Handoff before creating the tray icon. Windows enforces one icon per GUID.
    if std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(150),
    )
    .is_ok()
        && tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(show_existing())
    {
        return Ok(());
    }
    let _profile_lock = crate::migration::lock(&profile)?;
    let (tx, rx) = unbounded_channel();
    let console = std::env::args_os().any(|a| a == "--console")
        || std::env::var("AMP_CONSOLE").as_deref() == Ok("1");
    #[cfg(windows)]
    if console {
        use windows_sys::Win32::System::Console::*;
        // SAFETY: process startup before any background threads have been created.
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                AllocConsole();
            }
        }
    }
    let state = Arc::new(Shared {
        #[cfg(any(feature = "server", feature = "full"))]
        web_events: Mutex::new(None),
        profile,
        tx,
        status: Mutex::new(json!({"state":"starting"})),
        info: Mutex::new(json!({"version":env!("CARGO_PKG_VERSION")})),
        done: AtomicBool::new(false),
        console,
    });
    #[cfg(any(feature = "server", feature = "full"))]
    amp_common::launcher::register_launcher(state.clone());
    #[cfg(any(
        windows,
        target_os = "macos",
        all(target_os = "linux", feature = "linux-tray")
    ))]
    if std::env::var_os("AMP_TEST_PROFILE").is_none()
        && (!cfg!(target_os = "linux")
            || std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some())
    {
        let runner = state.clone();
        std::thread::spawn(move || {
            if worker(runner.clone(), rx, true).is_err() {
                runner.done.store(true, Ordering::Release);
            }
        });
        return tray::run(state);
    }
    log::write(&state, "No desktop session; running without a tray icon.");
    worker(state, rx, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_requires_local_nonbrowser_handoff() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "127.0.0.1:18790".parse().unwrap());
        assert_eq!(handoff(headers.clone()), StatusCode::FORBIDDEN);
        headers.insert("x-amp-launcher", "show".parse().unwrap());
        assert_eq!(handoff(headers.clone()), StatusCode::NO_CONTENT);
        headers.insert(header::ORIGIN, "https://example.invalid".parse().unwrap());
        assert_eq!(handoff(headers), StatusCode::FORBIDDEN);
    }
    #[test]
    fn update_checks_ignore_addons_drafts_and_desktop_only_releases() {
        let feed = json!([
          {"tag_name":"addon-dj-v99","draft":false},
          {"tag_name":"v100.0.0","draft":true,"assets":[{"name":"AMP-Verse-Server-v100.0.0-x64-setup.exe"}]},
          {"tag_name":"v99.0.0","draft":false,"assets":[{"name":"AMP-Verse-v99.0.0-x64-setup.exe"}]},
          {"tag_name":"v101.0.0","draft":false,"assets":[{"name":"AMP-Verse-Server-v98.0.0-x64-setup.exe"}]},
          {"tag_name":"v98.0.0","draft":false,"assets":[{"name":"AMP-Verse-Server-v98.0.0-x64-setup.exe"}]},
          {"tag_name":"v97.0.0","draft":false,"assets":[{"name":"amp-server-v97.0.0-linux-x86_64.tar.gz"}]}
        ]);
        assert_eq!(
            latest(&feed, "windows", "x86_64").as_deref(),
            Some("98.0.0")
        );
        assert_eq!(latest(&feed, "linux", "x86_64").as_deref(), Some("97.0.0"));
        assert_eq!(latest(&feed, "linux", "aarch64"), None);
    }
}
