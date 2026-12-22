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
        let data = std::path::PathBuf::from(env::var_os("AMP_ADDON_DATA").unwrap());
        let manifest: Value = serde_json::from_slice(&fs::read("addon.json").unwrap()).unwrap();
        let mut lines = io::stdin().lock().lines();
        while let Some(line) = lines.next() {
            let frame: Value = serde_json::from_str(&line.unwrap()).unwrap();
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
            assert_eq!(frame["params"]["grants"], json!([]));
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
    let manifest = json!({"api":1,"id":"community.example.fixture","name":"Fixture","title":"FIXTURE","version":"1.0.0","publisher":{"name":"Example"},"description":"Test","provides":["engine"],"entry":{(platform):entry},"uses":{},"permissions":[],"exports":[{"name":"probe","callers":["dj"],"params":{},"reply":{}},{"name":"late","callers":[],"params":{},"reply":{}},{"name":"crash","callers":[],"params":{},"reply":{}}],"min_app":"2.0.0-alpha.14","size_bytes":size,"files":{(entry):hash,"README.md":hash,"icon.png":hash}});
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
    let mut events = core.subscribe();
    assert!(matches!(
        call("crash", Origin::LocalUi).await.outcome,
        Outcome::Error(_)
    ));
    let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(event.data["state"], "unavailable");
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
    fs::write(&exe, b"changed").unwrap();
    assert_eq!(
        Process::start(root, &data, &manifest, &grants)
            .await
            .err()
            .unwrap(),
        "This add-on's files don't match"
    );
}
