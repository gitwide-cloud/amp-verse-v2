//! Windows smoke test for the packaged voice, two actual JSONL processes and
//! the host router. Only run with locally built binaries in the named folders.
use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

async fn start(core: &Core, root: &Path, id: &str) -> watch::Sender<BTreeSet<String>> {
    let binaries =
        PathBuf::from(std::env::var_os("AMP_TEST_BIN_DIR").expect("set AMP_TEST_BIN_DIR"));
    let voice =
        PathBuf::from(std::env::var_os("AMP_TEST_VOICE_DIR").expect("set AMP_TEST_VOICE_DIR"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../addons")
        .join(id);
    let install = root.join(id);
    let data = root.join(format!("{id}-data"));
    let bin = "bin/windows-x64";
    fs::create_dir_all(install.join(bin)).unwrap();
    fs::create_dir_all(&data).unwrap();
    let mut package: Value =
        serde_json::from_slice(&fs::read(source.join("addon.json")).unwrap()).unwrap();
    package["entry"] = json!({"windows-x64":format!("{bin}/{id}.exe")});
    let mut size = 0u64;
    let mut copy = |source: PathBuf, name: String| {
        let bytes = fs::read(source).unwrap();
        size += bytes.len() as u64;
        fs::write(install.join(&name), &bytes).unwrap();
        package["files"][name] = json!(format!("sha256:{:x}", Sha256::digest(&bytes)));
    };
    for asset in ["README.md", "icon.png"] {
        copy(source.join(asset), asset.into());
    }
    copy(
        binaries.join(format!("{id}.exe")),
        format!("{bin}/{id}.exe"),
    );
    if id == "lab" {
        for file in [
            "amp-narrator.exe",
            "af_heart.bin",
            "lexicon.json",
            "kokoro.onnx",
            "onnxruntime.dll",
        ] {
            copy(voice.join(file), format!("{bin}/{file}"));
        }
    }
    package["size_bytes"] = json!(size);
    let raw = serde_json::to_vec(&package).unwrap();
    fs::write(install.join("addon.json"), &raw).unwrap();
    let manifest = crate::package::parse_manifest(&raw, Some(id)).unwrap();
    connect_package(core, &install, &data, &package, BTreeSet::new(), manifest)
        .await
        .unwrap()
}

async fn call(core: &Core, engine: &str, method: &str, params: Value) -> Outcome {
    core.request(
        Request {
            id: 1,
            engine: engine.parse().unwrap(),
            method: method.into(),
            params,
            origin: Origin::LocalUi,
        },
        Origin::LocalUi,
    )
    .await
    .outcome
}
fn ok(value: Outcome) -> Value {
    match value {
        Outcome::Ok(v) => v,
        Outcome::Error(e) => panic!("call failed: {e:?}"),
    }
}

#[tokio::test]
#[ignore = "requires locally built Windows Lab, Bookshelf and the staged voice worker"]
async fn standalone_made_book() {
    let temp = tempfile::Builder::new()
        .prefix("amp-made-")
        .tempdir()
        .unwrap();
    let root = temp.path();
    let core = Core::new(root.join("profile")).unwrap();
    let _shelf = start(&core, root, "bookshelf").await;
    let _lab = start(&core, root, "lab").await;
    let doc = root.join("generated.md");
    fs::write(
        &doc,
        "# First\nThe bird flew over a green hill.\n# Second\nA silver moon rose above the forest.",
    )
    .unwrap();
    let params = json!({"path":doc,"voice":"af_heart","title":"Generated book","author":"Local test","speed":1.0,"chapters_at_headings":true,"skip_notes":true});
    assert!(
        matches!(call(&core,"lab","make_audiobook",params.clone()).await,Outcome::Error(e) if e.code==ErrorCode::Denied)
    );
    core.grant(&"lab".parse().unwrap(), made_books::PERMISSION, true)
        .unwrap();
    let mut events = core.subscribe();
    let queued = ok(call(&core, "lab", "make_audiobook", params).await);
    let result = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.topic == "lab.job"
                && event.data["job"] == queued["job"]
                && matches!(
                    event.data["state"].as_str(),
                    Some("done" | "failed" | "cancelled")
                )
            {
                break event.data;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(result["state"], "done", "{result}");
    let id = result["book"].as_str().unwrap();
    let saved = ok(call(&core, "bookshelf", "get", json!({"id":id})).await);
    assert_eq!(saved["book"]["kind"], "tts");
    assert_eq!(saved["book"]["transcript"], "aligned");
    assert_eq!(saved["book"]["visibility"], "private");
    assert_eq!(saved["chapters"][1]["title"], "Second");
    let second = saved["chapters"][1]["start"].as_f64().unwrap();
    assert!(second > 1.);
    let hits = ok(call(
        &core,
        "bookshelf",
        "search",
        json!({"id":id,"query":"silver moon"}),
    )
    .await);
    assert!((hits[0]["at"].as_f64().unwrap() - second).abs() < 1.);
    core.stop().await;
}
