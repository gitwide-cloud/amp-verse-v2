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
        for line in io::stdin().lock().lines() {
            let frame: Value = serde_json::from_str(&line.unwrap()).unwrap();
            if frame["method"] == "stop" {
                if data.join("ignore_stop").exists() {
                    std::thread::sleep(Duration::from_secs(30));
                }
                fs::write(data.join("stopped"), b"yes").unwrap();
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
    let manifest = json!({"api":1,"id":"community.example.fixture","name":"Fixture","title":"FIXTURE","version":"1.0.0","publisher":{"name":"Example"},"description":"Test","provides":["engine"],"entry":{(platform):entry},"uses":{},"permissions":[],"exports":[],"min_app":"2.0.0-alpha.14","size_bytes":size,"files":{(entry):hash,"README.md":hash,"icon.png":hash}});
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
