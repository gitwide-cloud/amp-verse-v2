use super::*;
use std::sync::Arc;
#[tokio::test]
async fn switches_and_approval() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("remote".parse().unwrap(), dir.path().into());
    let mut remote = Remote::default();
    let req = |m: &str, p: Value| Request {
        engine: "remote".parse().unwrap(),
        origin: Origin::LocalUi,
        id: 1,
        method: m.into(),
        params: p,
    };
    let link = remote
        .run(
            req("session_start", json!({"switches":{"request":false}})),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(
        remote
            .run(req("session_link", json!({})), &ctx)
            .await
            .unwrap(),
        link
    );
    let url = link["qr"].as_str().unwrap().to_owned();
    let svg = tokio::task::spawn_blocking(move || {
        ureq::get(url)
            .call()
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(svg.contains("<svg"));
    let discord = |cmd: &str| Request {
        origin: Origin::Engine {
            engine: "discord".parse().unwrap(),
        },
        ..req(
            "discord_command",
            json!({"guest":"a","command":cmd,"item":"song"}),
        )
    };
    for cmd in ["request", "playlists", "switch", "next", "playnow", "skip"] {
        assert!(remote.run(discord(cmd), &ctx).await.is_err());
    }
    assert!(core.calls.lock().unwrap().is_empty());
    remote
        .run(
            req("session_set", json!({"switches":{"approve_first":true}})),
            &ctx,
        )
        .await
        .unwrap();
    core.replies
        .lock()
        .unwrap()
        .insert("dj.ai.requests".into(), Outcome::Ok(json!([])));
    let pending = remote.run(discord("request"), &ctx).await.unwrap();
    core.replies
        .lock()
        .unwrap()
        .insert("dj.ai.add_request".into(), Outcome::Ok(Value::Null));
    remote
        .run(req("approve", json!({"id":pending["pending"]})), &ctx)
        .await
        .unwrap();
    assert_eq!(core.calls.lock().unwrap().len(), 3);
    core.replies.lock().unwrap().insert(
        "dj.ai.requests".into(),
        Outcome::Ok(json!([{"from":"a"},{"from":"a"},{"from":"a"}])),
    );
    assert!(remote.run(discord("request"), &ctx).await.is_err());
    core.replies.lock().unwrap().insert(
        "library.songs".into(),
        Outcome::Ok(json!({"songs":[{"id":"1","title":"title","path":"private"}]})),
    );
    let page = remote.run(discord("search"), &ctx).await.unwrap();
    assert!(page["songs"][0].get("path").is_none());
    assert_eq!(
        remote.run(req("guests", json!({})), &ctx).await.unwrap()["guests"],
        json!(["a"])
    );
    remote
        .run(req("block", json!({"guest":"a"})), &ctx)
        .await
        .unwrap();
    assert!(remote.run(discord("request"), &ctx).await.is_err());
    remote
        .run(req("session_stop", json!({})), &ctx)
        .await
        .unwrap();
    assert!(
        remote
            .run(req("session_link", json!({})), &ctx)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn lan_control_defaults_off_and_disables_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = Arc::new(FakeCore::default()).ctx("remote".parse().unwrap(), dir.path().into());
    let mut remote = Remote::default();
    let ip = "127.0.0.1".parse().unwrap();
    let password = format!("fixture-{}", rand::random::<u128>());
    let req = |m: &str, p: Value| Request {
        engine: "remote".parse().unwrap(),
        origin: Origin::LocalUi,
        id: 1,
        method: m.into(),
        params: p,
    };
    assert!(remote.authenticate(&ctx, ip, &password).is_err());
    remote
        .run(req("enable_control", json!({"password":password})), &ctx)
        .await
        .unwrap();
    assert!(
        remote
            .authenticate(&ctx, "203.0.113.4".parse().unwrap(), &password)
            .is_err()
    );
    remote.authenticate(&ctx, ip, &password).unwrap();
    assert!(
        !std::fs::read_to_string(dir.path().join("remote.phc"))
            .unwrap()
            .contains(&password)
    );
    remote
        .run(req("disable_control", json!({})), &ctx)
        .await
        .unwrap();
    assert!(remote.authenticate(&ctx, ip, &password).is_err());
}
