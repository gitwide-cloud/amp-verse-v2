use super::*;
#[tokio::test]
async fn stem_switch_uses_core_for_current_song_and_preserves_transport() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().join("player"));
    let wav = decode::tone();
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":wav.path()})),
    );
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    let spec = player
        .manifest()
        .methods
        .into_iter()
        .find(|s| s.name == "set_stem")
        .unwrap();
    assert_eq!(spec.allowed, vec![OriginKind::LocalUi]);
    assert!(parse::<SetStem>(json!({"part":"vocals","path":wav.path()})).is_err());
    call(&mut player, &ctx, "set_output", json!({"device_id":"null"})).await;
    call(&mut player, &ctx, "play", json!({"song":"one"})).await;
    call(&mut player, &ctx, "pause", json!({})).await;
    call(&mut player, &ctx, "seek", json!({"seconds":0.3})).await;
    assert_eq!(core.calls.lock().unwrap().len(), 1);
    for part in ["vocals", "instrumental", "original"] {
        call(&mut player, &ctx, "set_stem", json!({"part":part})).await;
        let state = call(&mut player, &ctx, "state", json!({})).await;
        assert_eq!(state["state"], "paused");
        assert_eq!(state["part"], part);
        assert_eq!(state["song"], "one");
        assert_eq!(
            call(&mut player, &ctx, "position", json!({})).await["seconds"],
            0.3
        );
        assert_eq!(core.calls.lock().unwrap().len(), 1);
        assert!(!dir.path().join("stems").exists());
    }
    player.stop().await;
}
#[tokio::test]
async fn downloaded_episode_requires_podcasts_and_streams_to_null() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("podcasts/downloads");
    std::fs::create_dir_all(&root).unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().join("player"));
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    call(&mut player, &ctx, "set_output", json!({"device_id":"null"})).await;
    let episode = "a".repeat(64);
    let file = decode::tone();
    let path = root.join(format!("{episode}.wav"));
    std::fs::copy(file.path(), &path).unwrap();
    let request = |origin, source: &std::path::Path| Request {
        id: 1,
        engine: "player".parse().unwrap(),
        method: "play_episode".into(),
        params: json!({"episode":episode,"path":source,"seconds":0.}),
        origin,
    };
    let origin = |name: &str| Origin::Engine {
        engine: name.parse().unwrap(),
    };
    for caller in [Origin::LocalUi, origin("library")] {
        assert!(matches!(
            player.handle(request(caller, &path), &ctx).await,
            Outcome::Error(ApiError {
                code: ErrorCode::Denied,
                ..
            })
        ));
    }
    assert!(matches!(
        player
            .handle(request(origin("podcasts"), file.path()), &ctx)
            .await,
        Outcome::Error(_)
    ));
    assert!(matches!(
        player
            .handle(request(origin("podcasts"), &path), &ctx)
            .await,
        Outcome::Ok(_)
    ));
    call(&mut player, &ctx, "pause", json!({})).await;
    call(&mut player, &ctx, "seek", json!({"seconds":0.3})).await;
    assert_eq!(
        call(&mut player, &ctx, "position", json!({})).await["seconds"],
        0.3
    );
    call(&mut player, &ctx, "play", json!({})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        call(&mut player, &ctx, "position", json!({})).await["seconds"]
            .as_f64()
            .unwrap()
            > 0.3
    );
    player.stop().await;
}
async fn call(p: &mut Player, c: &Ctx, method: &str, params: Value) -> Value {
    let r = Request {
        id: 1,
        engine: "player".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match p.handle(r, c).await {
        Outcome::Ok(v) => v,
        Outcome::Error(e) => panic!("{method}: {e:?}"),
    }
}
#[tokio::test]
async fn transport_uses_core_and_null_device() {
    let file = decode::tone();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx(
        "player".parse().unwrap(),
        file.path().parent().unwrap().into(),
    );
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":file.path()})),
    );
    let mut p = Player::default();
    p.start(ctx.clone()).await.unwrap();
    call(&mut p, &ctx, "set_output", json!({"device_id":"null"})).await;
    call(
        &mut p,
        &ctx,
        "set_loudness",
        json!({"on":true,"target_lufs":-14.}),
    )
    .await;
    call(&mut p, &ctx, "set_volume", json!({"volume":0.8})).await;
    call(&mut p, &ctx, "set_crossfade", json!({"seconds":0.})).await;
    call(
        &mut p,
        &ctx,
        "set_queue",
        json!({"ids":["first","second"],"start":0}),
    )
    .await;
    call(
        &mut p,
        &ctx,
        "enqueue",
        json!({"ids":["extra"],"position":"next"}),
    )
    .await;
    call(&mut p, &ctx, "move", json!({"from":1,"to":2})).await;
    assert_eq!(
        call(&mut p, &ctx, "queue", json!({})).await["ids"],
        json!(["first", "second", "extra"])
    );
    call(&mut p, &ctx, "remove", json!({"queue_index":2})).await;
    call(&mut p, &ctx, "play", json!({})).await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    call(&mut p, &ctx, "pause", json!({})).await;
    assert!(
        call(&mut p, &ctx, "position", json!({})).await["seconds"]
            .as_f64()
            .unwrap()
            > 0.
    );
    call(&mut p, &ctx, "seek", json!({"seconds":0.6})).await;
    let position = call(&mut p, &ctx, "position", json!({})).await;
    assert!((position["seconds"].as_f64().unwrap() - 0.6).abs() < 0.02);
    call(&mut p, &ctx, "next", json!({})).await;
    assert_eq!(
        call(&mut p, &ctx, "state", json!({})).await["song"],
        "second"
    );
    call(&mut p, &ctx, "previous", json!({})).await;
    call(&mut p, &ctx, "stop", json!({})).await;
    assert_eq!(
        call(&mut p, &ctx, "state", json!({})).await["state"],
        "stopped"
    );
    assert_eq!(
        call(&mut p, &ctx, "settings", json!({})).await["target_lufs"],
        -14.
    );
    assert_eq!(core.calls.lock().unwrap()[0].params, json!({"id":"first"}));
    for topic in ["player.position", "player.queue", "player.state"] {
        assert!(core.events.lock().unwrap().iter().any(|a| a.topic == topic))
    }
    p.stop().await;
}
#[test]
fn four_seconds_of_audible_overlap() {
    let tone = |channel: usize| Clip {
        samples: (0..RATE * 6)
            .flat_map(|i| {
                let mut pair = [0.; 2];
                pair[channel] =
                    (std::f32::consts::TAU * 440. * i as f32 / RATE as f32).sin() * 0.25;
                pair
            })
            .collect(),
        lufs: None,
    };
    let mut m = Mixer {
        ids: vec!["a".into(), "b".into()],
        status: Status::Playing,
        current: Some(tone(0)),
        next: Some(tone(1)),
        settings: Settings {
            crossfade: 4.,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut block = [0f32; 960];
    let mut mixed = 0;
    for _ in 0..800 {
        m.render(&mut block);
        if (0..2).all(|ch| {
            block
                .as_chunks::<2>()
                .0
                .iter()
                .any(|p| p[ch].abs() > 0.0001)
        }) {
            mixed += 10
        }
    }
    assert!((3950..=4050).contains(&mixed), "overlap {mixed} ms");
    assert_eq!(m.index, 1);
}

#[tokio::test]
async fn remote_play_now_preserves_the_existing_queue() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
    let wav = decode::tone();
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":wav.path()})),
    );
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    call(&mut player, &ctx, "set_output", json!({"device_id":"null"})).await;
    call(
        &mut player,
        &ctx,
        "set_queue",
        json!({"ids":["one","two"],"start":0}),
    )
    .await;
    let req = |engine: &str, method: &str| Request {
        engine: "player".parse().unwrap(),
        origin: Origin::Engine {
            engine: engine.parse().unwrap(),
        },
        id: 1,
        method: method.into(),
        params: json!({"song":"guest"}),
    };
    player.run(req("remote", "play"), &ctx).await.unwrap();
    assert_eq!(player.mixer.lock().unwrap().ids, ["one", "guest", "two"]);
    assert_eq!(
        player
            .run(req("demo", "next"), &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    player.run(req("remote", "next"), &ctx).await.unwrap();
    assert_eq!(player.mixer.lock().unwrap().index, 2);
    player.stop().await;
}

#[test]
fn seeded_order_preserves_duplicates_and_restores_current_occurrence() {
    use rand::{SeedableRng, rngs::StdRng};
    let mut rng = StdRng::seed_from_u64(130);
    let ids: Vec<String> = ["one", "two", "three", "four", "five"]
        .map(String::from)
        .into();
    let mut m = Mixer {
        ids: ids.clone(),
        ..Default::default()
    };
    m.settings.shuffle = true;
    m.reorder(true, &mut rng);
    assert_ne!(m.ids, ids);
    let mut order = m.original.clone();
    order.sort();
    assert_eq!(order, [0, 1, 2, 3, 4]);
    m.index = 2;
    let current = m.ids[m.index].clone();
    m.settings.shuffle = false;
    m.reorder(false, &mut rng);
    assert_eq!(m.ids, ids);
    assert_eq!(m.ids[m.index], current);
    m.ids = vec!["a".into(), "b".into(), "a".into(), "c".into()];
    m.index = 1;
    m.settings.shuffle = true;
    m.reorder(false, &mut rng);
    assert_eq!(&m.ids[..2], ["a", "b"]);
    m.index = m.original.iter().position(|i| *i == 2).unwrap();
    m.settings.shuffle = false;
    m.reorder(false, &mut rng);
    assert_eq!(m.index, 2);
    assert_eq!(m.ids, ["a", "b", "a", "c"]);
}
#[test]
fn automatic_repeat_wraps_and_loops_in_audio_callback() {
    let tone = || Clip {
        samples: vec![0.1; 32],
        lufs: None,
    };
    let mut m = Mixer {
        ids: (1..=5).map(|i| i.to_string()).collect(),
        index: 4,
        status: Status::Playing,
        current: Some(tone()),
        ..Default::default()
    };
    assert_eq!(m.successor(), None);
    m.settings.crossfade = 0.;
    m.settings.repeat = Repeat::All;
    m.next = Some(tone());
    m.render(&mut [0.; 32]);
    assert_eq!(m.index, 0);
    m.settings.repeat = Repeat::One;
    m.render(&mut [0.; 70]);
    assert_eq!((m.index, m.frame), (0, 3));
}
#[tokio::test]
async fn modes_survive_restart_and_announce() {
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
    let mut p = Player::default();
    p.start(ctx.clone()).await.unwrap();
    call(&mut p, &ctx, "set_shuffle", json!({"on":true})).await;
    call(&mut p, &ctx, "set_repeat", json!({"mode":"all"})).await;
    assert_eq!(
        core.events.lock().unwrap().last().unwrap().data["repeat"],
        "all"
    );
    let mut p = Player::default();
    p.start(ctx.clone()).await.unwrap();
    let state = call(&mut p, &ctx, "state", json!({})).await;
    assert_eq!(state["shuffle"], true);
    assert_eq!(state["repeat"], "all");
}
