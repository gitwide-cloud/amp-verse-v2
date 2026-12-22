#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
        window
            .emit("api", local_request(&core, req).await)
            .map_err(|_| "Failed to deliver reply")?;
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .manage(Topics::default())
        .setup(|app| {
            let core =
                tauri::async_runtime::block_on(amp_common::start(amp_common::Host::Desktop))?;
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
        .invoke_handler(tauri::generate_handler![api_send])
        .build(tauri::generate_context!())
        .expect("Failed to start AMP Verse v2")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                tauri::async_runtime::block_on(app.state::<Core>().stop());
            }
        });
}
