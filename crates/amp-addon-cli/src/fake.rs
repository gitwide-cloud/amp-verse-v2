use amp_api::{Edition, EngineId, Origin, Outcome, Request};
use amp_core::Core;
use serde_json::{Value, json};
use std::path::Path;

async fn ask(core: &Core, engine: &str, method: &str, params: Value) -> Result<Value, String> {
    let req = Request {
        id: 1,
        engine: EngineId::new(engine).map_err(|_| "Invalid engine id")?,
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match core.request(req, Origin::LocalUi).await.outcome {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(format!("{engine}.{method} failed ({:?})", e.code)),
    }
}

async fn seed(core: &Core, root: &Path) -> Result<(), String> {
    let music = root.join("music");
    std::fs::create_dir(&music)
        .and_then(|_| std::fs::copy(amp_pcm::tone().path(), music.join("Example.wav")))
        .map_err(|_| "Cannot create sample audio")?;
    core.install(amp_library::LibraryEngine::default)
        .await
        .map_err(|_| "Cannot start Library")?;
    core.install(amp_player::Player::default)
        .await
        .map_err(|_| "Cannot start Player")?;
    // Bookshelf needs the unpaired server client, even for offline playback.
    core.install(|| amp_server_engine::Server::new(false))
        .await
        .map_err(|_| "Cannot start server client")?;
    core.install(|| amp_genius::Genius::new(amp_genius::Role::Phone))
        .await
        .map_err(|_| "Cannot start Genius client")?;
    core.install(amp_playlists::Playlists::default)
        .await
        .map_err(|_| "Cannot start Playlists")?;
    ask(core, "library", "add_folder", json!({"path":music})).await?;
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while ask(core, "library", "scans", json!({})).await? != json!([]) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "Fixture scan timed out")??;
    let page = ask(core, "library", "songs", json!({"offset":0,"limit":1})).await?;
    let song = page["songs"][0]["id"]
        .as_str()
        .ok_or("Sample song missing")?;
    ask(core, "player", "set_output", json!({"device_id":"null"})).await?;
    ask(core, "player", "set_queue", json!({"ids":[song],"start":0})).await?;
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
pub async fn run(path: &Path, call: Option<(&str, Value)>) -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|_| "Cannot create temporary directory")?;
    let profile = temp.path().join("profile");
    let core = Core::new(profile.clone()).map_err(|_| "Cannot create test profile")?;
    let router = core.clone();
    let result = async {
        seed(&core, temp.path()).await?;
        core.install(move || {
            amp_addons::manager::Manager::new(router.clone(), profile.clone(), Edition::Lite)
        })
        .await
        .map_err(|_| "Cannot start manager")?;
        let info = ask(&core, "addons", "import", json!({"path":path})).await?;
        let id = info["id"].as_str().ok_or("Missing add-on id")?;
        for p in info["permissions"]
            .as_array()
            .ok_or("Missing permission list")?
        {
            if let Some(name @ ("library.read" | "player.read" | "player.control")) =
                p["name"].as_str()
            {
                ask(
                    &core,
                    "addons",
                    "grant",
                    json!({"id":id,"permission":name,"on":true}),
                )
                .await?;
            }
        }
        eprintln!("{}", amp_addons::permissions::TRUST_NOTICE);
        ask(&core, "addons", "enable", json!({"id":id})).await?;
        if std::env::var_os("AMP_CI_CHECK_CONSOLE").is_some() {
            let mut started = false;
            for _ in 0..100 {
                let output = ask(&core, "addons", "output", json!({"id":id})).await?;
                if output["lines"][0]["text"] == "Starting add-on" {
                    started = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            if !started {
                return Err("Missing startup line".into());
            }
        }
        let reply = match call {
            Some((method, params)) => ask(&core, id, method, params).await,
            None => Ok(json!({"id":id,"running":true})),
        };
        ask(&core, "addons", "disable", json!({"id":id})).await?;
        println!("{}", reply?);
        Ok(())
    }
    .await;
    core.stop().await;
    result
}

#[tokio::test]
async fn sample_queue_matches_library() {
    let temp = tempfile::tempdir().unwrap();
    let core = Core::new(temp.path().join("profile")).unwrap();
    seed(&core, temp.path()).await.unwrap();
    let page = ask(&core, "library", "songs", json!({"offset":0,"limit":10}))
        .await
        .unwrap();
    let queue = ask(&core, "player", "queue", json!({})).await.unwrap();
    assert_eq!(page["total"], 1);
    assert_eq!(queue["ids"], json!([page["songs"][0]["id"]]));
    core.stop().await;
}
