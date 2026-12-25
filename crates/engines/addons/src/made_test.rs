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
    let base = root.join("bookshelf-data/engines/bookshelf");
    let blocker = base.join("transcripts");
    // Force an import failure after Lab has already finished the M4B.
    fs::File::create_new(&blocker).unwrap();
    let attempt = || async {
        let mut events = core.subscribe();
        let queued = ok(call(&core, "lab", "make_audiobook", params.clone()).await);
        tokio::time::timeout(Duration::from_secs(120), async {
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
        .unwrap()
    };
    let failure = attempt().await;
    assert_eq!(failure["state"], "failed", "{failure}");
    let book = base.join("made/Generated book/Generated book.m4b");
    let sidecar = book.with_extension("json");
    let stamp = || {
        [&book, &sidecar].map(|p| {
            (
                p.metadata().unwrap().modified().unwrap(),
                Sha256::digest(fs::read(p).unwrap()),
            )
        })
    };
    let original = stamp();
    let receipt = root.join("lab-data/engines/lab").join(format!(
        "book-registration-{:x}.json",
        Sha256::digest(b"Generated book")
    ));
    let saved_receipt = fs::read(&receipt).unwrap();
    fs::remove_file(&blocker).unwrap();
    fs::remove_file(&doc).unwrap();
    // An otherwise valid replacement with the same job ID is not ours.
    let held = sidecar.with_extension("held");
    fs::rename(&sidecar, &held).unwrap();
    let mut changed = fs::read(&held).unwrap();
    changed.push(b' ');
    fs::write(&sidecar, &changed).unwrap();
    let denied = attempt().await;
    assert_eq!(denied["state"], "failed", "{denied}");
    assert_eq!(fs::read(&sidecar).unwrap(), changed);
    assert_eq!(fs::read(&receipt).unwrap(), saved_receipt);
    fs::remove_file(&sidecar).unwrap();
    fs::rename(&held, &sidecar).unwrap();
    let result = attempt().await;
    assert_eq!(result["state"], "done", "{result}");
    assert_eq!(result["job"], failure["job"]);
    assert_eq!(stamp(), original);
    assert!(!receipt.exists());
    // Simulate an acknowledgement lost after Bookshelf committed. Repeating
    // the exact handoff must not add another Library row or change the files.
    fs::write(&receipt, saved_receipt).unwrap();
    let repeated = attempt().await;
    assert_eq!(repeated["state"], "done", "{repeated}");
    assert_eq!(repeated["book"], result["book"]);
    assert_eq!(stamp(), original);
    let list = ok(call(&core, "bookshelf", "list", json!({})).await);
    assert_eq!(list.as_array().unwrap().len(), 1);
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
