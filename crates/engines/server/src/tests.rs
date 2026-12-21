use super::*;
use amp_core::Core;
async fn call(core: &Core, m: &str, p: Value) -> Result<Value> {
    ok(core
        .request(
            Request {
                id: 1,
                engine: "server".parse().unwrap(),
                method: m.into(),
                params: p,
                origin: Origin::LocalUi,
            },
            Origin::LocalUi,
        )
        .await
        .outcome)
}
#[tokio::test]
async fn client_process() {
    let Ok(connect) = std::env::var("AMP_TEST_INVITE") else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let core = Core::new(d.path().into()).unwrap();
    core.install(|| Server::new(false)).await.unwrap();
    call(&core, "connect", serde_json::from_str(&connect).unwrap())
        .await
        .unwrap();
    let v = call(&core, "sync", json!({"since":0})).await.unwrap();
    assert_eq!(v["remote"]["address"], "192.0.2.100:18791");
    core.stop().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_process_sync_and_revocation() {
    let d = tempfile::tempdir().unwrap();
    let core = Core::new(d.path().into()).unwrap();
    core.install(|| Server::new(true)).await.unwrap();
    let invite = call(&core, "pair_start", json!({})).await.unwrap();
    assert!(invite["qr_svg"].as_str().unwrap().contains("<svg"));
    let ip = |addr: &str| json!({"mode":"manual","settings":{"address":addr}});
    call(&core, "set_remote", ip("192.0.2.99:18791"))
        .await
        .unwrap();
    call(&core, "set_remote", ip("192.0.2.100:18791"))
        .await
        .unwrap();
    let output = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::client_process"])
        .env("AMP_TEST_INVITE", invite.to_string())
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    let devices = call(&core, "devices", json!({})).await.unwrap();
    assert_eq!(devices.as_array().unwrap().len(), 1);
    let log = call(&core, "connection_log", json!({"limit":2}))
        .await
        .unwrap();
    assert_eq!(log[0]["operation"], "sync");
    assert!(!log.to_string().contains(invite["code"].as_str().unwrap()));
    call(&core, "revoke", json!({"device":devices[0]["id"]}))
        .await
        .unwrap();
    assert_eq!(
        call(&core, "devices", json!({})).await.unwrap()[0]["revoked"],
        true
    );
    assert!(
        call(&core, "incoming", json!({"peer":"127.0.0.1:9","packet":{}}))
            .await
            .is_err()
    );
    core.stop().await;
}
