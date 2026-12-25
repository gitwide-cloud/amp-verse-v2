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
    assert_eq!(
        remote
            .run(req("session_status", json!({})), &ctx)
            .await
            .unwrap()["running"],
        false
    );
    let link = remote
        .run(
            req("session_start", json!({"switches":{"request":false}})),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(link["local_only"], true);
    let status = remote
        .run(req("session_status", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(status["link"], link);
    assert_eq!(status["switches"]["request"], false);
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
    core.replies
        .lock()
        .unwrap()
        .insert("library.song".into(), Outcome::Ok(json!({"id":"song"})));
    let pending = remote.run(discord("request"), &ctx).await.unwrap();
    core.replies
        .lock()
        .unwrap()
        .insert("dj.ai.add_request".into(), Outcome::Ok(Value::Null));
    remote
        .run(req("approve", json!({"id":pending["pending"]})), &ctx)
        .await
        .unwrap();
    assert_eq!(core.calls.lock().unwrap().len(), 5);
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
    let status = remote
        .run(req("control_status", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(status["on"], true);
    assert!(status["last_connection"].is_number());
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
    assert_eq!(
        remote
            .run(req("control_status", json!({})), &ctx)
            .await
            .unwrap()["on"],
        false
    );
}

#[tokio::test]
async fn standalone_queue_keeps_limits_and_retries_failed_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("remote".parse().unwrap(), dir.path().into());
    let mut remote = Remote::default();
    let local = |m: &str, p: Value| Request {
        engine: "remote".parse().unwrap(),
        origin: Origin::LocalUi,
        id: 1,
        method: m.into(),
        params: p,
    };
    let guest = |cmd: &str, item: &str| Request {
        origin: Origin::Engine {
            engine: "discord".parse().unwrap(),
        },
        ..local(
            "discord_command",
            json!({"guest":"sam","command":cmd,"item":item}),
        )
    };
    remote
        .run(
            local("session_start", json!({"switches":{"approve_first":true}})),
            &ctx,
        )
        .await
        .unwrap();
    core.replies
        .lock()
        .unwrap()
        .insert("library.song".into(), Outcome::Ok(json!({"id":"tone"})));
    let mut ids = vec![];
    for i in 0..3 {
        let mut request = guest("request", "tone");
        if i == 2 {
            request.origin = Origin::Engine {
                engine: "remote".parse().unwrap(),
            };
            request.method = "guest_command".into();
            request.params["session"] = json!(remote.session.as_ref().unwrap().web.id);
        }
        let pending = remote.run(request, &ctx).await.unwrap();
        let reply = remote
            .run(local("approve", json!({"id":pending["pending"]})), &ctx)
            .await
            .unwrap();
        ids.push(reply["request"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        remote
            .run(guest("request", "tone"), &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    assert!(remote.run(guest("playnow", &ids[0]), &ctx).await.is_err());
    let play = || local("play_now", json!({"request":ids[0]}));
    assert!(remote.run(play(), &ctx).await.is_err());
    core.replies
        .lock()
        .unwrap()
        .insert("player.play".into(), Outcome::Ok(Value::Null));
    remote.run(play(), &ctx).await.unwrap();
    assert!(remote.run(play(), &ctx).await.is_err());
    let view = remote.run(local("guests", json!({})), &ctx).await.unwrap();
    let event = core.events.lock().unwrap().last().cloned().unwrap();
    assert_eq!(event.topic, "remote.guests");
    assert_eq!(event.data, view);
    assert_eq!(view["waiting"].as_array().unwrap().len(), 2);
    assert_eq!(view["waiting"][0]["via"], "discord");
    assert_eq!(view["waiting"][1]["via"], "qr");
    assert!(view["waiting"][0]["at"].as_u64().unwrap() > 0);
    remote
        .run(local("block", json!({"guest":"sam"})), &ctx)
        .await
        .unwrap();
    assert_eq!(
        remote.run(local("guests", json!({})), &ctx).await.unwrap()["waiting"],
        json!([])
    );
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.method != "add_request")
    );
}

#[tokio::test]
async fn server_reads_only_public_song_fields_and_player_settings() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("remote".parse().unwrap(), dir.path().into());
    let mut remote = Remote::default();
    let password = dir.path().display().to_string();
    access::Guard::set(dir.path(), &password).unwrap();
    let request = |engine: &str, method: &str, pass: &str| Request {
        engine: "remote".parse().unwrap(),
        origin: Origin::Engine {
            engine: "server".parse().unwrap(),
        },
        id: 1,
        method: "apply_control".into(),
        params: json!({"ip":"192.168.1.5","command":{"engine":engine,"method":method,"password":pass,"params":{"id":"tone"}}}),
    };
    core.replies.lock().unwrap().extend([
        ("library.song".into(),Outcome::Ok(json!({"title":"Tone","tags":{"artist":"Synth","comment":"private"},"path":"private.wav"}))),
        ("library.artwork".into(),Outcome::Ok(json!("private.png"))),
        ("player.settings".into(),Outcome::Ok(json!({"volume":0.4}))),
    ]);
    assert!(
        remote
            .run(request("library", "song", ""), &ctx)
            .await
            .is_err()
    );
    assert!(
        remote
            .run(request("library", "set_tags", &password), &ctx)
            .await
            .is_err()
    );
    assert_eq!(
        remote
            .run(request("library", "song", &password), &ctx)
            .await
            .unwrap(),
        json!({"title":"Tone","artist":"Synth","art":null})
    );
    assert_eq!(
        remote
            .run(request("player", "settings", &password), &ctx)
            .await
            .unwrap(),
        json!({"volume":0.4})
    );
}
