use amp_api::Envelope;
use amp_common::{Topics, local_request};
use amp_core::Core;
use tauri::{Emitter, Manager, State};
use tokio::sync::broadcast::error::RecvError;

#[tauri::command]
async fn api_send(
    envelope: Envelope,
    core: State<'_, Core>,
    topics: State<'_, Topics>,
    window: tauri::WebviewWindow,
) -> Result<(), &'static str> {
    if let Some(req) = topics.receive(envelope)? {
        #[cfg(target_os="android")]
        if req.engine.as_str()=="library"
            && matches!(req.method.as_str(),"browse"|"add_folder"|"rescan")
            && mobile::request_media_permission(window.app_handle().clone()).await!="granted" {
            let reply=amp_api::Reply{id:req.id,outcome:amp_api::Outcome::error(amp_api::ErrorCode::Denied,"AMP Verse isn't allowed to read music on this phone.")};
            return window.emit("api",Envelope::Reply(reply)).map_err(|_| "Failed to deliver reply");
        }
        window
            .emit("api", local_request(&core, req).await)
            .map_err(|_| "Failed to deliver reply")?;
    }
    Ok(())
}

#[cfg_attr(target_os = "android", tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "android"))]
    let builder =
        builder
            .manage(taskbar::Frames::default())
            .invoke_handler(tauri::generate_handler![
                api_send,
                taskbar::set_taskbar_icon
            ]);
    #[cfg(target_os = "android")]
    let builder = builder.plugin(mobile::plugin()).invoke_handler(tauri::generate_handler![api_send, mobile::request_media_permission]);
    builder
        .manage(Topics::default())
        .setup(|app| {
            #[cfg(target_os = "android")]
            let core = tauri::async_runtime::block_on(amp_common::start_at(
                amp_common::Host::Desktop,
                app.path().app_data_dir()?,
            ))?;
            #[cfg(not(target_os = "android"))]
            let core =
                tauri::async_runtime::block_on(amp_common::start(amp_common::Host::Desktop))?;
            #[cfg(target_os = "android")]
            tauri::async_runtime::block_on(mobile::register(app.handle(), &core))?;
            #[cfg(all(windows, target_arch = "x86_64"))]
            tauri::async_runtime::block_on(updates::register(app.handle(), &core))?;
            let mut events = core.subscribe();
            app.manage(core);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match events.recv().await {
                        Ok(event) if handle.state::<Topics>().accepts(&event.topic) => {
                            if handle.emit("api", Envelope::Announcement(event)).is_err() {
                                break;
                            }
                        }
                        Ok(_) | Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => break,
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Failed to start AMP Verse v2")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                tauri::async_runtime::block_on(app.state::<Core>().stop());
                #[cfg(all(windows, target_arch = "x86_64"))]
                updates::on_exit(app);
            }
        });
}
