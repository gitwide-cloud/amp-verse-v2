//! Run with cargo test -p amp-standalone --test android_jni -- --ignored
//! after fetching Android dependencies. Uses the host JDK, no device or music.
use std::{env::consts, fs, process::Command};

#[test]
#[ignore = "requires javac, java and the Android JNI crates in the Cargo cache"]
fn attached_worker_releases_arrays_and_recovers_from_java_exceptions() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // Compile the actual bridge as a host JNI library without linking Android
    // platform APIs into the desktop build or changing the app's dependencies.
    fs::write(
        dir.join("Cargo.toml"),
        r#"[workspace]
[package]
name = "bridge_probe"
version = "0.0.0"
edition = "2024"
[lib]
crate-type = ["cdylib"]
path = "lib.rs"
[dependencies]
jni = "0.21"
"#,
    )
    .unwrap();
    fs::write(
        dir.join("callback.rs"),
        include_str!("../src/android/callback.rs"),
    )
    .unwrap();
    fs::write(
        dir.join("lib.rs"),
        r#"mod callback;
use jni::{JNIEnv, objects::JObject};

#[unsafe(no_mangle)]
pub extern "system" fn Java_BridgeProbe_exercise(env: JNIEnv, service: JObject) -> i32 {
    let Ok(vm) = env.get_java_vm() else { return -1 };
    let Ok(target) = env.new_global_ref(service) else { return -2 };
    let mut bytes = vec![0u8; 128 * 1024];
    // One Java entry keeps the thread attached across all callbacks. Returning
    // to Java between calls would implicitly drop the refs and hide a leak.
    for i in 0..4096 {
        bytes[0] = match i % 16 { 1 => 1, 2 => 2, _ => 0 };
        let reply = callback::forward(&vm, &target, &bytes);
        if env.exception_check().unwrap_or(true) { return -3; }
        if bytes[0] == 0 && reply.as_deref() != Some(&bytes[..])
            || bytes[0] != 0 && reply.is_some() { return i; }
    }
    4096
}
"#,
    )
    .unwrap();
    fs::write(
        dir.join("BridgeProbe.java"),
        r#"class BridgeProbe {
    private native int exercise();
    private int calls;
    private byte[] forward(byte[] bytes) {
        ++calls;
        if (bytes[0] == 1) return null;
        if (bytes[0] == 2) throw new OutOfMemoryError("synthetic callback exception");
        return bytes.clone();
    }
    public static void main(String[] args) {
        System.load(args[0]);
        BridgeProbe service = new BridgeProbe();
        int count = service.exercise();
        if (count != 4096 || service.calls != 4096)
            throw new AssertionError("completed=" + count + " callbacks=" + service.calls);
    }
}
"#,
    )
    .unwrap();
    let run = |cmd: &mut Command| {
        let status = cmd.current_dir(dir).status().unwrap();
        assert!(status.success(), "{cmd:?} returned {status}");
    };
    run(amp_process::command(env!("CARGO")).args(["build", "--offline", "--target-dir", "target"]));
    run(amp_process::command("javac").arg("BridgeProbe.java"));
    let library = format!("{}bridge_probe{}", consts::DLL_PREFIX, consts::DLL_SUFFIX);
    run(amp_process::command("java")
        .args(["-Xmx32m", "-Xcheck:jni", "-cp", ".", "BridgeProbe"])
        .arg(dir.join("target/debug").join(library)));
}
