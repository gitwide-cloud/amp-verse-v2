#[cfg(target_os = "android")]
fn main() {}

#[cfg(not(target_os = "android"))]
#[tokio::main(flavor = "current_thread")]
async fn main() {
    use amp_addons::process::{Process, platform};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::{
        env, fs,
        io::{self, BufRead, Write},
        time::Duration,
    };
    if env::var_os("AMP_ADDON_ID").is_some() {
        assert_eq!(
            env::var("AMP_ADDON_ID").unwrap(),
            "community.example.fixture"
        );
        assert_eq!(env::var("AMP_ADDON_API").unwrap(), "1");
        assert!(env::var_os("PATH").is_none());
        eprintln!("diagnostic-private-fixture");
        eprintln!("Starting add-on");
        let data = std::path::PathBuf::from(env::var_os("AMP_ADDON_DATA").unwrap());
        for key in ["TMP", "TEMP"] {
            assert_eq!(env::var_os(key).as_deref(), Some(data.as_os_str()));
        }
        let manifest: Value = serde_json::from_slice(&fs::read("addon.json").unwrap()).unwrap();
        let mut lines = io::stdin().lock().lines();
        while let Some(line) = lines.next() {
            let frame: Value = serde_json::from_str(&line.unwrap()).unwrap();
            if frame["topic"] == "addons.grants" {
                fs::write(
                    data.join("grants.json"),
                    frame["data"]["grants"].to_string(),
                )
                .unwrap();
                continue;
            }
            if frame["method"] == "stop" {
                if data.join("ignore_stop").exists() {
                    std::thread::sleep(Duration::from_secs(30));
                }
                fs::write(data.join("stopped"), b"yes").unwrap();
                return;
            }
            if frame["method"] == "probe" {
                println!(
                    "{}",
                    json!({"kind":"request","id":41,"engine":"core","method":"ping","params":{},"origin":"local_ui"})
                );
                io::stdout().flush().unwrap();
                let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                assert_eq!(reply["id"], 41);
                println!(
                    "{}",
                    json!({"kind":"reply","id":frame["id"],"ok":reply["error"]["code"]})
                );
                io::stdout().flush().unwrap();
                continue;
            }
            if frame["method"] == "late" {
                std::thread::sleep(Duration::from_millis(5300));
                println!("{}", json!({"kind":"reply","id":frame["id"],"ok":"stale"}));
                io::stdout().flush().unwrap();
                continue;
            }
            if frame["method"] == "crash" {
                println!("not JSON");
                return;
            }
            assert_eq!(frame["method"], "hello");
            assert_eq!(frame["params"]["api"], 1);
            fs::write(
                data.join("hello.json"),
                frame["params"]["grants"].to_string(),
            )
            .unwrap();
            match fs::read_to_string(data.join("mode"))
                .unwrap_or_default()
                .as_str()
            {
                "timeout" => std::thread::sleep(Duration::from_secs(30)),
                "mismatch" => println!("{}", json!({"kind":"reply","id":0,"ok":{"manifest":{}}})),
                _ => println!(
                    "{}",
                    json!({"kind":"reply","id":0,"ok":{"manifest":manifest}})
                ),
            }
            io::stdout().flush().unwrap();
        }
        return;
    }
    let Ok(platform) = platform() else { return };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let data = root.join("data");
    fs::create_dir(&data).unwrap();
    let entry = format!("bin/{platform}/fixture.exe");
    let exe = root.join(&entry);
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    let size = fs::copy(env::current_exe().unwrap(), &exe).unwrap();
    let mut digest = Sha256::new();
    io::copy(&mut fs::File::open(&exe).unwrap(), &mut digest).unwrap();
    let hash = format!("sha256:{:x}", digest.finalize());
    let manifest = json!({"api":1,"id":"community.example.fixture","name":"Fixture","title":"FIXTURE","version":"1.0.0","publisher":{"name":"Example"},"description":"Test","provides":["engine"],"entry":{(platform):entry},"uses":{},"permissions":[],"exports":[{"name":"probe","callers":["dj"],"params":{},"reply":{}},{"name":"late","callers":[],"params":{},"reply":{}},{"name":"crash","callers":[],"params":{},"reply":{}}],"min_app":"2.0.0-alpha.14","size_bytes":size,"files":{(entry.as_str()):hash,"README.md":hash,"icon.png":hash}});
    fs::write(
        root.join("addon.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let grants = Default::default();
    for mode in ["mismatch", "timeout"] {
        fs::write(data.join("mode"), mode).unwrap();
        let err = Process::start(root, &data, &manifest, &grants)
            .await
            .err()
            .unwrap();
        assert_eq!(
            err,
            if mode == "mismatch" {
                "Invalid add-on handshake"
            } else {
                "Add-on handshake timed out"
            }
        );
    }
    fs::write(data.join("mode"), "normal").unwrap();
    let process = Process::start(root, &data, &manifest, &grants)
        .await
        .unwrap();
    process.stop().await.unwrap();
    assert_eq!(fs::read(data.join("stopped")).unwrap(), b"yes");

    use amp_api::{ErrorCode, Origin, Outcome, Request};
    let core = amp_core::Core::new(root.join("profile")).unwrap();
    let id = amp_api::EngineId::new("community.example.fixture").unwrap();
    let call = |method: &str, origin: Origin| {
        core.request(
            Request {
                id: 99,
                method: method.into(),
                engine: id.clone(),
                params: json!({}),
                origin: Origin::LocalUi,
            },
            origin,
        )
    };
    let connect = || amp_addons::bridge::connect(&core, root, &data, &manifest, Default::default());
    connect().await.unwrap();
    let denied = call(
        "probe",
        Origin::Engine {
            engine: "remote".parse().unwrap(),
        },
    )
    .await;
    assert!(matches!(denied.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied));
    let reply = call(
        "probe",
        Origin::Engine {
            engine: "dj".parse().unwrap(),
        },
    )
    .await;
    assert_eq!(reply.id, 99);
    assert_eq!(reply.outcome, Outcome::Ok(json!("denied")));
    assert!(
        matches!(call("late",Origin::LocalUi).await.outcome,Outcome::Error(e) if e.code==ErrorCode::Timeout)
    );
    assert_eq!(
        call("probe", Origin::LocalUi).await.outcome,
        Outcome::Ok(json!("denied"))
    );
    assert!(matches!(
        call("crash", Origin::LocalUi).await.outcome,
        Outcome::Error(_)
    ));
    // A crashed add-on restarts on its own (#341) instead of staying unavailable.
    let mut back = false;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if call("probe", Origin::LocalUi).await.outcome == Outcome::Ok(json!("denied")) {
            back = true;
            break;
        }
    }
    assert!(back, "the add-on did not restart after a crash");
    core.remove(&id).await.unwrap();
    connect().await.unwrap();
    assert_eq!(
        call("probe", Origin::LocalUi).await.outcome,
        Outcome::Ok(json!("denied"))
    );
    core.remove(&id).await.unwrap();
    core.stop().await;
    fs::write(data.join("ignore_stop"), b"").unwrap();
    let hung = Process::start(root, &data, &manifest, &grants)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(4), hung.stop())
        .await
        .unwrap()
        .unwrap();
    manager_roundtrip(&exe, &entry, manifest.clone()).await;
    fs::write(&exe, b"changed").unwrap();
    assert_eq!(
        Process::start(root, &data, &manifest, &grants)
            .await
            .err()
            .unwrap(),
        "This add-on's files don't match"
    );
}

#[cfg(not(target_os = "android"))]
async fn manager_roundtrip(exe: &std::path::Path, entry: &str, mut manifest: serde_json::Value) {
    use amp_api::{Edition, EngineId, Origin, Outcome, Request};
    use amp_core::Core;
    use serde_json::{Value, json};
    use std::{fs, time::Duration};

    async fn start(profile: &std::path::Path) -> Core {
        let profile = profile.to_owned();
        let core = Core::new(profile.clone()).unwrap();
        let router = core.clone();
        core.install(move || {
            amp_addons::manager::Manager::new(router.clone(), profile.clone(), Edition::Lite)
        })
        .await
        .unwrap();
        core
    }
    async fn call(core: &Core, method: &str, params: Value) -> Value {
        let request = Request {
            id: 1,
            engine: "addons".parse().unwrap(),
            method: method.into(),
            params,
            origin: Origin::LocalUi,
        };
        match core.request(request, Origin::LocalUi).await.outcome {
            Outcome::Ok(value) => value,
            Outcome::Error(e) => panic!("{method} failed: {e}"),
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("package");
    let output = dir.path().join("fixture.ampaddon");
    let profile = dir.path().join("profile");
    let id: EngineId = serde_json::from_value(manifest["id"].clone()).unwrap();
    let data = profile.join("addons").join(id.as_str()).join("data");
    fs::create_dir_all(package.join(entry).parent().unwrap()).unwrap();
    fs::copy(exe, package.join(entry)).unwrap();
    fs::write(package.join("README.md"), "Integration test").unwrap();
    png::Encoder::new(
        fs::File::create(package.join("icon.png")).unwrap(),
        256,
        256,
    )
    .write_header()
    .unwrap()
    .write_image_data(&vec![0; 256 * 256])
    .unwrap();
    manifest["permissions"] = json!([{"name":"player.read","why":"Display playback"}]);
    fs::write(package.join("addon.json"), manifest.to_string()).unwrap();
    amp_addons::pack::pack(&package, &output).unwrap();

    let core = start(&profile).await;
    let file = json!({"path":output});
    let target = json!({"id":id});
    assert_eq!(
        call(&core, "inspect", file.clone()).await["permissions"][0]["new"],
        true
    );
    assert_eq!(call(&core, "import", file).await["enabled"], false);
    assert!(!data.join("hello.json").exists());
    call(&core, "enable", target.clone()).await;
    assert_eq!(fs::read_to_string(data.join("hello.json")).unwrap(), "[]");
    assert_eq!(call(&core, "list", json!({})).await[0]["state"], "running");
    call(
        &core,
        "grant",
        json!({"id":id,"permission":"player.read","on":true}),
    )
    .await;
    let outcome = core
        .request(
            Request {
                id: 55,
                engine: id.clone(),
                method: "probe".into(),
                params: json!({}),
                origin: Origin::LocalUi,
            },
            Origin::LocalUi,
        )
        .await
        .outcome;
    assert_eq!(outcome, Outcome::Ok(json!("denied")));
    let lines = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let output = call(&core, "output", target.clone()).await;
            if !output["lines"][1].is_null() {
                break output;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(lines["lines"][0]["text"], "[redacted]");
    assert_eq!(lines["lines"][1]["text"], "Starting add-on");
    let log = call(&core, "log", target.clone()).await;
    assert_eq!(log[0]["method"], "core.ping");
    assert_eq!(log[0]["outcome"], "denied");
    let expected = json!(["player.read"]).to_string();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fs::read_to_string(data.join("grants.json")).ok().as_ref() != Some(&expected) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    core.stop().await;
    let core = start(&profile).await;
    assert_eq!(
        fs::read_to_string(data.join("hello.json")).unwrap(),
        expected
    );
    call(&core, "disable", target.clone()).await;
    assert!(core.engine_status(&id).is_none());
    call(&core, "remove", json!({"id":id,"keep_data":true})).await;
    assert!(data.join("stopped").exists());
    let audit = fs::read_to_string(profile.join("logs/addons.log")).unwrap();
    assert!(audit.contains("stderr_bytes"));
    assert!(!audit.contains("diagnostic-private-fixture"));
    assert_eq!(call(&core, "list", json!({})).await, json!([]));
    core.stop().await;
}
