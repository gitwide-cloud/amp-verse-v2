use super::*;
use amp_core::Core;
async fn call(core: &Core, m: &str, p: Value) -> Result<Value> {
    request(core, "server", m, p).await
}
pub(super) async fn request(core: &Core, engine: &str, m: &str, p: Value) -> Result<Value> {
    ok(core
        .request(
            Request {
                id: 1,
                engine: engine.parse().unwrap(),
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
async fn paired_genius_rechecks_profile_and_rejects_hidden_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("server".parse().unwrap(), dir.path().to_owned());
    std::fs::create_dir_all(ctx.data_dir()).unwrap();
    let limits =
        json!({"max_rating":"all","allow_unrated":false,"admin":false,"unrated_as":"adult"});
    core.replies.lock().unwrap().extend([
        (
            "icq.profile_dispatch".into(),
            Outcome::Ok(json!({"limits":limits})),
        ),
        ("library.has_songs".into(), Outcome::Ok(json!([false]))),
    ]);
    for (method, params) in [
        ("result", json!({"id":"private"})),
        ("need", json!({"ids":["private"]})),
        ("analyze", json!({"ids":["private"]})),
    ] {
        assert_eq!(
            check_genius_catalog(&ctx, "phone", method, &params)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        assert_eq!(
            core.calls.lock().unwrap().last().unwrap().params["_limits"],
            limits
        );
    }
    core.replies
        .lock()
        .unwrap()
        .insert("library.has_songs".into(), Outcome::Ok(json!([true])));
    check_genius_catalog(&ctx, "phone", "result", &json!({"id":"visible"}))
        .await
        .unwrap();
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
    core.install(amp_library::LibraryEngine::default)
        .await
        .unwrap();
    let v = call(&core, "sync", json!({"since":0})).await.unwrap();
    assert_eq!(v["remote"]["address"], "192.0.2.100:18791");
    assert_eq!(
        call(&core, "remote_status", json!({})).await.unwrap()["remote"],
        v["remote"]
    );
    let summary = request(&core, "library", "sync_catalog", json!({}))
        .await
        .unwrap();
    assert_eq!(summary["total"], 101);
    let page = request(&core, "library", "cached_catalog", json!({"offset":0}))
        .await
        .unwrap();
    assert_eq!(page["next_offset"], 100);
    assert_eq!(page["songs"].as_array().unwrap().len(), 100);
    assert!(
        page["songs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("path").is_none() && row.get("art").is_none())
    );
    let tail = request(
        &core,
        "library",
        "cached_catalog",
        json!({"offset":100,"revision":summary["revision"]}),
    )
    .await
    .unwrap();
    assert_eq!(tail["songs"].as_array().unwrap().len(), 1);
    assert_eq!(
        page["songs"]
            .as_array()
            .unwrap()
            .iter()
            .chain(tail["songs"].as_array().unwrap())
            .filter(|row| row["skip"] == true)
            .count(),
        3
    );
    assert!(tail["next_offset"].is_null());
    use sha2::{Digest, Sha256};
    let tracks: Vec<CatalogTrack> = parse(tail["songs"].clone()).unwrap();
    assert_eq!(serde_json::to_value(&tracks).unwrap(), tail["songs"]);
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&tracks).unwrap()));
    let delta=call(&core,"sync",json!({"since":0,"catalog_offset":100,"catalog_revision":summary["revision"],"catalog_digest":digest})).await.unwrap();
    assert_eq!(delta["catalog"]["reused_digest"], digest);
    assert_eq!(delta["catalog"]["songs"], json!([]));
    assert_eq!(
        request(&core, "library", "sync_catalog", json!({}))
            .await
            .unwrap(),
        summary
    );
    assert_eq!(
        request(&core, "library", "cached_catalog", json!({"offset":100}))
            .await
            .unwrap(),
        tail
    );
    if let Some(path) = std::env::var_os("AMP_TEST_CATALOG_SIGNALS") {
        let signals = std::path::PathBuf::from(path);
        // Directly observe the client's live index, without requesting a resync.
        let client = &core;
        let wait_for = |count: u64, skipped: usize| async move {
            tokio::time::timeout(std::time::Duration::from_secs(40), async {
                loop {
                    let live = request(client, "library", "songs", json!({"offset":0,"limit":150}))
                        .await
                        .unwrap();
                    if live["total"] == count
                        && live["songs"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|s| s["skip"] == true)
                            .count()
                            == skipped
                    {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            })
            .await
            .unwrap();
        };
        wait_for(101, 3).await;
        std::fs::write(signals.join("ready"), []).unwrap();
        wait_for(101, 0).await;
        std::fs::write(signals.join("patched"), []).unwrap();
        wait_for(0, 0).await;
        assert_eq!(
            request(&core, "library", "cached_catalog", json!({"offset":0}))
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    core.stop().await;
}

#[test]
fn connection_history_survives_restart_and_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let db = auth::Auth::open(dir.path()).unwrap();
    let conn = rusqlite::Connection::open(dir.path().join("devices.sqlite3")).unwrap();
    conn.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<500)
        INSERT INTO connections(time,peer,allowed,operation) SELECT i,'127.0.0.1',1,'sync' FROM n;",
    )
    .unwrap();
    drop(conn);
    db.record(Connection {
        time: 501,
        peer: "127.0.0.1".into(),
        allowed: false,
        operation: "unknown".into(),
    })
    .unwrap();
    drop(db);
    let reopened = auth::Auth::open(dir.path()).unwrap();
    let rows = reopened.history(999).unwrap();
    assert_eq!(rows.len(), 500);
    assert_eq!(rows[499].time, 2);
    assert!(!rows[0].allowed);
    assert_eq!(reopened.history(1).unwrap()[0].time, 501);
    assert!(reopened.history(0).unwrap().is_empty());
    let count: i64 = rusqlite::Connection::open(dir.path().join("devices.sqlite3"))
        .unwrap()
        .query_row("SELECT count(*) FROM connections", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 500);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_process_sync_and_revocation() {
    let d = tempfile::tempdir().unwrap();
    let core = Core::new(d.path().into()).unwrap();
    core.install(|| Server::new(true)).await.unwrap();
    core.install(amp_library::LibraryEngine::default)
        .await
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut bytes = std::fs::read(amp_pcm::tone().path()).unwrap();
    for n in 0..101u8 {
        bytes[44] = n;
        std::fs::write(folder.path().join(format!("Tone {n:03}.wav")), &bytes).unwrap();
    }
    request(
        &core,
        "library",
        "add_folder",
        json!({"path":folder.path()}),
    )
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(90), async {
        while request(&core, "library", "scans", json!({})).await.unwrap() != json!([]) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        request(&core, "library", "stats", json!({})).await.unwrap()["songs"],
        101
    );
    let batch = request(&core, "library", "songs", json!({"offset":0,"limit":3}))
        .await
        .unwrap();
    let ids: Vec<_> = batch["songs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].clone())
        .collect();
    assert_eq!(
        request(&core, "library", "set_skip", json!({"ids":ids,"skip":true}))
            .await
            .unwrap()["changed"],
        3
    );
    let invite = call(&core, "pair_start", json!({})).await.unwrap();
    assert!(invite["qr_svg"].as_str().unwrap().contains("<svg"));
    let ip = |addr: &str| json!({"mode":"manual","settings":{"address":addr}});
    call(&core, "set_remote", ip("192.0.2.99:18791"))
        .await
        .unwrap();
    call(&core, "set_remote", ip("192.0.2.100:18791"))
        .await
        .unwrap();
    let signals = tempfile::tempdir().unwrap();
    let mut child =
        tokio::process::Command::from(amp_process::command(std::env::current_exe().unwrap()))
            .args(["--exact", "tests::client_process"])
            .env("AMP_TEST_INVITE", invite.to_string())
            .env("AMP_TEST_CATALOG_SIGNALS", signals.path())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
    for marker in ["ready", "patched"] {
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !signals.path().join(marker).exists() {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "Client exited before {marker}"
                );
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        if marker == "ready" {
            request(
                &core,
                "library",
                "set_skip",
                json!({"ids":ids,"skip":false}),
            )
            .await
            .unwrap();
        }
    }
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
    assert!(child.wait().await.unwrap().success());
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

#[cfg(not(target_os = "android"))]
#[tokio::test]
async fn remote_companion_setup_keeps_grants_and_rejects_duplicate_keys() {
    let root = tempfile::tempdir().unwrap();
    let c = Core::new(root.path().into()).unwrap();
    c.install(|| Server::new(true)).await.unwrap();
    let key = auth::device_key().unwrap();
    let params = json!({"device_key": STANDARD.encode(key.verifying_key().to_bytes())});
    assert!(
        call(&c, "pair_companion", json!({"device_key":"bad"}))
            .await
            .is_err()
    );
    assert!(call(&c, "pair_companion", params.clone()).await.is_err());
    call(&c, "enable_companion", json!({"on":true}))
        .await
        .unwrap();
    let paired = call(&c, "pair_companion", params.clone()).await.unwrap();
    let device = &paired["device"];
    let state = call(&c, "companion_status", json!({})).await.unwrap();
    assert_eq!(state["host"], true);
    assert!(state["endpoint"].as_str().unwrap().starts_with("wss://"));
    assert_eq!(state["controllers"], json!([{"device":device,"on":true}]));
    call(&c, "allow_companion", json!({"device":device,"on":false}))
        .await
        .unwrap();
    assert!(call(&c, "pair_companion", params.clone()).await.is_err());
    assert_eq!(
        call(&c, "companion_status", json!({})).await.unwrap()["controllers"][0]["on"],
        false
    );
    call(&c, "revoke", paired.clone()).await.unwrap();
    assert!(call(&c, "pair_companion", params).await.is_err());
    assert_eq!(
        call(&c, "companion_status", json!({})).await.unwrap()["controllers"],
        json!([])
    );
    c.stop().await;
}

#[tokio::test]
async fn companion_requires_grant_and_cannot_elevate() {
    let root = tempfile::tempdir().unwrap();
    let c = Core::new(root.path().into()).unwrap();
    c.install(|| Server::new(true)).await.unwrap();
    let invite = call(&c, "pair_start", json!({})).await.unwrap();
    let key = auth::device_key().unwrap();
    let paired = call(
        &c,
        "pair_finish",
        json!({"code":invite["code"],"device_key":STANDARD.encode(key.verifying_key().to_bytes())}),
    )
    .await
    .unwrap();
    let id = paired["device"].as_str().unwrap();
    let addr = parse(invite["address"].clone()).unwrap();
    let cert = invite["certificate"].as_str().unwrap();
    let action = |engine: &str, method: &str| {
        auth::sign(
            &key,
            id,
            "companion",
            json!({"kind":"request","id":1,"engine":engine,"method":method,"params":{}}),
            now(),
        )
    };
    let send = |packet| transport::send(addr, cert, packet);
    assert_eq!(
        send(action("player", "pause")).await.unwrap_err().code,
        ErrorCode::Denied
    );
    call(&c, "allow_companion", json!({"device":id,"on":true}))
        .await
        .unwrap();
    call(&c, "enable_companion", json!({"on":false}))
        .await
        .unwrap();
    assert_eq!(
        send(action("player", "pause")).await.unwrap_err().code,
        ErrorCode::Denied
    );
    call(&c, "enable_companion", json!({"on":true}))
        .await
        .unwrap();
    assert_eq!(
        send(action("core", "settings.get")).await.unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(
        send(auth::sign(&key, id, "sync", json!({"since":0}), now()))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    let _ = send(action("player", "pause")).await.unwrap_err();
    let log = std::fs::read_to_string(root.path().join("logs/core.log")).unwrap();
    assert!(
        log.lines()
            .any(|line| line.contains("player") && line.contains("companion"))
    );
    call(&c, "allow_companion", json!({"device":id,"on":false}))
        .await
        .unwrap();
    assert_eq!(
        send(action("player", "pause")).await.unwrap_err().code,
        ErrorCode::Denied
    );
    c.stop().await;
}

struct Player;
#[async_trait::async_trait]
impl Engine for Player {
    fn manifest(&self) -> Manifest {
        let mut spec = MethodSpec::local("seek");
        spec.allowed = vec![OriginKind::Companion];
        Manifest {
            id: "player".parse().unwrap(),
            version: "1.0.0".into(),
            methods: vec![spec],
            topics: vec![],
            module: None,
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<()> {
        Ok(())
    }
    async fn stop(&mut self) {}
    async fn handle(&mut self, r: Request, _: &Ctx) -> Outcome {
        assert!(matches!(r.origin, Origin::Companion));
        assert_eq!(r.params["seconds"], 12.345);
        Outcome::Ok(Value::Null)
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Node and installed integrations/companion dependencies"]
async fn node_companion_end_to_end() {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let root = tempfile::tempdir().unwrap();
    let c = Core::new(root.path().into()).unwrap();
    c.install(|| Server::new(true)).await.unwrap();
    c.install(|| Player).await.unwrap();
    let invite = call(&c, "pair_start", json!({})).await.unwrap();
    let script = r#"
 import { generateKeyPairSync } from 'node:crypto'
 import { connection,send,identity } from './client.js'
 const {privateKey}=generateKeyPairSync('ed25519')
 console.log(identity(privateKey).device_key)
 for await (const bytes of process.stdin) {
 const conn=connection(JSON.parse(bytes.toString()))
 await send(conn,privateKey,{engine:'player',method:'seek',params:{seconds:12.345}},new AbortController().signal)
 break
 }
 "#;
    let mut child = tokio::process::Command::from(amp_process::command(
        std::env::var_os("AMP_TEST_NODE").unwrap_or_else(|| "node".into()),
    ))
    .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../integrations/companion"))
    .args(["--input-type=module", "-e", script])
    .kill_on_drop(true)
    .stdout(Stdio::piped())
    .stdin(Stdio::piped())
    .spawn()
    .unwrap();
    let public = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    let paired = call(
        &c,
        "pair_finish",
        json!({"device_key":public,"code":invite["code"]}),
    )
    .await
    .unwrap();
    call(
        &c,
        "allow_companion",
        json!({"device":paired["device"],"on":true}),
    )
    .await
    .unwrap();
    let config = json!({"endpoint":format!("wss://{}/api",invite["address"].as_str().unwrap()),"certificate":invite["certificate"]});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(config.to_string().as_bytes())
        .await
        .unwrap();
    assert!(child.wait().await.unwrap().success());
    let log = std::fs::read_to_string(root.path().join("logs/core.log")).unwrap();
    assert!(
        log.lines()
            .any(|s| s.contains("companion") && s.contains("seek") && s.contains("ok"))
    );
    c.stop().await;
}

#[tokio::test]
async fn catalog_sync_uses_core_and_drops_local_paths() {
    let dir = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), dir.path().join("engines/server"));
    let p = sync_page(&ctx, parse(json!({"since":1})).unwrap())
        .await
        .unwrap();
    assert!(p.get("catalog").is_none());
    assert!(fake.calls.lock().unwrap().is_empty());
    fake.replies.lock().unwrap().insert("library.share_catalog".into(),Outcome::Ok(json!({
        "revision":"v1","total":102,"next_offset":101,"songs":[{"id":"track","title":"Tone","size":80,"path":"private-folder","art":"private-art"}]
    })));
    let page = sync_page(
        &ctx,
        parse(
            json!({"since":1,"catalog_offset":100,"catalog_revision":"v1","catalog_digest":"old"}),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(page["catalog"]["next_offset"], 101);
    assert_eq!(page["catalog"]["songs"][0]["title"], "Tone");
    assert!(!page.to_string().contains("private"));
    assert_eq!(page["catalog"]["revision"], "v1");
    assert_eq!(
        fake.calls.lock().unwrap()[0].params,
        json!({"offset":100,"revision":"v1","digest":"old"})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paired_lan_controls_require_target_consent_and_keep_dj_optional() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let host = Core::new(a.path().into()).unwrap();
    let client = Core::new(b.path().into()).unwrap();
    host.install(|| Server::new(true)).await.unwrap();
    client.install(|| Server::new(false)).await.unwrap();
    host.install(amp_remote::Remote::default).await.unwrap();
    host.install(amp_icq::Icq::default).await.unwrap();
    let invite = call(&host, "pair_start", json!({})).await.unwrap();
    let paired = call(&client, "connect", invite).await.unwrap();
    let password = format!("fixture-{}", rand::random::<u128>());
    let local = |method: &str, params: Value| {
        host.request(
            Request {
                id: 1,
                engine: "remote".parse().unwrap(),
                method: method.into(),
                params,
                origin: Origin::LocalUi,
            },
            Origin::LocalUi,
        )
    };
    let send = |engine: &str, method: &str, params: Value| {
        call(
            &client,
            "control",
            json!({"engine":engine,"method":method,"params":params,"password":password}),
        )
    };
    assert_eq!(
        send("player", "state", json!({})).await.unwrap_err().code,
        ErrorCode::Denied
    );
    ok(local("enable_control", json!({"password":password}))
        .await
        .outcome)
    .unwrap();
    assert_eq!(
        ok(local("apply_control", json!({})).await.outcome)
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(call(&client,"control",json!({"engine":"player","method":"state","params":{},"password":format!("invalid-{}",rand::random::<u128>())})).await.unwrap_err().code,ErrorCode::Denied);
    assert_eq!(
        send("core", "settings.get", json!({}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(
        send("dj", "state", json!({})).await.unwrap_err().code,
        ErrorCode::NotInstalled
    );
    struct Library;
    #[async_trait::async_trait]
    impl Engine for Library {
        fn manifest(&self) -> Manifest {
            Manifest {
                id: "library".parse().unwrap(),
                version: "1.0.0".into(),
                methods: vec![],
                topics: vec![],
                module: None,
                topic_permissions: Default::default(),
                depends_on: vec![],
            }
        }
        async fn start(&mut self, _: Ctx) -> Result<()> {
            Ok(())
        }
        async fn handle(&mut self, _: Request, _: &Ctx) -> Outcome {
            Outcome::Error(denied())
        }
        async fn stop(&mut self) {}
    }
    host.install(|| Library).await.unwrap();
    host.install(amp_player::Player::default).await.unwrap();
    assert_eq!(
        send("player", "state", json!({})).await.unwrap()["state"],
        "stopped"
    );
    assert!(send("player", "settings", json!({})).await.unwrap()["volume"].is_number());
    host.install(amp_dj::Dj::default).await.unwrap();
    send("dj", "set_crossfader", json!({"value":0.25}))
        .await
        .unwrap();
    assert_eq!(
        send("dj", "state", json!({})).await.unwrap()["crossfader"],
        0.25
    );
    assert_eq!(
        send("dj", "set_output", json!({})).await.unwrap_err().code,
        ErrorCode::Denied
    );
    ok(local("disable_control", json!({})).await.outcome).unwrap();
    assert_eq!(
        send("player", "state", json!({})).await.unwrap_err().code,
        ErrorCode::Denied
    );
    ok(local("enable_control", json!({"password":password}))
        .await
        .outcome)
    .unwrap();
    call(&host, "revoke", paired).await.unwrap();
    assert_eq!(
        send("player", "state", json!({})).await.unwrap_err().code,
        ErrorCode::Denied
    );
    for root in [&a, &b] {
        assert!(
            !std::fs::read_to_string(root.path().join("logs/core.log"))
                .unwrap()
                .contains(&password)
        );
    }
    client.stop().await;
    host.stop().await;
}

#[tokio::test]
async fn only_server_worker_may_retry_the_local_handshake() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = std::sync::Arc::new(FakeCore::default())
        .ctx("server".parse().unwrap(), dir.path().to_owned());
    let mut client = Server::new(false);
    client.handshake_ok = true;
    let renew = |caller: &str| Request {
        id: 1,
        engine: "server".parse().unwrap(),
        method: "renew_access".into(),
        params: json!({}),
        origin: Origin::Engine {
            engine: caller.parse().unwrap(),
        },
    };
    assert!(client.run(&ctx, renew("remote")).await.is_err());
    assert!(client.handshake_ok);
    // Only a dispatched renewal can observe that this peer is no longer available.
    assert!(client.run(&ctx, renew("server")).await.is_err());
    assert!(!client.handshake_ok);
}

#[tokio::test]
async fn catalog_source_follows_the_pin_and_rejects_stale_fetches() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = std::sync::Arc::new(FakeCore::default())
        .ctx("server".parse().unwrap(), dir.path().to_owned());
    let mut server = Server::new(false);
    server.peer = Some(Peer {
        address: "127.0.0.1:1".parse().unwrap(),
        certificate: "first".into(),
        device: "client".into(),
    });
    let request = |caller: &str, method: &str, params: Value| Request {
        id: 1,
        engine: "server".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::Engine {
            engine: caller.parse().unwrap(),
        },
    };
    let check = |caller| request(caller, "library_host", json!({}));
    assert_eq!(
        server.run(&ctx, check("library")).await.unwrap(),
        json!(false)
    );
    assert!(server.run(&ctx, check("remote")).await.is_err());
    assert_eq!(
        Server::new(true).run(&ctx, check("library")).await.unwrap(),
        json!(true)
    );
    let scope = || request("playlists", "dj_scope", json!({}));
    assert!(server.run(&ctx, scope()).await.is_err());
    let mut cfg = ctx.settings().get();
    cfg["dj_source"] = json!({"peer":dj_identity("first","client"),"owner":"one"});
    ctx.settings().set(cfg.clone()).unwrap();
    let owner = server.run(&ctx, scope()).await.unwrap();
    cfg["dj_source"]["owner"] = json!("two");
    ctx.settings().set(cfg).unwrap();
    assert_ne!(server.run(&ctx, scope()).await.unwrap(), owner);
    assert!(
        server
            .run(&ctx, request("remote", "dj_scope", json!({})))
            .await
            .is_err()
    );
    let source = || request("library", "catalog_source", json!({}));
    assert_eq!(
        server
            .run(&ctx, request("remote", "catalog_source", json!({})))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    let first = server.run(&ctx, source()).await.unwrap();
    assert_eq!(first.as_str().unwrap().len(), 64);
    let chunk = || json!({"source":first,"id":"fixture","offset":0});
    assert_eq!(
        server
            .run(&ctx, request("library", "stream_read", chunk()))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    server.peer.as_mut().unwrap().address.set_port(2);
    assert_eq!(first, server.run(&ctx, source()).await.unwrap());
    server.peer.as_mut().unwrap().certificate = "second".into();
    assert_ne!(first, server.run(&ctx, source()).await.unwrap());
    for method in ["analyze", "result"] {
        assert_eq!(
            server
                .run(
                    &ctx,
                    request(
                        "genius",
                        "genius_request",
                        json!({"source":first,"method":method,"params":{}})
                    )
                )
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    assert_eq!(
        server
            .run(&ctx, request("player", "stream_read", chunk()))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(
        server
            .run(
                &ctx,
                request("library", "fetch_catalog", json!({"source":first}))
            )
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
}

#[test]
fn mobile_vault_rejects_wrong_device_and_corrupt_secrets() {
    use sha2::{Digest, Sha256};
    let key = auth::device_key().unwrap();
    let id = format!("{:x}", Sha256::digest(key.verifying_key().as_bytes()));
    let encoded = STANDARD.encode(key.to_bytes());
    assert!(restore_device_key(&id, encoded.clone()).is_ok());
    assert!(restore_device_key("other", encoded).is_err());
    assert!(restore_device_key(&id, "invalid".into()).is_err());
}

#[tokio::test]
async fn routed_app_pairing_requires_opt_in_and_respects_revocation() {
    let profile = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
    let mut host = Server::new(true);
    host.auth = Some(auth::Auth::open(profile.path()).unwrap());
    let key = auth::device_key().unwrap();
    let addr = "172.30.217.8:18791".parse::<SocketAddr>().unwrap();
    let pair = json!({"method":"pair_lan","params":{"name":"Fixture","device_key":STANDARD.encode(key.verifying_key().to_bytes())}});
    ctx.settings().set(json!({"lan":true})).unwrap();
    assert!(host.incoming(&ctx, addr, &pair).await.is_err());
    assert_eq!(host.vpn_candidate.unwrap().1.to_string(), "172.30.217.8");
    assert!(ctx.settings().get()["trusted_vpn"].is_null());
    let cfg = json!({"lan":true,"trusted_vpn":"172.30.217.0/24"});
    assert!(discovery::trusted_vpn(&cfg, addr.ip()));
    assert!(!discovery::trusted_vpn(
        &cfg,
        "172.30.218.8".parse().unwrap()
    ));
    assert!(!discovery::trusted_vpn(&json!({}), addr.ip()));
    for (lan, code) in [(false, false), (true, true)] {
        ctx.settings()
            .set(json!({"lan":lan,"require_lan_code":code,"trusted_vpn":cfg["trusted_vpn"]}))
            .unwrap();
        assert!(host.incoming(&ctx, addr, &pair).await.is_err());
    }
    ctx.settings().set(cfg).unwrap();
    fake.replies
        .lock()
        .unwrap()
        .insert("icq.profile_dispatch".into(), Outcome::Ok(Value::Null));
    let response = host.incoming(&ctx, addr, &pair).await.unwrap();
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "profile_dispatch"
                && r.params["method"] == "restrict_pair"
                && r.params["device"] == response["device"])
    );
    let id = response["device"].as_str().unwrap();
    if !discovery::same_lan(addr.ip()) {
        let claim = auth::sign(&key, id, "admin_claim", json!({}), now());
        assert_eq!(
            host.incoming(&ctx, addr, &claim).await.unwrap_err().code,
            ErrorCode::Denied
        );
    }
    assert!(host.incoming(&ctx, addr, &pair).await.is_err());
    host.registry().unwrap().revoke(id).unwrap();
    assert!(host.incoming(&ctx, addr, &pair).await.is_err());
    assert!(
        host.incoming(&ctx, addr, &auth::sign(&key, id, "sync", json!({}), now()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn lan_pairing_shares_media_by_default_and_respects_local_overrides() {
    let profile = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
    ctx.settings()
        .set(json!({"remote":{"mode":"direct"}}))
        .unwrap();
    let mut host = Server::new(true);
    host.auth = Some(auth::Auth::open(profile.path()).unwrap());
    let key = auth::device_key().unwrap();
    let id = host
        .registry()
        .unwrap()
        .register(
            &STANDARD.encode(key.verifying_key().to_bytes()),
            Some("Fixture"),
            now(),
        )
        .unwrap();
    let addr = "127.0.0.1:18791".parse().unwrap();
    let packet = |method: &str, params: Value| auth::sign(&key, &id, method, params, now());
    let sync = || packet("sync", json!({"since":0,"catalog_offset":0}));
    let stream = || packet("stream", json!({"id":"song","offset":0}));
    let grant = |on: bool| Request {
        id: 1,
        engine: "server".parse().unwrap(),
        method: "set_controller_media".into(),
        params: json!({"device":id,"on":on}),
        origin: Origin::LocalUi,
    };
    let tone = amp_pcm::tone();
    fake.replies.lock().unwrap().extend([
        ("library.song".into(),Outcome::Ok(json!({"path":tone.path()}))),
        ("library.share_catalog".into(),Outcome::Ok(json!({"revision":"one","total":1,"songs":[{"id":"song","title":"Tone","size":16044}]}))),
        ("remote.apply_control".into(),Outcome::Ok(Value::Null)),
    ]);
    assert_eq!(host.registry().unwrap().devices()[0]["media_access"], true);
    host.incoming(&ctx, addr, &sync()).await.unwrap();
    host.auth = Some(auth::Auth::open(profile.path()).unwrap());
    host.incoming(&ctx, addr, &stream()).await.unwrap();
    host.run(&ctx, grant(false)).await.unwrap();
    host.auth = Some(auth::Auth::open(profile.path()).unwrap());
    assert_eq!(host.registry().unwrap().devices()[0]["media_access"], false);
    let has = || packet("has_songs", json!({"ids":["song"]}));
    assert_eq!(
        host.incoming(&ctx, addr, &has()).await.unwrap(),
        json!([false])
    );
    assert!(
        host.incoming(
            &ctx,
            addr,
            &packet("has_songs", json!({"ids":vec!["x";2001]}))
        )
        .await
        .is_err()
    );
    fake.replies
        .lock()
        .unwrap()
        .insert("library.has_songs".into(), Outcome::Ok(json!([true])));
    host.registry().unwrap().set_role(&id, "admin").unwrap();
    for denied_packet in [
        sync(),
        stream(),
        packet("set_controller_media", grant(true).params),
    ] {
        assert_eq!(
            host.incoming(&ctx, addr, &denied_packet)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    let mut untrusted = grant(true);
    untrusted.origin = Origin::Engine {
        engine: "remote".parse().unwrap(),
    };
    assert!(host.run(&ctx, untrusted).await.is_err());
    assert!(Server::new(false).run(&ctx, grant(true)).await.is_err());
    host.run(&ctx, grant(true)).await.unwrap();
    host.auth = Some(auth::Auth::open(profile.path()).unwrap());
    assert_eq!(host.registry().unwrap().devices()[0]["media_access"], true);
    assert_eq!(
        host.incoming(&ctx, addr, &has()).await.unwrap(),
        json!([true])
    );
    let reply = host.incoming(&ctx, addr, &sync()).await.unwrap();
    assert!(reply.get("remote").is_none());
    assert_eq!(reply["catalog"]["songs"][0]["title"], "Tone");
    let reply = host.incoming(&ctx, addr, &stream()).await.unwrap();
    assert_eq!(
        STANDARD.decode(reply["data"].as_str().unwrap()).unwrap(),
        std::fs::read(tone.path()).unwrap()
    );
    let remote = "203.0.113.2:1234".parse().unwrap();
    let old_key = auth::device_key().unwrap();
    let old_id = host
        .registry()
        .unwrap()
        .register(
            &STANDARD.encode(old_key.verifying_key().to_bytes()),
            Some("Away"),
            now() - 2 * 86400,
        )
        .unwrap();
    let old_sync = || {
        auth::sign(
            &old_key,
            &old_id,
            "sync",
            json!({"since":0,"catalog_offset":0}),
            now(),
        )
    };
    let vpn = [
        "10.89.37.11:1234",
        "172.26.13.9:1234",
        "192.168.119.222:1234",
    ]
    .into_iter()
    .map(|s| s.parse::<SocketAddr>().unwrap())
    .find(|a| !discovery::same_lan(a.ip()))
    .unwrap();
    ctx.settings()
        .set(json!({"away_days":1,"remote":{"mode":"direct"}}))
        .unwrap();
    assert!(host.incoming(&ctx, remote, &old_sync()).await.is_err());
    assert!(host.incoming(&ctx, vpn, &old_sync()).await.is_err());
    {
        let key = auth::device_key().unwrap();
        let id = host
            .registry()
            .unwrap()
            .register(
                &STANDARD.encode(key.verifying_key().to_bytes()),
                Some("Renew"),
                now() - 2 * 86400,
            )
            .unwrap();
        let packet = |method: &str, params: Value| auth::sign(&key, &id, method, params, now());
        let access = || packet("sync", json!({"since":0,"catalog_offset":0}));
        assert!(host.incoming(&ctx, remote, &access()).await.is_err());
        let start = packet("renew_start", json!({}));
        let challenge = host.incoming(&ctx, remote, &start).await.unwrap();
        assert!(host.incoming(&ctx, remote, &start).await.is_err());
        assert!(
            host.incoming(
                &ctx,
                remote,
                &packet("renew_finish", json!({"challenge":"incorrect"}))
            )
            .await
            .is_err()
        );
        assert!(
            host.incoming(&ctx, remote, &packet("renew_finish", challenge.clone()))
                .await
                .is_ok()
        );
        assert!(
            host.incoming(&ctx, remote, &packet("renew_finish", challenge))
                .await
                .is_err()
        );
        host.incoming(&ctx, remote, &access()).await.unwrap();
        host.registry().unwrap().revoke(&id).unwrap();
        assert!(
            host.incoming(&ctx, remote, &packet("renew_start", json!({})))
                .await
                .is_err()
        );
    }
    ctx.settings().set(json!({"away_days":1,"trusted_vpn":format!("{}/32",vpn.ip()),"remote":{"mode":"direct","address":"203.0.113.4:18791"}})).unwrap();
    host.incoming(&ctx, vpn, &old_sync()).await.unwrap();
    host.incoming(&ctx, remote, &old_sync()).await.unwrap();
    let page = host.incoming(&ctx, remote, &sync()).await.unwrap();
    assert_eq!(page["catalog"]["songs"][0]["title"], "Tone");
    assert!(page.get("remote").is_none());
    assert_eq!(page["direct_address"], "203.0.113.4:18791");
    let chunk = host.incoming(&ctx, remote, &stream()).await.unwrap();
    assert_eq!(chunk["data"], reply["data"]);
    for method in [
        "admin",
        "admin_claim",
        "admin_unlock",
        "control",
        "key_exchange",
        "command_next",
        "ui_session",
    ] {
        assert_eq!(
            host.incoming(&ctx, remote, &packet(method, json!({})))
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    ctx.settings()
        .set(json!({"remote":{"mode":"off"}}))
        .unwrap();
    assert!(host.incoming(&ctx, remote, &sync()).await.is_err());
    assert!(host.incoming(&ctx, remote, &stream()).await.is_err());
    assert_eq!(
        host.incoming(&ctx, addr, &sync())
            .await
            .unwrap()
            .get("direct_address"),
        Some(&Value::Null)
    );
    ctx.settings()
        .set(json!({"remote":{"mode":"direct"}}))
        .unwrap();
    assert!(
        host.incoming(&ctx, addr, &packet("has_song", json!({"id":"song"})))
            .await
            .is_err()
    );
    host.run(&ctx, grant(false)).await.unwrap();
    assert!(host.incoming(&ctx, remote, &sync()).await.is_err());
    assert!(host.incoming(&ctx, remote, &stream()).await.is_err());
    assert!(host.incoming(&ctx, addr, &stream()).await.is_err());
    assert!(host.incoming(&ctx, addr, &sync()).await.is_err());
    host.incoming(
        &ctx,
        addr,
        &packet(
            "control",
            json!({"engine":"player","method":"pause","params":{}}),
        ),
    )
    .await
    .unwrap();
    host.run(&ctx, grant(true)).await.unwrap();
    host.registry().unwrap().revoke(&id).unwrap();
    assert!(
        !host
            .registry()
            .unwrap()
            .controller_media(&id)
            .unwrap_or(false)
    );
    assert!(host.incoming(&ctx, remote, &stream()).await.is_err());
    assert!(host.run(&ctx, grant(true)).await.is_err());
    assert!(host.incoming(&ctx, addr, &stream()).await.is_err());
}

#[tokio::test]
async fn forget_clears_local_pairing_even_if_peer_is_offline() {
    for online in [false, true] {
        let profile = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx(
            "server".parse().unwrap(),
            profile.path().join("engines/server"),
        );
        let (handle, certificate, address) =
            transport::listen(ctx.clone(), "127.0.0.1:0".parse().unwrap())
                .await
                .unwrap();
        if !online {
            handle.abort();
        }
        fake.replies
            .lock()
            .unwrap()
            .insert("server.incoming".into(), Outcome::Ok(json!({})));
        let mut client = Server::new(false);
        client.peer = Some(Peer {
            address,
            certificate,
            device: "fixture".into(),
        });
        client.key = Some(auth::device_key().unwrap());
        client.sessions.insert("fixture".into());
        ctx.settings().set(json!({"peer":client.peer,"remote":{"mode":"direct"},"controller":true,"admin_set":true,"server_name":"Test","other":42})).unwrap();
        let reply = client
            .run(
                &ctx,
                Request {
                    id: 1,
                    engine: "server".parse().unwrap(),
                    method: "unpair".into(),
                    params: json!({}),
                    origin: Origin::LocalUi,
                },
            )
            .await
            .unwrap();
        assert_eq!(reply["revoked"], online);
        assert!(client.peer.is_none() && client.key.is_none() && client.sessions.is_empty());
        let saved = ctx.settings().get();
        assert_eq!(saved["other"], 42);
        for field in ["peer", "remote", "controller", "admin_set", "server_name"] {
            assert!(saved[field].is_null());
        }
        handle.abort();
    }
}

#[tokio::test]
async fn paired_status_refreshes_over_pinned_lan_and_caches() {
    let profile = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx(
        "server".parse().unwrap(),
        profile.path().join("engines/server"),
    );
    let (handle, certificate, address) =
        transport::listen(ctx.clone(), "127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
    let mut client = Server::new(false);
    client.peer = Some(Peer {
        address,
        certificate,
        device: "fixture".into(),
    });
    client.key = Some(auth::device_key().unwrap());
    let set = |value: bool| {
        fake.replies.lock().unwrap().insert(
            "server.incoming".into(),
            Outcome::Ok(json!({"admin_set":value})),
        );
    };
    set(false);
    assert_eq!(client.current_admin_set(&ctx).await, false);
    set(true);
    assert_eq!(client.current_admin_set(&ctx).await, false);
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    client.admin_status.as_mut().unwrap().0 -= std::time::Duration::from_secs(31);
    assert_eq!(client.current_admin_set(&ctx).await, true);
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    handle.abort();
}

#[tokio::test]
async fn signed_controller_and_admin_are_distinct_and_revocable() {
    let profile = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_path_buf());
    let mut host = Server::new(true);
    host.auth = Some(auth::Auth::open(profile.path()).unwrap());
    let key = auth::device_key().unwrap();
    let id = host
        .registry()
        .unwrap()
        .register(
            &STANDARD.encode(key.verifying_key().to_bytes()),
            Some("Test phone"),
            now(),
        )
        .unwrap();
    let addr = "127.0.0.1:18791".parse().unwrap();
    let packet = |m: &str, p: Value| auth::sign(&key, &id, m, p, now());
    fake.replies.lock().unwrap().extend([
        ("remote.apply_control".into(), Outcome::Ok(Value::Null)),
        ("core.settings.set".into(), Outcome::Ok(Value::Null)),
    ]);
    let settings = json!({"engine":"core","method":"settings.set","params":{"engine":"ui","value":{"theme":"light"}}});
    assert!(
        host.incoming(&ctx, addr, &packet("admin", settings.clone()))
            .await
            .is_err()
    );
    let control = json!({"engine":"player","method":"pause","params":{}});
    host.incoming(&ctx, addr, &packet("control", control.clone()))
        .await
        .unwrap();
    assert_eq!(fake.calls.lock().unwrap()[0].params["controller"], true);
    let password = json!({"password":format!("test-{}",rand::random::<u128>())});
    let status = || packet("admin_status", json!({}));
    assert!(
        host.incoming(&ctx, "203.0.113.7:18791".parse().unwrap(), &status())
            .await
            .is_err()
    );
    assert_eq!(
        host.incoming(&ctx, addr, &status()).await.unwrap(),
        json!({"admin_set":false,"admin":false})
    );
    host.incoming(&ctx, addr, &packet("admin_claim", password.clone()))
        .await
        .unwrap();
    assert!(
        host.incoming(&ctx, addr, &packet("admin_claim", password.clone()))
            .await
            .is_err()
    );
    assert_eq!(
        host.incoming(&ctx, addr, &status()).await.unwrap(),
        json!({"admin_set":true,"admin":true})
    );
    assert!(host.web_unlocked(&ctx, &id).await.unwrap());
    host.stop().await;
    let mut host = Server::new(true);
    host.auth = Some(auth::Auth::open(profile.path()).unwrap());
    assert_eq!(
        host.registry().unwrap().controller(&id).unwrap().as_deref(),
        Some("admin")
    );
    assert!(!host.web_unlocked(&ctx, &id).await.unwrap());
    assert_eq!(
        host.incoming(&ctx, addr, &status()).await.unwrap()["admin"],
        false
    );
    fake.replies
        .lock()
        .unwrap()
        .insert("icq.profile_dispatch".into(), Outcome::Ok(Value::Null));
    let wrong = json!({"password":format!("wrong-{}",rand::random::<u128>())});
    assert!(
        host.incoming(&ctx, addr, &packet("admin_unlock", wrong))
            .await
            .is_err()
    );
    assert!(
        !fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.params["method"] == "unlock_pair")
    );
    host.incoming(&ctx, addr, &packet("admin_unlock", password))
        .await
        .unwrap();
    assert!(host.web_unlocked(&ctx, &id).await.unwrap());
    host.incoming(&ctx, addr, &packet("admin", settings))
        .await
        .unwrap();
    host.incoming(&ctx, addr, &packet("unpair", json!({})))
        .await
        .unwrap();
    assert!(
        host.incoming(&ctx, addr, &packet("control", control))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn launcher_requires_local_server_and_preserves_valid_settings() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(dir.path().into()).unwrap();
    core.install(|| Server::new(true)).await.unwrap();
    let snapshot = call(&core, "launcher_status", json!({})).await.unwrap();
    assert_eq!(snapshot["port"], 18790);
    assert_eq!(
        snapshot["addresses"],
        json!([{"label":"On this PC","url":"http://127.0.0.1:18790/"}])
    );
    assert_eq!(snapshot["devices"], 0);
    assert_eq!(snapshot["require_lan_code"], false);
    assert_eq!(snapshot["trusted_vpn"], "");
    assert_eq!(snapshot["away_days"], 7);
    for days in [0, 3, 7, 10, 30, 365] {
        assert_eq!(
            call(&core, "set_launcher", json!({"away_days":days}))
                .await
                .unwrap()["away_days"],
            days
        );
    }
    for days in [366, 1000] {
        assert!(
            call(&core, "set_launcher", json!({"away_days":days}))
                .await
                .is_err()
        );
    }
    assert_eq!(
        call(&core, "set_launcher", json!({"away_days":21}))
            .await
            .unwrap()["away_days"],
        21
    );
    for cidr in [
        "0.0.0.0/0",
        "203.0.113.0/24",
        "192.168.0.0/15",
        "10.0.1.1/24",
        "10.0.0.0/33",
        "10.0.0.0",
        "::1/128",
    ] {
        assert!(
            call(&core, "set_launcher", json!({"trusted_vpn":cidr}))
                .await
                .is_err()
        );
    }
    for cidr in ["10.1.1.0/24", "172.16.1.2/32", ""] {
        assert_eq!(
            call(&core, "set_launcher", json!({"trusted_vpn":cidr}))
                .await
                .unwrap()["trusted_vpn"],
            cidr
        );
    }
    for on in [true, false] {
        let state = call(&core, "set_launcher", json!({"require_lan_code":on}))
            .await
            .unwrap();
        assert_eq!(state["require_lan_code"], on);
    }
    let renamed = call(&core, "set_launcher", json!({"name":"  Home  "}))
        .await
        .unwrap();
    assert_eq!(renamed["server_name"], "Home");
    for invalid in [
        json!({"port":80}),
        json!({"name":"   "}),
        json!({"name":"a".repeat(41)}),
        json!({"port":65536}),
        json!({"start_with_os":"false"}),
        json!({"lan":true}),
    ] {
        assert_eq!(
            call(&core, "set_launcher", invalid).await.unwrap_err().code,
            ErrorCode::BadParams
        );
    }
    let guest = Origin::Guest {
        session: "fixture".into(),
    };
    for method in ["launcher_status", "set_launcher", "genius_ratings"] {
        let reply = core
            .request(
                Request {
                    id: 11,
                    engine: "server".parse().unwrap(),
                    method: method.into(),
                    params: json!({}),
                    origin: guest.clone(),
                },
                guest.clone(),
            )
            .await;
        assert!(matches!(reply.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied));
    }
    assert_eq!(
        call(&core, "launcher_status", json!({})).await.unwrap()["port"],
        18790
    );
    core.stop().await;
}

#[tokio::test]
async fn android_lan_permission_waits_for_approval_and_fails_closed() {
    for reply in [None, Some("denied"), Some("ok")] {
        let err = request_lan_permission(move || reply.map(str::to_owned))
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Denied);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let pending = tokio::spawn(request_lan_permission(move || rx.recv().ok()));
    tokio::task::yield_now().await;
    assert!(!pending.is_finished());
    tx.send("granted".to_owned()).unwrap();
    pending.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paired_phone_uploads_temporary_analysis_input_only() {
    paired_music_transfer(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paired_phone_adds_server_music_and_reads_analysis() {
    paired_music_transfer(true).await;
}

async fn paired_music_transfer(permanent: bool) {
    use amp_genius::{Genius, Role};
    // Library coordination owns one profile per process. Isolate both peers
    // from each other and from the existing sync fixture in this test binary.
    let child = || {
        let mut command =
            tokio::process::Command::from(amp_process::command(std::env::current_exe().unwrap()));
        command.args([
            "--exact",
            if permanent {
                "tests::paired_phone_adds_server_music_and_reads_analysis"
            } else {
                "tests::paired_phone_uploads_temporary_analysis_input_only"
            },
            "--nocapture",
        ]);
        command
    };
    if std::env::var_os("AMP_TEST_ANALYSIS_HOST").is_none() {
        let status = child()
            .env("AMP_TEST_ANALYSIS_HOST", "1")
            .status()
            .await
            .unwrap();
        assert!(status.success());
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let core = Core::new(profile.path().into()).unwrap();
    let invite = std::env::var("AMP_TEST_ANALYSIS_INVITE");
    let server = invite.is_err();
    core.install(move || Server::new(server)).await.unwrap();
    core.install(amp_library::LibraryEngine::default)
        .await
        .unwrap();
    let Ok(invite) = invite else {
        core.install(amp_genius_quick::Quick::default)
            .await
            .unwrap();
        core.install(amp_genius_deep::Deep::default).await.unwrap();
        core.install(|| Genius::new(Role::Server)).await.unwrap();
        let invite = call(&core, "pair_start", json!({})).await.unwrap();
        let status = child()
            .env("AMP_TEST_ANALYSIS_INVITE", invite.to_string())
            .status()
            .await
            .unwrap();
        assert!(status.success());
        if permanent {
            let rows = call(&core, "uploads", json!({})).await.unwrap();
            assert_eq!(rows.as_array().unwrap().len(), 1);
            assert_eq!(
                rows[0]["device"],
                call(&core, "devices", json!({})).await.unwrap()[0]["id"]
            );
            assert_eq!(rows[0]["title"], "Fixture");
            assert!(rows[0].get("path").is_none());
            let path = request(&core, "library", "song", json!({"id":rows[0]["song_id"]}))
                .await
                .unwrap()["path"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(Path::new(&path).is_file());
            call(&core, "delete_upload", json!({"id":rows[0]["id"]}))
                .await
                .unwrap();
            assert!(!Path::new(&path).exists());
            assert_eq!(call(&core, "uploads", json!({})).await.unwrap(), json!([]));
        }
        assert_eq!(
            request(&core, "library", "stats", json!({})).await.unwrap()["songs"],
            0
        );
        if !permanent {
            let cache = profile.path().join("engines/genius/incoming");
            assert_eq!(std::fs::read_dir(cache).unwrap().count(), 0);
        }
        core.stop().await;
        return;
    };
    let phone = core;
    phone.install(|| Genius::new(Role::Phone)).await.unwrap();
    let audio = tempfile::tempdir().unwrap();
    let mut wav = std::fs::read(amp_pcm::tone().path()).unwrap();
    wav.truncate(44);
    // 16 bars at 120 BPM, with a downbeat accent. Requires multiple upload frames.
    for n in 0..(8000 * 32) {
        let i = (n % 4000) as f32;
        let accent = if n / 4000 % 4 == 0 { 25000. } else { 12000. };
        let x = accent * (1. - i / 250.).max(0.) * (0.08 * i).sin() + 3000. * (0.173 * i).sin();
        wav.extend((x as i16).to_le_bytes());
    }
    let bytes = wav.len() as u32;
    wav[4..8].copy_from_slice(&(bytes - 8).to_le_bytes());
    wav[40..44].copy_from_slice(&(bytes - 44).to_le_bytes());
    std::fs::write(audio.path().join("Fixture.wav"), wav).unwrap();
    let library = |m: &'static str, p: Value| request(&phone, "library", m, p);
    let genius = |m: &'static str, p: Value| request(&phone, "genius", m, p);
    library("add_folder", json!({"path":audio.path()}))
        .await
        .unwrap();
    let wait = || tokio::time::sleep(std::time::Duration::from_millis(100));
    let row = || library("songs", json!({"offset":0,"limit":1}));
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while library("scans", json!({})).await.unwrap() != json!([]) {
            wait().await;
        }
    })
    .await
    .unwrap();
    let id = row().await.unwrap()["songs"][0]["id"].clone();
    assert!(id.is_string());
    let analyze = || genius("analyze", json!({"ids":[id],"priority":"normal"}));
    let unpaired = analyze().await.unwrap_err();
    assert_eq!(unpaired.code, ErrorCode::NotFound);
    assert!(unpaired.message.starts_with("Pair with your AMP Verse PC"));
    call(&phone, "connect", serde_json::from_str(&invite).unwrap())
        .await
        .unwrap();
    if permanent {
        let receipt = call(&phone, "upload_song", json!({"id":id})).await.unwrap();
        assert_eq!(receipt["analysis_queued"], true);
        assert!(receipt.get("device").is_none());
        for method in ["uploads", "delete_upload"] {
            assert_eq!(
                call(&phone, method, json!({"id":receipt["id"]}))
                    .await
                    .unwrap_err()
                    .code,
                ErrorCode::Denied
            );
        }
        tokio::time::timeout(std::time::Duration::from_secs(100), async {
            loop {
                if let Ok(result) = genius("result", json!({"id":receipt["song_id"]})).await
                    && result["bpm"]["value"].is_number()
                {
                    break;
                }
                wait().await;
            }
        })
        .await
        .expect("server analysis did not reach the phone");
        assert!(audio.path().join("Fixture.wav").is_file());
        phone.stop().await;
        return;
    }
    for m in ["setup_status", "learning.status", "queue"] {
        genius(m, json!({})).await.unwrap();
    }
    let blocked = genius("setup", json!({})).await.unwrap_err();
    assert_eq!(blocked.code, ErrorCode::Denied);
    assert_eq!(
        blocked.message,
        "Unlock server administration to change Genius settings."
    );
    let mut events = phone.subscribe();
    assert_eq!(analyze().await.unwrap()["queued"], 1);
    let mut uploading = false;
    let mut running = false;
    tokio::time::timeout(std::time::Duration::from_secs(100), async {
        loop {
            // Progress can arrive during the row request. Drain it after observing the state.
            let state = row().await.unwrap()["songs"][0]["analysis"].clone();
            while let Ok(event) = events.try_recv() {
                if event.topic == "genius.progress" {
                    let state = &event.data["state"];
                    assert_ne!(state, "failed", "{}", event.data["message"]);
                    uploading |= state == "uploading";
                    running |= state == "running";
                }
            }
            if state == "done" {
                break;
            }
            assert_ne!(state, "failed");
            wait().await;
        }
    })
    .await
    .expect("phone row was never analysed");
    assert!(uploading && running);
    let fields = genius("result", json!({"id":id})).await.unwrap();
    assert!(fields["bpm"]["value"].is_number());
    phone.stop().await;
}

#[tokio::test]
async fn desktop_key_sharing_requires_owner_grant_and_unlocked_offers() {
    let dir = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), dir.path().to_owned());
    let mut host = Server::new(true);
    host.auth = Some(auth::Auth::open(dir.path()).unwrap());
    let key = auth::device_key().unwrap();
    let id = host
        .registry()
        .unwrap()
        .register(
            &STANDARD.encode(key.verifying_key().to_bytes()),
            Some("Lab PC"),
            now(),
        )
        .unwrap();
    let ip = "127.0.0.1:18791".parse().unwrap();
    let packet =
        |m: &str, desktop: bool| auth::sign(&key, &id, m, json!({"desktop":desktop}), now());
    fake.replies.lock().unwrap().insert(
        "genius.key_exchange".into(),
        Outcome::Ok(json!({"has_acoustid_key":true})),
    );
    let grant = |on: bool| Request {
        id: 1,
        engine: "server".parse().unwrap(),
        method: "set_desktop_keys".into(),
        params: json!({"device":id,"on":on}),
        origin: Origin::LocalUi,
    };
    assert!(host.run(&ctx, grant(true)).await.is_err());
    assert!(
        host.incoming(&ctx, ip, &packet("key_status", false))
            .await
            .is_err()
    );
    assert_eq!(
        host.incoming(&ctx, ip, &packet("key_status", true))
            .await
            .unwrap()["granted"],
        false
    );
    assert!(
        host.incoming(&ctx, ip, &packet("shared_keys", true))
            .await
            .is_err()
    );
    host.run(&ctx, grant(true)).await.unwrap();
    assert!(
        host.incoming(&ctx, ip, &packet("shared_keys", false))
            .await
            .is_err()
    );
    host.incoming(&ctx, ip, &packet("shared_keys", true))
        .await
        .unwrap();
    host.registry().unwrap().set_role(&id, "admin").unwrap();
    assert!(
        host.incoming(&ctx, ip, &packet("offer_key", true))
            .await
            .is_err()
    );
    host.sessions.insert(id.clone());
    host.incoming(&ctx, ip, &packet("offer_key", true))
        .await
        .unwrap();
    assert!(
        host.incoming(
            &ctx,
            "203.0.113.1:18791".parse().unwrap(),
            &packet("shared_keys", true)
        )
        .await
        .is_err()
    );
    host.run(&ctx, grant(false)).await.unwrap();
    assert!(
        host.incoming(&ctx, ip, &packet("shared_keys", true))
            .await
            .is_err()
    );
    assert!(
        host.incoming(&ctx, ip, &packet("offer_key", true))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn short_links_reject_public_and_loopback_addresses() {
    let d = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), d.path().join("client"));
    let mut client = Server::new(false);
    for link in [
        "ampverse://203.0.113.1:18791",
        "ampverse://127.0.0.1:18791",
        "ampverse://[::ffff:127.0.0.1]:18791",
    ] {
        assert_eq!(
            client
                .connect(&ctx, json!({"link":link}), false)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    assert!(client.peer.is_none());
}

#[tokio::test]
async fn vpn_manual_link_rejects_wrong_pin_before_disclosing_code_and_pairs_once() {
    let d = tempfile::tempdir().unwrap();
    let core = Core::new(d.path().into()).unwrap();
    core.install(amp_remote::Remote::default).await.unwrap();
    core.install(amp_icq::Icq::default).await.unwrap();
    core.install(|| Server::new(true)).await.unwrap();
    let invite = call(&core, "pair_start", json!({"controller":true}))
        .await
        .unwrap();
    let link = invite["link"].as_str().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), d.path().join("client"));
    let mut client = Server::new(false);
    let mut bad_pin =
        json!({"address":invite["address"],"fingerprint":"0".repeat(64),"code":invite["code"]});
    for _ in 0..6 {
        assert_eq!(
            client
                .connect(&ctx, bad_pin.clone(), false)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    assert!(client.peer.is_none());
    bad_pin["fingerprint"] = invite["fingerprint"].clone();
    let answer = client
        .connect(&ctx, json!({"link":link}), false)
        .await
        .unwrap();
    assert_eq!(ctx.settings().get()["controller"], true);
    assert_eq!(
        client.peer.as_ref().unwrap().certificate,
        invite["certificate"]
    );
    let rows = call(&core, "devices", json!({})).await.unwrap();
    assert_eq!(rows[0]["id"], answer["device"]);
    assert_eq!(rows[0]["role"], "control");
    let profiles = request(&core, "icq", "profiles", json!({})).await.unwrap();
    assert_eq!(profiles[0]["child"], true);
    assert_eq!(profiles[0]["devices"][0]["id"], answer["device"]);
    assert!(
        Server::new(false)
            .connect(&ctx, bad_pin, false)
            .await
            .is_err()
    );
    core.stop().await;
}

#[tokio::test]
async fn vpn_private_controller_can_sync_stream_and_control_without_admin() {
    let d = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), d.path().to_owned());
    let mut host = Server::new(true);
    host.auth = Some(auth::Auth::open(d.path()).unwrap());
    let key = auth::device_key().unwrap();
    let public = STANDARD.encode(key.verifying_key().to_bytes());
    ctx.settings()
        .set(json!({"trusted_vpn":"10.201.49.0/24"}))
        .unwrap();
    let addr = "10.201.49.77:39001".parse().unwrap();
    let pair = |code: String| json!({"method":"pair_controller","params":{"device_key":public,"name":"Fixture","code":code}});
    let partner = host.registry().unwrap().pair_start(now()).unwrap();
    assert!(host.incoming(&ctx, addr, &pair(partner)).await.is_err());
    let invite = host.registry().unwrap().issue(now(), true).unwrap();
    let packet = pair(invite);
    assert!(
        host.incoming(&ctx, "192.0.2.1:39001".parse().unwrap(), &packet)
            .await
            .is_err()
    );
    fake.replies
        .lock()
        .unwrap()
        .insert("icq.profile_dispatch".into(), Outcome::Ok(Value::Null));
    let paired = host.incoming(&ctx, addr, &packet).await.unwrap();
    let id = paired["device"].as_str().unwrap();
    let signed = |method: &str, p: Value| auth::sign(&key, id, method, p, now());
    let tone = amp_pcm::tone();
    fake.replies.lock().unwrap().extend([
        ("library.song".into(),Outcome::Ok(json!({"path":tone.path()}))),
        ("library.share_catalog".into(),Outcome::Ok(json!({"revision":"one","total":1,"songs":[{"id":"song","title":"Tone","size":16044}]}))),
        ("remote.apply_control".into(),Outcome::Ok(Value::Null)),
    ]);
    let result = host
        .incoming(
            &ctx,
            addr,
            &signed("sync", json!({"since":0,"catalog_offset":0})),
        )
        .await
        .unwrap();
    assert_eq!(result["catalog"]["total"], 1);
    assert!(result.get("remote").is_none());
    host.incoming(
        &ctx,
        addr,
        &signed("stream", json!({"id":"song","offset":0})),
    )
    .await
    .unwrap();
    host.incoming(
        &ctx,
        addr,
        &signed(
            "control",
            json!({"engine":"player","method":"pause","params":{}}),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        fake.calls.lock().unwrap().last().unwrap().params["controller"],
        true
    );
    assert!(
        host.incoming(&ctx, addr, &signed("admin", json!({})))
            .await
            .is_err()
    );
}

#[test]
fn vpn_link_requires_private_socket_full_pin_and_eight_digits() {
    let valid = format!(
        "ampverse://192.168.7.22:18791?fp={}&code=00112233",
        "b".repeat(64)
    );
    let (addr, _, code) =
        manual_pair::parse_manual(&json!({"link":valid,"address":"10.1.2.3:18791"})).unwrap();
    assert_eq!(addr.ip().to_string(), "10.1.2.3");
    assert_eq!(code, "00112233");
    for link in [
        valid.replace("192.168.7.22", "192.0.2.1"),
        valid.replace("00112233", "1234"),
        valid.replace("?fp=", "?fp=x"),
        valid.replace(":18791", ":0"),
        format!("{valid}&code=11111111"),
    ] {
        assert!(manual_pair::parse_manual(&json!({"link":link})).is_err());
    }
}

#[tokio::test]
async fn internet_route_never_grants_lan_or_admin_access() {
    let dir = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), dir.path().to_owned());
    let mut server = Server::new(true);
    let sync = json!({"method":"sync"});
    assert_eq!(
        server
            .incoming(&ctx, IROH_PEER, &sync)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    ctx.settings()
        .set(json!({"remote":{"mode":"iroh"},"lan":true}))
        .unwrap();
    for method in [
        "pair_lan",
        "pair_controller",
        "pair_finish",
        "admin",
        "admin_unlock",
        "ui_session",
        "control",
        "companion",
        "playlist_backup",
        "music_chunk",
        "profile_call",
    ] {
        let packet = json!({"method":method,"params":{"method":"profile_link"}});
        assert!(!away_method(&packet));
        assert_eq!(
            server
                .incoming(&ctx, IROH_PEER, &packet)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
    assert!(away_method(&sync));
    assert!(away_method(
        &json!({"method":"profile_call","params":{"method":"profile_rename"}})
    ));
    assert!(away_method(
        &json!({"method":"profile_call","params":{"method":"share_items"}})
    ));
    assert!(!lan(IROH_PEER.ip()));
}

#[tokio::test]
async fn catalog_attach_retries_startup_and_cancels_stale_generation() {
    let temp = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), temp.path().into());
    let mut server = Server::new(false);
    let attaches = || {
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == "attach_catalog")
            .count()
    };
    server.attach_catalog(&ctx, false);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while attaches() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    fake.replies.lock().unwrap().insert(
        "library.attach_catalog".into(),
        Outcome::error(ErrorCode::Denied, "Denied."),
    );
    let count = attaches();
    server.attach_catalog(&ctx, false);
    tokio::time::sleep(std::time::Duration::from_millis(750)).await;
    assert_eq!(attaches(), count + 1);
}

#[tokio::test]
async fn bookshelf_paired_listing_on_host_means_no_remote_shelf() {
    let dir = tempfile::tempdir().unwrap();
    let fake = std::sync::Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), dir.path().to_owned());
    let req = |addon: &str, op: &str| Request {
        id: 1,
        engine: "server".parse().unwrap(),
        method: "bookshelf".into(),
        origin: Origin::Addon {
            id: addon.parse().unwrap(),
        },
        params: json!({"op":op}),
    };
    for mut server in [Server::new(true), Server::new(false)] {
        assert_eq!(
            server.run(&ctx, req("bookshelf", "list")).await.unwrap(),
            Value::Null
        );
        for r in [req("bookshelf", "read"), req("other", "list")] {
            assert_eq!(
                server.run(&ctx, r).await.unwrap_err().code,
                ErrorCode::Denied
            );
        }
    }
    assert!(fake.calls.lock().unwrap().is_empty());
}
