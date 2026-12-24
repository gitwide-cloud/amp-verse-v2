use super::*;
use std::{fs, io::Write, path::Path, sync::Arc};
use zip::{ZipWriter, write::SimpleFileOptions};

const SCRIPT: &str = r#"import json, sys
from pathlib import Path
request=json.load(sys.stdin)
if request["verb"]=="ping":
    with Path("pings").open("a") as f: f.write("x")
print(json.dumps({"ok": True,"items":[{"url":"https://audio.invalid/test"}]}))
"#;

fn manifest(name: &str) -> String {
    json!({"name":name,"description":"test provider","hosts":["audio.invalid"],"run":["python","provider.py"],"amp_runtime":"python"}).to_string()
}
fn bundle(file: &Path, prefix: &str, extra: Option<&str>) {
    let mut z = ZipWriter::new(fs::File::create(file).unwrap());
    let opts = SimpleFileOptions::default();
    for (name, content) in [
        ("provider.json", manifest("Direct link")),
        ("provider.py", SCRIPT.to_owned()),
    ] {
        z.start_file(format!("{prefix}{name}"), opts).unwrap();
        z.write_all(content.as_bytes()).unwrap();
    }
    match extra {
        Some("link") => z.add_symlink("link", "provider.py", opts).unwrap(),
        Some(path) => {
            z.start_file(path, opts).unwrap();
            z.write_all(b"x").unwrap();
        }
        None => {}
    }
    z.finish().unwrap();
}

fn fake(path: &Path) -> (Arc<FakeCore>, Ctx) {
    let f = Arc::new(FakeCore::default());
    let dir = path.join("engines/downloader");
    fs::create_dir_all(&dir).unwrap();
    let ctx = f.ctx("downloader".parse().unwrap(), dir);
    (f, ctx)
}

#[tokio::test]
async fn folder_and_zip_roundtrip() {
    if provider::python_runtime().is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "Provide AMPD_PYTHON for the integration test"
        );
        eprintln!("Set AMPD_PYTHON to run the Python process fixture.");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (events, ctx) = fake(root);
    let mut engine = Downloader::default();
    let dir = root.join("Example");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("provider.json"), manifest("Direct link")).unwrap();
    fs::write(dir.join("provider.py"), SCRIPT).unwrap();
    let flat = root.join("flat.zip");
    let nested = root.join("nested.zip");
    bundle(&flat, "", None);
    bundle(&nested, "package/", None);
    let home = root.join("downloader/providers");
    for path in [&dir, &flat, &nested] {
        let args = json!({"path":path});
        let info = engine
            .run("inspect_source", args.clone(), &ctx)
            .await
            .unwrap();
        assert_eq!(info["runtime"], "python");
        assert_eq!(info["files"], 2);
        assert_eq!(info["name"], "Direct link");
        assert!(!dir.join("pings").exists());
        assert!(!home.join("source-direct.link").exists());
        assert_eq!(
            engine.run("add_source", args.clone(), &ctx).await.unwrap(),
            info
        );
        assert_eq!(
            fs::read(home.join("source-direct.link/pings")).unwrap(),
            b"x"
        );
        assert_eq!(
            engine.run("providers", json!({}), &ctx).await.unwrap(),
            json!(["Direct link"])
        );
        assert_eq!(
            engine
                .run(
                    "search",
                    json!({"provider":"Direct link","query":"a"}),
                    &ctx
                )
                .await
                .unwrap()[0]["item"],
            "https://audio.invalid/test"
        );
        for m in ["inspect_source", "add_source"] {
            let err = engine.run(m, args.clone(), &ctx).await.unwrap_err();
            assert_eq!(err.code, ErrorCode::BadParams);
            assert!(err.message.contains("already added"));
        }
        engine
            .run("remove_source", json!({"name":"Direct link"}), &ctx)
            .await
            .unwrap();
        assert_eq!(
            engine.run("providers", json!({}), &ctx).await.unwrap(),
            json!([])
        );
        assert!(path.exists());
    }
    assert_eq!(
        events
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.topic == "downloader.providers")
            .count(),
        6
    );
    fs::write(dir.join("provider.py"), "print('{\"ok\":false}')").unwrap();
    let err = engine
        .run("add_source", json!({"path":dir}), &ctx)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Failed);
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);
    assert_eq!(fs::read_dir(ctx.data_dir()).unwrap().count(), 0);
}

#[tokio::test]
async fn reject_bad_paths_before_execution_and_nonlocal_origins() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, ctx) = fake(tmp.path());
    let mut engine = Downloader::default();
    let file = tmp.path().join("test.zip");
    for path in [
        "../escape",
        "link",
        "C:/outside",
        "Provider.py",
        "nested/../provider.py",
    ] {
        bundle(&file, "", Some(path));
        assert_eq!(
            engine
                .run("inspect_source", json!({"path":file}), &ctx)
                .await
                .unwrap_err()
                .code,
            ErrorCode::BadParams
        );
    }
    for method in ["inspect_source", "add_source", "remove_source"] {
        for origin in [
            Origin::PairedDevice {
                device: "test".into(),
            },
            Origin::Engine {
                engine: "remote".parse().unwrap(),
            },
        ] {
            let r = Request {
                id: 1,
                engine: "downloader".parse().unwrap(),
                method: method.into(),
                params: json!({}),
                origin,
            };
            assert!(
                matches!(engine.handle(r,&ctx).await,Outcome::Error(e) if e.code==ErrorCode::Denied)
            );
        }
    }
    let dir = tmp.path().join("provider");
    fs::create_dir(&dir).unwrap();
    let path = json!({"path":dir});
    assert!(
        engine
            .run("inspect_source", path.clone(), &ctx)
            .await
            .unwrap_err()
            .message
            .contains("no provider.json")
    );
    fs::write(
        dir.join("provider.json"),
        json!({"name":"Example","hosts":["audio.invalid"],"run":["../test.zip"]}).to_string(),
    )
    .unwrap();
    assert!(
        engine
            .run("inspect_source", path.clone(), &ctx)
            .await
            .is_err()
    );
    fs::write(dir.join("provider.json"), manifest("Valid")).unwrap();
    fs::File::create(dir.join("provider.py"))
        .unwrap()
        .set_len(50 * 1024 * 1024 + 1)
        .unwrap();
    assert!(
        engine
            .run("inspect_source", path, &ctx)
            .await
            .unwrap_err()
            .message
            .contains("50 MB")
    );
}
