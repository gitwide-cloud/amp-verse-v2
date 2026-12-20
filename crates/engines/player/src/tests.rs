use super::*;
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
