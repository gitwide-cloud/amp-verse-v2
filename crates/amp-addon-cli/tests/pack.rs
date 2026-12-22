use std::{fs, process::Command};

#[test]
fn pack_and_check_never_execute_or_overwrite() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("input");
    fs::create_dir_all(root.join("bin/linux-x64")).unwrap();
    let manifest = r#"{"api":1,"id":"community.example.counter","name":"Counter","title":"COUNTER","publisher":{"name":"Example"},"version":"1.0.0","min_app":"2.0.0","description":"Generated fixture","entry":{"linux-x64":"bin/linux-x64/counter"},"provides":["engine"],"uses":{},"permissions":[],"exports":[]}"#;
    fs::write(root.join("addon.json"), manifest).unwrap();
    fs::write(root.join("README.md"), "Counter").unwrap();
    fs::write(root.join("bin/linux-x64/counter"), "inert fixture").unwrap();
    png::Encoder::new(fs::File::create(root.join("icon.png")).unwrap(), 256, 256)
        .write_header()
        .unwrap()
        .write_image_data(&vec![0; 256 * 256])
        .unwrap();
    let out = temp.path().join("counter.ampaddon");
    let run = || Command::new(env!("CARGO_BIN_EXE_amp-addon"));
    let pack = || {
        run()
            .arg("pack")
            .arg(&root)
            .arg("--out")
            .arg(&out)
            .output()
            .unwrap()
    };
    let result = pack();
    assert!(result.status.success(), "{:?}", result.stderr);
    assert!(run().arg("check").arg(&out).status().unwrap().success());
    assert_eq!(
        fs::read_to_string(root.join("addon.json")).unwrap(),
        manifest
    );
    fs::write(&out, "existing").unwrap();
    assert_eq!(pack().status.code(), Some(1));
    assert_eq!(fs::read_to_string(&out).unwrap(), "existing");
    assert_eq!(
        run().arg("check").arg(&out).output().unwrap().status.code(),
        Some(1)
    );
    let official = temp.path().join("lab.ampaddon");
    fs::write(
        root.join("addon.json"),
        manifest.replace("community.example.counter", "lab"),
    )
    .unwrap();
    let result = run()
        .arg("pack")
        .arg(&root)
        .arg("--out")
        .arg(&official)
        .args(["--catalog-id", "lab"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    let checked = run()
        .arg("check")
        .arg(&official)
        .args(["--catalog-id", "lab"])
        .output()
        .unwrap();
    assert!(checked.status.success());
    let metadata: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(metadata["id"], "lab");
    assert_eq!(metadata["entry"]["linux-x64"], "bin/linux-x64/counter");
    assert!(
        !run()
            .arg("check")
            .arg(&official)
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn starter_creates_a_new_project_only() {
    let dir = tempfile::tempdir().unwrap();
    let create = |id: &str| {
        Command::new(env!("CARGO_BIN_EXE_amp-addon"))
            .current_dir(dir.path())
            .args(["new", id, "--kind", "engine,screen.web"])
            .output()
            .unwrap()
            .status
    };
    assert!(!create("cast").success());
    assert!(!create("../unsafe").success());
    let id = "community.example.starter";
    assert!(create(id).success());
    assert!(!create(id).success());
    let root = dir.path().join(id);
    for p in [
        "Cargo.toml",
        "src/main.rs",
        "README.md",
        "package/web/index.html",
        "package/icon.png",
        "package/addon.json",
    ] {
        assert!(root.join(p).is_file());
    }
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("package/addon.json")).unwrap()).unwrap();
    assert_eq!(json["id"], id);
    assert_eq!(json["permissions"], serde_json::json!([]));
    assert_eq!(json["web"], "web/index.html");
}
