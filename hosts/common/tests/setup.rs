#![cfg(all(feature = "server", not(target_os = "android")))]
use amp_api::{Edition, Origin, Outcome, Request};
use amp_common::{Host, setup};
use amp_core::Core;
use serde_json::{Value, json};

async fn value(core: &Core, engine: &str, method: &str) -> Value {
    let r = Request {
        id: 1,
        engine: engine.parse().unwrap(),
        method: method.into(),
        params: json!({}),
        origin: Origin::LocalUi,
    };
    match core.request(r, Origin::LocalUi).await.outcome {
        Outcome::Ok(v) => v,
        Outcome::Error(e) => panic!("{method} failed: {e}"),
    }
}

// Library coordinates a single profile per process. Keep this isolated
// from manifest tests and leave LAN listeners off.
#[tokio::test]
async fn server_installer_first_run() {
    let d = tempfile::tempdir().unwrap();
    let profile = d.path().join("profile");
    let music = d.path().join("music");
    let home = d.path().join("home");
    for p in [&music, &home] {
        std::fs::create_dir(p).unwrap();
    }
    let core = Core::with_edition(profile.clone(), Edition::Server).unwrap();
    core.install(amp_library::LibraryEngine::default)
        .await
        .unwrap();
    core.install(amp_remote::Remote::default).await.unwrap();
    core.install(|| amp_server_engine::Server::new(true))
        .await
        .unwrap();
    assert_eq!(
        value(&core, "core", "setup_status").await,
        json!({"done":false})
    );
    let dummy = "🎧".repeat(6);
    let body = format!("{}\n{}\n0\n{}", music.display(), home.display(), dummy);
    let bytes = body
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    setup::from_reader(&core, Host::Server, bytes.as_slice())
        .await
        .unwrap();
    assert!(
        setup::from_reader(&core, Host::Server, bytes.as_slice())
            .await
            .is_err()
    );
    assert_eq!(value(&core, "library", "home").await["path"], json!(home));
    assert_eq!(value(&core, "library", "folders").await, json!([music]));
    assert_eq!(value(&core, "remote", "control_status").await["on"], true);
    assert_eq!(
        value(&core, "server", "remote_status").await["admin_set"],
        true
    );
    core.stop().await;
    let reopened = Core::with_edition(profile.clone(), Edition::Server).unwrap();
    assert_eq!(
        value(&reopened, "core", "setup_status").await,
        json!({"done":true})
    );
    for name in [
        "settings.json",
        "logs/core.log",
        "engines/server/admin.phc",
        "engines/remote/remote.phc",
    ] {
        let saved = std::fs::read_to_string(profile.join(name)).unwrap();
        assert!(!saved.contains(&dummy));
        if name.ends_with(".phc") {
            assert!(saved.starts_with("$argon2id$"));
        }
    }
}
