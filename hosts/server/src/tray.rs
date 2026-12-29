use super::runtime::{Command, SHOW, Shared, base};
use serde_json::{Value, json};
use std::{
    io,
    sync::{Arc, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::{Window, WindowBuilder},
};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};
use wry::{WebView, WebViewBuilder};

const ICON: &[u8] = include_bytes!("../../desktop/icons/tray-32.png");
const TITLE: &str = "AMP Verse server";
#[cfg(windows)]
const GUID: u128 = 0x92e84fa2_650f_4106_b68d_280230b76bf4;

fn pixels(state: &str) -> Vec<u8> {
    let mut img = image::load_from_memory(ICON)
        .expect("packaged icon")
        .to_rgba8();
    let dot = match state {
        "running" => [55, 208, 120, 255],
        "error" => [235, 70, 69, 255],
        _ => [255, 175, 24, 255],
    };
    for (x, y, p) in img.enumerate_pixels_mut() {
        let radius = (x as i32 - 25).pow(2) + (y as i32 - 25).pow(2);
        if radius <= 36 {
            *p = image::Rgba(if radius <= 20 { dot } else { [24, 24, 24, 255] });
        }
    }
    img.into_raw()
}
fn icon(state: &str) -> tray_icon::Icon {
    tray_icon::Icon::from_rgba(pixels(state), 32, 32).expect("packaged tray icon")
}
#[cfg(windows)]
fn balloon(tray: &tray_icon::TrayIcon) {
    use windows_sys::Win32::UI::Shell::*;
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: tray.window_handle(),
        guidItem: windows_sys::core::GUID::from_u128(GUID),
        uFlags: NIF_GUID | NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    for (p, c) in data
        .szInfo
        .iter_mut()
        .zip("AMP Verse is running in the tray.".encode_utf16())
    {
        *p = c
    }
    for (p, c) in data.szInfoTitle.iter_mut().zip(TITLE.encode_utf16()) {
        *p = c
    }
    // SAFETY: the notification data is initialized and the tray window outlives this call.
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}
fn open(target: impl AsRef<std::ffi::OsStr>) {
    let tool = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Ok(mut process) = amp_process::command(tool).arg(target).spawn() {
        std::thread::spawn(move || {
            let _ = process.wait();
        });
    }
}
fn webview(
    window: &Window,
    send: mpsc::Sender<String>,
    context: &mut wry::WebContext,
) -> wry::Result<WebView> {
    let root = base();
    let url = format!("{root}#/launcher");
    let expected = url.clone();
    let builder=WebViewBuilder::new_with_web_context(context).with_url(url)
      .with_navigation_handler(move|target|target==expected||target==root)
      .with_new_window_req_handler(|_,_|wry::NewWindowResponse::Deny)
      .with_initialization_script("if(window===window.top && location.hash==='#/launcher'){window.__AMP_LAUNCHER__=(name,args)=>window.ipc.postMessage(JSON.stringify({name,args}))}")
      .with_ipc_handler(move |req|{
          if req.body().len()>8192{return}
          let Ok(value)=serde_json::from_str::<Value>(req.body()) else{return};
          let Some(name)=value["name"].as_str() else{return};
          let action=match name {
             "backup_server"|"restore_server"=>{
                if let Some(password)=value["args"]["password"].as_str().filter(|p|p.chars().count()>=12){
                    let _=send.send(format!("{name} {}",json!([password,value["args"]["maps"].as_str().unwrap_or("")])));
                }
                return
             }
             "hide_launcher" if value["args"]["probe"]==true=>return,
             "hide_launcher"|"restart_server"|"open_logs"|"quit"=>name,
             "open_in_browser" if value["args"]["url"]==base()=>"open",
             _=>return
          };
          let _=send.send(action.into());
      });
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("tao window"))
    }
    #[cfg(not(target_os = "linux"))]
    builder.build(window)
}
fn confirm(devices: u64) -> bool {
    devices == 0
        || rfd::MessageDialog::new()
            .set_title(TITLE)
            .set_description("Stop the AMP Verse server? Phones and remotes will disconnect.")
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            == rfd::MessageDialogResult::Ok
}

pub fn run(shared: Arc<Shared>) -> io::Result<()> {
    let events = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(420., 600.))
        .with_min_inner_size(LogicalSize::new(360., 380.))
        .with_max_inner_size(LogicalSize::new(560., 2160.))
        .with_window_icon(tao::window::Icon::from_rgba(pixels("running"), 32, 32).ok())
        .build(&events)
        .map_err(io::Error::other)?;
    let menu = Menu::new();
    let startup = CheckMenuItem::with_id(
        "startup",
        if cfg!(windows) {
            "Start with Windows"
        } else {
            "Start at login"
        },
        true,
        false,
        None,
    );
    let network = CheckMenuItem::with_id("network", "Network access", true, false, None);
    let item = |id: &str, name: &str| MenuItem::with_id(id, name, true, None);
    menu.append_items(&[
        &item("open", "Open AMP Verse"),
        &item("show", "Show launcher"),
        &PredefinedMenuItem::separator(),
        &item("restart_server", "Restart server"),
        &startup,
        &network,
        &PredefinedMenuItem::separator(),
        &item("open_logs", "Open logs folder"),
        &item("update", "Check for updates"),
        &PredefinedMenuItem::separator(),
        &item("quit", "Quit AMP Verse server"),
    ])
    .map_err(io::Error::other)?;
    let builder = TrayIconBuilder::new()
        .with_icon(icon("starting"))
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("AMP Verse server · Starting");
    #[cfg(windows)]
    let builder = builder.with_guid(GUID);
    let tray = builder.build().map_err(io::Error::other)?;
    let (send, rx) = mpsc::channel::<String>();
    let mut context = wry::WebContext::new(Some(shared.profile.join("launcher-webview")));
    let mut view = None;
    let mut last = String::new();
    let mut loaded = String::new();
    let mut show = !std::env::args_os().any(|a| a == "--background");
    let mut pending: Option<(std::path::PathBuf, String, bool, String)> = None;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(180));
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                window.set_visible(false);
                show = false;
                return;
            }
            Event::MainEventsCleared => {}
            _ => return,
        }
        if shared.done.load(Ordering::Acquire) {
            if let Some((path,password,restore,maps))=pending.take(){
                let message=crate::migration::run(&shared.profile,&path,password,restore,&maps)
                    .unwrap_or_else(|e|format!("Operation failed. {e}"));
                rfd::MessageDialog::new().set_title(TITLE).set_description(format!("{message}\nThe server is stopped.")).show();
            }
            *flow = ControlFlow::Exit;
            return;
        }
        let status = shared.status.lock().unwrap().clone();
        let state = status["state"].as_str().unwrap_or("starting");
        let devices = status["devices"].as_u64().unwrap_or(0);
        let next = format!("{state}:{devices}");
        if next != last {
            last = next;
            let _ = tray.set_icon(Some(icon(state)));
            let text = match state {
                "running" => "Running",
                "error" => "Error",
                _ => "Starting",
            };
            let _ = tray.set_tooltip(Some(format!(
                "AMP Verse server · {text} · {devices} devices connected"
            )));
            if state == "error" {
                rfd::MessageDialog::new()
                    .set_title(TITLE)
                    .set_description(
                        status["message"]
                            .as_str()
                            .unwrap_or("Could not start the server."),
                    )
                    .show();
            }
        }
        if state != "running" {
            view = None;
            loaded.clear();
        }
        if SHOW.swap(false, Ordering::AcqRel) {
            show = true;
            if window.is_visible() {
                window.set_minimized(false);
                window.set_focus();
            }
        }
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                e,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show = !window.is_visible();
                if !show {
                    window.set_visible(false);
                }
            }
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            let _ = send.send(e.id.0);
        }
        while let Ok(action) = rx.try_recv() {
            if let Some((mode,password))=action.split_once(' ')
                && matches!(mode,"backup_server"|"restore_server") && pending.is_none(){
                let restore=mode=="restore_server";
                let picker=rfd::FileDialog::new().add_filter("AMP server backup",&["age"]);
                let path=if restore{picker.pick_file()}else{picker.set_file_name("AMP-server.age").save_file()};
                let Some(path)=path else{continue};
                if !restore && let Err(error)=crate::migration::backup_destination(&shared.profile,&path){
                    rfd::MessageDialog::new().set_title(TITLE).set_description(format!("Cannot save backup. {error}")).show();
                    continue
                }
                let prompt=if restore{"Stop this server and replace its data from this trusted backup? The previous data stays on disk. Keep the source server stopped."}else{"Stop this server and save an encrypted backup including private keys and linked devices? Keep your passphrase safe."};
                if rfd::MessageDialog::new().set_title(TITLE).set_description(prompt).set_buttons(rfd::MessageButtons::OkCancel).show()==rfd::MessageDialogResult::Ok{
                    let Ok([password,maps])=serde_json::from_str::<[String;2]>(password) else{continue};
                    pending=Some((path,password,restore,maps));
                    let _=shared.tx.send(Command::Stop);
                }
                continue
            }
            match action.as_str() {
                "show" => show = true,
                "hide_launcher" => {
                    show = false;
                    window.set_visible(false);
                }
                "open" if state == "running" => open(base()),
                "open_logs" => open(shared.profile.join("logs")),
                "restart_server" => {
                    view = None;
                    loaded.clear();
                    let _ = shared.tx.send(Command::Restart);
                }
                "startup" => {
                    let _ = shared.tx.send(Command::Settings(
                        json!({"start_with_os":startup.is_checked()}),
                    ));
                }
                "network" => {
                    let _ = shared.tx.send(Command::Settings(
                        json!({"lan_enabled":network.is_checked()}),
                    ));
                }
                "update" => {
                    let _ = shared.tx.send(Command::Update);
                    show = true;
                }
                "quit" if confirm(devices) => {
                    let _ = shared.tx.send(Command::Stop);
                }
                _ => {}
            }
        }
        if state == "running" {
            let auto = status["start_with_os"] == true;
            let lan = status["lan_enabled"] == true;
            if auto != startup.is_checked() {
                startup.set_checked(auto)
            }
            if lan != network.is_checked() {
                network.set_checked(lan)
            }
            if loaded != base() {
                view = None;
            }
            if show && view.is_none() {
                loaded = base();
                match webview(&window, send.clone(), &mut context) {
                    Ok(browser) => view = Some(browser),
                    Err(_) => {
                        open(format!("{}#/launcher", base()));
                        show = false;
                        return;
                    }
                }
            }
            if show && !window.is_visible() {
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
                #[cfg(windows)]
                if std::fs::File::create_new(shared.profile.join("launcher.seen")).is_ok() {
                    balloon(&tray);
                }
            }
        }
    })
}
