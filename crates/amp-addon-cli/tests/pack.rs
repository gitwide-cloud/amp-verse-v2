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
}
