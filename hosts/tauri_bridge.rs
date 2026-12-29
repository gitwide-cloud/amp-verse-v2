mod opened { include!(concat!(env!("CARGO_MANIFEST_DIR"),"/../opened.rs")); }
use amp_api::Envelope;
use amp_common::{Topics, local_request};
use amp_core::Core;
use tauri::{Emitter, Manager, State};
use tokio::sync::broadcast::error::RecvError;

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn pick_folder(app: tauri::AppHandle, title: String, start: Option<String>) -> Result<Option<String>, &'static str> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file().set_title(title);
        if let Some(path) = start.map(std::path::PathBuf::from).filter(|p| p.is_absolute() && p.is_dir())
            .or_else(|| app.path().audio_dir().ok()) {
            dialog = dialog.set_directory(path);
        }
        dialog.blocking_pick_folder().map(|p| p.into_path().ok()
            .filter(|p| p.is_absolute()).and_then(|p| p.into_os_string().into_string().ok())
            .ok_or("That folder path isn't supported.")).transpose()
    }).await.map_err(|_| "Couldn't open the folder picker.")?
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn pick_source(app: tauri::AppHandle, folder: bool, document: Option<bool>) -> Result<Option<String>, &'static str> {
    use tauri_plugin_dialog::DialogExt;
    let downloads = app.path().download_dir().ok();
    if folder {
        return pick_folder(app, "Choose a source folder".into(),
            downloads.and_then(|p| p.into_os_string().into_string().ok())).await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = if document == Some(true) {
            app.dialog().file().set_title("Choose a book or document")
                .add_filter("Books and documents", &["pdf", "epub", "docx", "txt", "md", "markdown"])
        } else {
            app.dialog().file().set_title("Choose a source ZIP").add_filter("ZIP archives", &["zip"])
        };
        if let Some(path) = downloads { dialog = dialog.set_directory(path); }
        dialog.blocking_pick_file().map(|p| p.into_path().ok()
            .filter(|p| p.is_absolute() && p.is_file())
            .and_then(|p| p.into_os_string().into_string().ok())
            .ok_or("Choose an accessible file.")).transpose()
    }).await.map_err(|_| "Couldn't open the file picker.")?
}

#[cfg_attr(target_os="android",allow(unexpected_cfgs))]
#[tauri::command]
async fn open_server_ui(
    window: tauri::WebviewWindow,
    url: String,
    fingerprint: String,
    name: String,
) -> Result<(), String> {
    if window.label() != "main" { return Err("This view cannot open another server.".into()) }
    #[cfg(not(any(target_os="android",feature="server",feature="full")))]
    {
        let _=(url,fingerprint,name);
        Err("Server views require the Server feature.".into())
    }
    #[cfg(any(target_os="android",feature="server",feature="full"))]
    {
        let view=amp_common::open_server_view(&url,&fingerprint).await.map_err(|e|e.message)?;
        let title:String=name.chars().filter(|c| !c.is_control()).take(48).collect();
        #[cfg(target_os="android")]
        {
            use tauri::{Wry,plugin::PluginHandle};
            let result=window.state::<PluginHandle<Wry>>().run_mobile_plugin_async::<String>("openServerView",serde_json::json!({"view":view,"title":title}))
                .await.map(|_|()).map_err(|_|"Could not open the server view.".to_owned());
            if result.is_err(){amp_common::close_server_view(&view);}
            result
        }
        #[cfg(not(target_os="android"))]
        {
            let local=tauri::Url::parse(&view).map_err(|_|"Invalid view URL.")?;
            let origin=local.origin();
            let label=format!("server-view-{}",local.port().ok_or("Invalid view URL.")?);
            let built=tauri::WebviewWindowBuilder::new(window.app_handle(),label,tauri::WebviewUrl::External(local))
                .title(title).incognito(true)
                .on_navigation(move |next| next.origin()==origin)
                .build();
            let Ok(opened)=built else{
                amp_common::close_server_view(&view);
                return Err("Could not open the server view.".to_owned())
            };
            opened.on_window_event(move |event|{
                if matches!(event,tauri::WindowEvent::Destroyed){amp_common::close_server_view(&view);}
            });
            Ok(())
        }
    }
}

#[tauri::command]
async fn deliver_download(app: tauri::AppHandle, core: State<'_,Core>, destination:String, folder:Option<String>, transfer_id:String, job:u32,index:u32)->Result<String,String>{
    #[cfg(target_os="android")]
    let profile=app.path().app_data_dir().map_err(|_|"Storage unavailable.")?;
    #[cfg(not(target_os="android"))]
    let profile=amp_common::profile(amp_common::Host::Desktop).map_err(|_|"Storage unavailable.")?;
    let root=match destination.as_str(){
        "library"|"lab"=>profile.join("engines").join(&destination).join("inbox"),
        #[cfg(not(target_os="android"))]
        "downloads"=>app.path().download_dir().map_err(|_|"Downloads unavailable.")?,
        #[cfg(not(target_os="android"))]
        "folder"=>folder.map(std::path::PathBuf::from).filter(|p|p.is_absolute() && p.is_dir()).ok_or("Choose a folder.")?,
        _=>return Err("Choose a destination.".into())
    };
    #[cfg(target_os="android")]
    let _=folder;
    amp_common::delivery::deliver(&core,&root,&destination,&transfer_id,job,index).await
}

#[tauri::command]
async fn api_send(
    envelope: Envelope,
    core: State<'_, Core>,
    topics: State<'_, Topics>,
    window: tauri::WebviewWindow,
) -> Result<(), &'static str> {
    #[cfg(not(target_os="android"))]
    if window.label()==desktop_host::LAUNCHER {
        return desktop_host::launcher_api(&window,&core,envelope).await;
    }
    // Mini, micro and toast player windows (issue 360) use the API too. They may add topics but
    // never remove them, so closing one can't cut off the main window's announcements.
    #[cfg(not(target_os="android"))]
    let player = player_windows::KINDS.contains(&window.label());
    #[cfg(target_os="android")]
    let player = false;
    if window.label() != "main" && !player { return Err("Local API access denied.") }
    if player && matches!(envelope, Envelope::Unsubscribe { .. }) { return Ok(()) }
    let reply_to = window.label().to_string();
    if let Some(req) = topics.receive(envelope)? {
        if player && !amp_common::player_window_request(req.engine.as_str(), req.method.as_str()) {
            return Err("This command is unavailable in the player window.");
        }
        #[cfg(target_os="android")]
        if matches!((req.engine.as_str(),req.method.as_str()),
            ("player","set_queue"|"play"|"play_episode"|"play_file"|"next"|"previous")
            | ("playlists"|"podcasts"|"bookshelf","play")) {
            // Start while the user gesture is visible, before a server lookup can delay playback.
            let native = window.app_handle().state::<tauri::plugin::PluginHandle<tauri::Wry>>();
            playback::publish(native.inner(), "player.preparing", serde_json::json!({})).await;
        }
        #[cfg(target_os="android")]
        if req.engine.as_str()=="library"
            && matches!(req.method.as_str(),"browse"|"find_music"|"add_folder"|"rescan")
            && mobile::request_media_permission(window.app_handle().clone()).await!="granted" {
            let reply=amp_api::Reply{id:req.id,outcome:amp_api::Outcome::error(amp_api::ErrorCode::Denied,"AMP Verse isn't allowed to read music on this phone.")};
            return window.emit("api",Envelope::Reply(reply)).map_err(|_| "Failed to deliver reply");
        }
        window
            .emit_to(reply_to.as_str(),"api", local_request(&core, req).await)
            .map_err(|_| "Failed to deliver reply")?;
    }
    Ok(())
}

/// Keyboard media keys (play/pause, next, previous) go to the main window as `amp-thumb`,
/// the same as the taskbar buttons.
#[cfg(not(target_os = "android"))]
fn media_keys() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_global_shortcut::{Code, Shortcut, ShortcutState};
    let keys = [Code::MediaPlayPause, Code::MediaTrackNext, Code::MediaTrackPrevious].map(|c| Shortcut::new(None, c));
    let builder = tauri_plugin_global_shortcut::Builder::new().with_handler(|app, shortcut, event| {
        if event.state != ShortcutState::Pressed { return }
        let action = match shortcut.key {
            Code::MediaTrackNext => "next",
            Code::MediaTrackPrevious => "previous",
            _ => "toggle",
        };
        let _ = app.emit_to("main", "amp-thumb", action);
    });
    // Another app may own the media keys; then they keep working there and we carry on without them.
    builder.with_shortcuts(keys).unwrap_or_else(|_| tauri_plugin_global_shortcut::Builder::new()).build()
}

#[cfg_attr(target_os = "android", tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "android"))]
    let builder =
        builder
            .plugin(tauri_plugin_dialog::init())
            .plugin(media_keys())
            .manage(taskbar::Frames::default())
            .invoke_handler({
            let main: fn(tauri::ipc::Invoke<tauri::Wry>)->bool=tauri::generate_handler![
                api_send, deliver_download, open_server_ui, opened::take_opened_file,
                pick_folder, pick_source,
                taskbar::set_taskbar_icon,
                player_windows::open_player_window, player_windows::close_player_window,
                player_windows::show_song_toast, thumbbar::set_thumb_playing
            ];
            move |invoke:tauri::ipc::Invoke<tauri::Wry>| {
                let label=invoke.message.webview_ref().label();
                let player_ok = player_windows::KINDS.contains(&label)
                    && matches!(invoke.message.command(), "api_send" | "open_player_window" | "close_player_window");
                if label!="main" && !player_ok && !(label==desktop_host::LAUNCHER && invoke.message.command()=="api_send") {
                    invoke.resolver.reject("Host commands are unavailable here.");
                    return true;
                }
                main(invoke)
            }
        });
    #[cfg(target_os = "android")]
    let builder = builder.plugin(mobile::plugin()).invoke_handler(tauri::generate_handler![api_send, deliver_download, open_server_ui, opened::take_opened_file, opened::take_pair_link, mobile::pick_folder, mobile::pick_addon, mobile::pick_source, mobile::pick_download_folder, mobile::save_download, mobile::save_lab_wav, mobile::request_music_cleanup, mobile::request_media_permission, mobile::profile_notice]);
    builder
        .manage(Topics::default())
        .setup(|app| {
            #[cfg(not(target_os="android"))]
            opened::start(app.handle())?;
            #[cfg(target_os = "android")]
            let core = tauri::async_runtime::block_on(auto::shared(app.path().app_data_dir()?))?;
            #[cfg(not(target_os = "android"))]
            let core = {
                let server = desktop_host::register(app.handle());
                let core=tauri::async_runtime::block_on(amp_common::start_desktop(env!("CARGO_PKG_VERSION")))?;
                server.attach(&core);
                core
            };
            #[cfg(target_os = "android")]
            tauri::async_runtime::block_on(mobile::register(app.handle(), &core))?;
            #[cfg(all(windows, target_arch = "x86_64"))]
            tauri::async_runtime::block_on(updates::register(app.handle(), &core))?;
            #[cfg(windows)]
            thumbbar::install(app.handle());
            let mut events = core.subscribe();
            app.manage(core);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match events.recv().await {
                        Ok(event) => {
                            #[cfg(not(target_os="android"))]
                            if event.topic=="server.launcher" {
                                let _=handle.emit_to(desktop_host::LAUNCHER,"api",Envelope::Announcement(event.clone()));
                            }
                            if !handle.state::<Topics>().accepts(&event.topic){continue;}
                            #[cfg(not(target_os="android"))]
                            for label in player_windows::KINDS {
                                if handle.get_webview_window(label).is_some() {
                                    let _ = handle.emit_to(label, "api", Envelope::Announcement(event.clone()));
                                }
                            }
                            if handle.emit_to("main","api", Envelope::Announcement(event)).is_err() {
                                break;
                            }
                        }
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => break,
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Failed to start AMP Verse v2")
        .run(|app, event| {
            #[cfg(target_os="macos")]
            if let tauri::RunEvent::Opened{urls}= &event {
                for url in urls {
                    if let Ok(path)=url.to_file_path() && let Some(data)=opened::selection("player",&path){opened::deliver(data)}
                }
            }
            if matches!(event, tauri::RunEvent::Exit) {
                tauri::async_runtime::block_on(app.state::<Core>().stop());
                #[cfg(all(windows, target_arch = "x86_64"))]
                updates::on_exit(app);
            }
        });
}
