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
    call(&mut player, &ctx, "set_speed", json!({"rate":1.5})).await;
    call(&mut player, &ctx, "seek", json!({"seconds":0.3})).await;
    assert_eq!(
        player.mixer.lock().unwrap().episode.as_ref().unwrap().rate,
        1.5
    );
    assert_eq!(
        call(&mut player, &ctx, "position", json!({})).await["seconds"],
        0.3
    );
    player.stop().await;
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    let saved = call(&mut player, &ctx, "memory", json!({})).await;
    assert_eq!(saved["podcasts"]["id"], episode);
    assert!(!saved.to_string().contains("downloads"));
    let restored = call(
        &mut player,
        &ctx,
        "restore",
        json!({"owner":"podcasts","id":episode}),
    )
    .await;
    assert_eq!(restored["state"], "paused");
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
async fn music_stream_quality_defaults_to_speed_and_survives_other_settings_and_restart() {
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    assert_eq!(
        call(&mut player, &ctx, "settings", json!({})).await["low_bandwidth"],
        true
    );
    call(
        &mut player,
        &ctx,
        "set_stream_quality",
        json!({"low_bandwidth":false}),
    )
    .await;
    call(&mut player, &ctx, "set_volume", json!({"volume":0.5})).await;
    player.stop().await;
    let mut restarted = Player::default();
    restarted.start(ctx.clone()).await.unwrap();
    let saved = call(&mut restarted, &ctx, "settings", json!({})).await;
    assert_eq!(saved["low_bandwidth"], false);
    assert_eq!(saved["volume"], 0.5);
    call(
        &mut restarted,
        &ctx,
        "set_stream_quality",
        json!({"low_bandwidth":true}),
    )
    .await;
    assert_eq!(ctx.settings().get()["low_bandwidth"], true);
}

#[tokio::test]
async fn join_starts_at_the_requested_time_and_only_the_matching_song_can_be_paused() {
    let file = decode::tone();
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":file.path()})),
    );
    let mut p = Player::default();
    p.start(ctx.clone()).await.unwrap();
    call(&mut p, &ctx, "set_output", json!({"device_id":"null"})).await;
    call(&mut p, &ctx, "play", json!({"song":"now","seconds":0.2})).await;
    assert_eq!(
        call(&mut p, &ctx, "stop", json!({"song":"old"})).await,
        false
    );
    assert_eq!(
        call(&mut p, &ctx, "pause", json!({"song":"old"})).await,
        false
    );
    assert_eq!(
        call(&mut p, &ctx, "state", json!({})).await["state"],
        "playing"
    );
    call(&mut p, &ctx, "pause", json!({"song":"now"})).await;
    assert_eq!(
        call(&mut p, &ctx, "state", json!({})).await["state"],
        "paused"
    );
    assert!(
        call(&mut p, &ctx, "position", json!({})).await["seconds"]
            .as_f64()
            .unwrap()
            >= 0.2
    );
    call(&mut p, &ctx, "stop", json!({"song":"now"})).await;
    assert_eq!(
        call(&mut p, &ctx, "state", json!({})).await["state"],
        "stopped"
    );
    p.stop().await;
}

#[tokio::test]
async fn transport_uses_core_and_null_device() {
    let file = decode::tone();
    let core = Arc::new(FakeCore::default());
    core.replies
        .lock()
        .unwrap()
        .insert("library.skipped".into(), Outcome::Ok(json!([])));
    let profile = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), profile.path().into());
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
    {
        let calls = core.calls.lock().unwrap();
        assert_eq!(calls[0].method, "skipped");
        assert_eq!(calls[0].params, json!({"ids":["first","second"]}));
        assert_eq!(calls[1].params, json!({"id":"first"}));
    }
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
    core.replies
        .lock()
        .unwrap()
        .insert("library.skipped".into(), Outcome::Ok(json!([])));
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
#[tokio::test]
async fn book_transport_requires_official_identity_and_saves_progress() {
    let file = decode::tone();
    let tmp = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("player".parse().unwrap(), tmp.path().join("player"));
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    call(&mut player, &ctx, "set_output", json!({"device_id":"null"})).await;
    let source = format!("book:{}", "a".repeat(64));
    let req = |origin| Request {
        id: 1,
        engine: "player".parse().unwrap(),
        method: "play".into(),
        origin,
        params: json!({"book":{
            "source":source,"title":"Primer","seconds":0.0,"duration":2.0,
            "tracks":[{"path":file.path(),"start":0.0},{"path":file.path(),"start":1.0}],
            "chapters":[{"title":"One","start":0.0},{"title":"Two","start":1.0}]
        }}),
    };
    let addon = |s: &str| Origin::Addon {
        id: s.parse().unwrap(),
    };
    for origin in [Origin::LocalUi, addon("community.amp.bookshelf")] {
        assert!(matches!(
            player.handle(req(origin), &ctx).await,
            Outcome::Error(ApiError {
                code: ErrorCode::Denied,
                ..
            })
        ));
    }
    assert!(matches!(
        player.handle(req(addon("bookshelf")), &ctx).await,
        Outcome::Ok(_)
    ));
    call(&mut player, &ctx, "next", json!({})).await;
    let state = call(&mut player, &ctx, "state", json!({})).await;
    assert_eq!(state["song"], source);
    assert_eq!(state["book"]["chapter"], "Two");
    call(&mut player, &ctx, "sleep", json!({"at":"chapter_end"})).await;
    assert_eq!(
        call(&mut player, &ctx, "state", json!({})).await["sleep"]["chapter_end"],
        true
    );
    call(&mut player, &ctx, "sleep", json!({"off":true})).await;
    call(&mut player, &ctx, "pause", json!({})).await;
    call(&mut player, &ctx, "set_speed", json!({"rate":1.5})).await;
    call(
        &mut player,
        &ctx,
        "set_voice",
        json!({"skip_silence":true,"boost":true}),
    )
    .await;
    call(&mut player, &ctx, "jump", json!({"seconds":-15})).await;
    assert_eq!(
        call(&mut player, &ctx, "position", json!({})).await["seconds"],
        0.
    );
    call(&mut player, &ctx, "next", json!({})).await;
    call(&mut player, &ctx, "previous", json!({})).await;
    call(&mut player, &ctx, "pause", json!({})).await;
    call(&mut player, &ctx, "seek", json!({"seconds":1.25})).await;
    call(&mut player, &ctx, "stop", json!({})).await;
    let state = call(&mut player, &ctx, "restore", json!({"owner":"bookshelf"})).await;
    assert_eq!(state["book"]["position"], 1.25);
    assert_eq!(state["state"], "paused");
    tokio::task::yield_now().await;
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.engine.as_str() == "bookshelf"
                && r.method == "set_position"
                && r.params["position"] == 1.25)
    );
    player.stop().await;
}

#[tokio::test]
async fn server_queue_advances_only_for_confirmed_missing_tracks() {
    let core = Arc::new(FakeCore::default());
    let profile = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), profile.path().into());
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    let song = format!("server:{}:fixture", "a".repeat(64));
    let next = format!("server:{}:next", "a".repeat(64));
    call(
        &mut player,
        &ctx,
        "set_queue",
        json!({"ids":[song,next],"start":0,"source":"single"}),
    )
    .await;
    for (code, expected) in [(ErrorCode::Denied, 1), (ErrorCode::NotFound, 2)] {
        core.replies.lock().unwrap().insert(
            "server.stream_read".into(),
            Outcome::Error(ApiError::new(code, "test")),
        );
        core.calls.lock().unwrap().clear();
        let result = player
            .play(
                &ctx,
                Play {
                    song: None,
                    queue_index: Some(0),
                },
                false,
                0.,
                false,
            )
            .await;
        assert!(result.is_err());
        let calls = core.calls.lock().unwrap();
        let ids = calls
            .iter()
            .filter(|r| r.method == "stream_read" && r.params["prefetch"] != true)
            .map(|r| r.params["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids, &["fixture", "next"][..expected]);
    }
}

#[tokio::test]
async fn server_queue_survives_busy_local_catalog() {
    let core = Arc::new(FakeCore::default());
    let profile = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), profile.path().into());
    core.replies.lock().unwrap().insert(
        "library.skipped".into(),
        Outcome::Error(ApiError::new(ErrorCode::Busy, "Sync in progress")),
    );
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    let song = format!("server:{}:fixture", "a".repeat(64));
    let queue = json!({"ids":[song,song],"start":1});
    call(&mut player, &ctx, "set_queue", queue.clone()).await;
    assert_eq!(call(&mut player, &ctx, "queue", json!({})).await, queue);
}

#[tokio::test]
async fn queue_excludes_skips_but_explicit_single_still_plays() {
    let file = decode::tone();
    let core = Arc::new(FakeCore::default());
    let profile = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), profile.path().into());
    core.replies.lock().unwrap().insert(
        "library.skipped".into(),
        Outcome::Ok(json!(["a", "b", "c"])),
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
        "set_queue",
        json!({"ids":["a","b","keep","c","next"],"start":4,"source":"all"}),
    )
    .await;
    assert_eq!(
        call(&mut p, &ctx, "queue", json!({})).await,
        json!({"ids":["keep","next"],"start":1})
    );
    call(
        &mut p,
        &ctx,
        "set_queue",
        json!({"ids":["b"],"start":0,"source":"single"}),
    )
    .await;
    call(&mut p, &ctx, "play", json!({})).await;
    assert_eq!(call(&mut p, &ctx, "state", json!({})).await["song"], "b");
    p.stop().await;
}

#[test]
fn shuffle_once_preserves_duplicates_and_repeats_the_same_order() {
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
    m.shuffle_on_load(true, &mut rng);
    assert!(m.ids.iter().zip(&ids).all(|(a, b)| a != b));
    let mut sorted = m.ids.clone();
    sorted.sort();
    let mut expected = ids;
    expected.sort();
    assert_eq!(sorted, expected);
    m.settings.repeat = Repeat::All;
    let order = m.ids.clone();
    for i in 1..=order.len() {
        m.index = m.successor().unwrap();
        assert_eq!(m.ids[m.index], order[i % order.len()]);
    }
    m.ids = ["a", "b", "a", "c"].map(String::from).into();
    m.index = 1;
    m.shuffle_on_load(false, &mut rng);
    assert_eq!(m.ids, ["a", "b", "c", "a"]);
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

#[tokio::test]
async fn list_modes_never_reintroduce_skipped_entries() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
    core.replies
        .lock()
        .unwrap()
        .insert("library.skipped".into(), Outcome::Ok(json!(["b"])));
    core.replies
        .lock()
        .unwrap()
        .insert("playlists.set_options".into(), Outcome::Ok(Value::Null));
    let mut p = Player::default();
    p.start(ctx.clone()).await.unwrap();
    let req = Request {
        id: 1,
        origin: Origin::Engine {
            engine: "playlists".parse().unwrap(),
        },
        engine: "player".parse().unwrap(),
        method: "set_queue".into(),
        params: json!({"list_id":"example","smart":false,"mood_skips":["a"],"ids":["a","b","c","d"],"start":0,"shuffle":true,"repeat":"all"}),
    };
    p.run(req, &ctx).await.unwrap();
    let first = call(&mut p, &ctx, "state", json!({})).await;
    assert_eq!(first["repeat"], "all");
    assert_eq!(first["shuffle"], true);
    let loaded = call(&mut p, &ctx, "queue", json!({})).await;
    call(&mut p, &ctx, "set_shuffle", json!({"on":false})).await;
    let q = call(&mut p, &ctx, "queue", json!({})).await;
    assert_eq!(q["ids"], loaded["ids"]);
    assert_eq!(q["ids"][2], "a");
    let mut ids: Vec<String> = serde_json::from_value(q["ids"].clone()).unwrap();
    ids.sort();
    assert_eq!(ids, ["a", "c", "d"]);
    assert_eq!(
        q["ids"][q["start"].as_u64().unwrap() as usize],
        first["song"]
    );
    assert_eq!(
        core.calls.lock().unwrap().last().unwrap().params["id"],
        "example"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn podcast_ad_jump_and_undo_preserve_audio() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("podcasts/downloads");
    std::fs::create_dir_all(&root).unwrap();
    let episode = "b".repeat(64);
    let path = root.join(format!("{episode}.wav"));
    let file = decode::tone();
    let mut bytes = std::fs::read(file.path()).unwrap();
    let audio = bytes[44..].to_vec();
    for _ in 1..20 {
        bytes.extend(&audio)
    }
    bytes[4..8].copy_from_slice(&320036u32.to_le_bytes());
    bytes[40..44].copy_from_slice(&320000u32.to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().join("player"));
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    call(&mut player, &ctx, "set_output", json!({"device_id":"null"})).await;
    let req = |method: &str, params: Value| Request {
        id: 1,
        engine: "player".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::Engine {
            engine: "podcasts".parse().unwrap(),
        },
    };
    player
        .run(
            req(
                "play_episode",
                json!({"episode":episode,"path":path,"seconds":0.}),
            ),
            &ctx,
        )
        .await
        .unwrap();
    call(&mut player, &ctx, "set_speed", json!({"rate":1.5})).await;
    let segments = json!({"episode":episode,"segments":[{"start":0.5,"end":12.5,"source":"chapters","confidence":0.95}]});
    player
        .run(req("set_skip_segments", segments.clone()), &ctx)
        .await
        .unwrap();
    let skipped = || {
        core.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.topic == "player.skipped" && e.data["reason"] == "ad")
            .count()
    };
    tokio::time::timeout(Duration::from_secs(7), async {
        while skipped() == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await
        }
    })
    .await
    .unwrap();
    assert!(
        call(&mut player, &ctx, "position", json!({})).await["seconds"]
            .as_f64()
            .unwrap()
            >= 12.5
    );
    assert_eq!(
        player.mixer.lock().unwrap().episode.as_ref().unwrap().rate,
        1.5
    );
    // A refined chapter boundary must not invalidate an already visible Undo.
    let mut segments = segments;
    segments["segments"][0]["start"] = json!(0.7);
    player
        .run(req("set_skip_segments", segments.clone()), &ctx)
        .await
        .unwrap();
    call(&mut player, &ctx, "seek", json!({"seconds":0.5})).await;
    player
        .run(req("set_skip_segments", segments), &ctx)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(750)).await;
    assert_eq!(skipped(), 1);
    assert!(
        (0.5..4.).contains(
            &call(&mut player, &ctx, "position", json!({})).await["seconds"]
                .as_f64()
                .unwrap()
        )
    );
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "set_progress" && r.params["seconds"] == 12.5)
    );
    player.stop().await;
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[tokio::test]
async fn preview_preserves_external_queue_and_resumes_only_when_requested() {
    let file = decode::tone();
    let core = Arc::new(FakeCore::default());
    let profile = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), profile.path().into());
    let mut p = Player::default();
    p.start(ctx.clone()).await.unwrap();
    call(&mut p, &ctx, "set_output", json!({"device_id":"null"})).await;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let fd = format!("/proc/self/fd/{}", file.as_raw_fd());
        let selected = json!({"path":fd,"name":"Test selection.wav"});
        call(&mut p, &ctx, "play_file", selected).await;
        assert_eq!(p.mixer.lock().unwrap().report()["title"], "Test selection");
    }
    let params = json!({"path":file.path()});
    call(&mut p, &ctx, "play_file", params.clone()).await;
    let ids = p.mixer.lock().unwrap().ids.clone();
    assert!(ids[0].starts_with("file:"));
    for resume in [true, false] {
        call(&mut p, &ctx, "preview", params.clone()).await;
        let paused = p.mixer.lock().unwrap().position().seconds;
        for action in ["pause", "seek", "resume"] {
            call(
                &mut p,
                &ctx,
                "preview_control",
                json!({"action":action,"seconds":0.5}),
            )
            .await;
        }
        {
            let m = p.mixer.lock().unwrap();
            assert!(m.status == Status::Paused);
            assert_eq!(paused, m.position().seconds);
            assert_eq!(m.ids, ids);
        }
        call(&mut p, &ctx, "preview_stop", json!({"resume_main":resume})).await;
        assert_eq!(p.mixer.lock().unwrap().status == Status::Playing, resume);
    }
    p.stop().await;
}

#[tokio::test]
async fn server_song_uses_offline_copy_for_playback_and_seek() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().join("player"));
    let wav = decode::tone();
    let audio = dir.path().join("offline");
    std::fs::copy(wav.path(), &audio).unwrap();
    core.replies
        .lock()
        .unwrap()
        .insert("library.download_path".into(), Outcome::Ok(json!(audio)));
    let song = format!("server:{}:fixture", "d".repeat(64));
    for seconds in [0., 0.5] {
        let stream = episode::Stream::open_server(&ctx, song.clone(), seconds)
            .await
            .unwrap();
        assert!((stream.duration - 1.).abs() < 0.01);
        assert_eq!(stream.position(), (seconds * RATE as f64).round() as usize);
    }
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.method == "download_path")
    );
}

#[tokio::test]
async fn playback_memory_restores_playlist_paused_across_books_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("player".parse().unwrap(), dir.path().join("player"));
    let file = decode::tone();
    fake.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":file.path()})),
    );
    fake.replies
        .lock()
        .unwrap()
        .insert("library.skipped".into(), Outcome::Ok(json!([])));
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    call(&mut player, &ctx, "set_output", json!({"device_id":"null"})).await;
    let ids = json!(["a", "b", "a", "c"]);
    let list = Request {
        id: 2,
        engine: "player".parse().unwrap(),
        method: "set_queue".into(),
        params: json!({"ids":ids,"start":0,"list_id":"mix","shuffle":true,"repeat":"all","smart":false}),
        origin: Origin::Engine {
            engine: "playlists".parse().unwrap(),
        },
    };
    assert!(matches!(player.handle(list, &ctx).await, Outcome::Ok(_)));
    call(&mut player, &ctx, "play", json!({"queue_index":2})).await;
    call(&mut player, &ctx, "pause", json!({})).await;
    call(&mut player, &ctx, "seek", json!({"seconds":0.25})).await;
    let queue = call(&mut player, &ctx, "queue", json!({})).await;
    let book = Request {
        id: 3,
        engine: "player".parse().unwrap(),
        method: "play".into(),
        params: json!({"book":{"source":format!("book:{}","b".repeat(64)),"title":"Test","seconds":0.,"duration":1.,"tracks":[{"path":file.path(),"start":0.}],"chapters":[{"title":"One","start":0.}]}}),
        origin: Origin::Addon {
            id: "bookshelf".parse().unwrap(),
        },
    };
    assert!(matches!(player.handle(book, &ctx).await, Outcome::Ok(_)));
    call(&mut player, &ctx, "pause", json!({})).await;
    let memory = call(&mut player, &ctx, "memory", json!({})).await;
    assert_eq!(memory["music"]["list_id"], "mix");
    assert_eq!(memory["music"]["seconds"], 0.25);
    assert_eq!(memory["music"]["ids"], queue["ids"]);
    assert_eq!(
        call(&mut player, &ctx, "state", json!({})).await["state"],
        "paused"
    );
    player.stop().await;
    let mut player = Player::default();
    player.start(ctx.clone()).await.unwrap();
    assert_eq!(
        call(&mut player, &ctx, "state", json!({})).await["state"],
        "stopped"
    );
    let state = call(&mut player, &ctx, "restore", json!({"owner":"music"})).await;
    assert_eq!(state["state"], "paused");
    assert_eq!(state["queue_index"], 2);
    assert_eq!(state["shuffle"], true);
    assert_eq!(state["repeat"], "all");
    assert_eq!(call(&mut player, &ctx, "queue", json!({})).await, queue);
    assert_eq!(
        call(&mut player, &ctx, "position", json!({})).await["seconds"],
        0.25
    );
    player.stop().await;
}

#[tokio::test]
async fn cue_preview_uses_library_and_rejects_out_of_bounds_position() {
    let file = decode::tone();
    let core = Arc::new(FakeCore::default());
    let profile = tempfile::tempdir().unwrap();
    let ctx = core.ctx("player".parse().unwrap(), profile.path().into());
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":file.path()})),
    );
    let mut p = Player::default();
    p.start(ctx.clone()).await.unwrap();
    call(&mut p, &ctx, "set_output", json!({"device_id":"null"})).await;
    call(&mut p, &ctx, "preview", json!({"song":"s","from":0.1})).await;
    assert!(core.events.lock().unwrap().iter().any(|e| {
        e.topic == "player.preview"
            && e.data["seconds"]
                .as_f64()
                .is_some_and(|s| (s - 0.1).abs() < 0.001)
    }));
    assert!(
        p.outside(&ctx, "preview", json!({"song":"s","from":1e9}))
            .await
            .is_err()
    );
    call(&mut p, &ctx, "preview_stop", json!({"resume_main":true})).await;
    p.stop().await;
}

#[tokio::test]
async fn cache_folder_is_local_persistent_and_resettable() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().join("player"));
    let mut player = Player::default();
    let spec = player
        .manifest()
        .methods
        .into_iter()
        .find(|s| s.name == "cache_folder")
        .unwrap();
    assert_eq!(spec.allowed, vec![OriginKind::LocalUi]);
    let default = call(&mut player, &ctx, "cache_folder", json!({})).await;
    assert_eq!(default["custom"], false);
    let named = call(&mut player, &ctx, "cache_folder", json!({"path":"Audio"})).await;
    assert_eq!(
        named["path"],
        json!(ctx.data_dir().join("cache").join("Audio"))
    );
    let custom = call(
        &mut player,
        &ctx,
        "cache_folder",
        json!({"path":dir.path()}),
    )
    .await;
    assert_eq!(custom["custom"], true);
    assert!(cache_folder(&ctx, json!({"path":"../escape"})).is_err());
    assert!(cache_folder(&ctx, json!({"path":dir.path().join("missing")})).is_err());
    assert_eq!(cache_dir(&ctx), dir.path());
    let mut restarted = Player::default();
    assert_eq!(
        call(&mut restarted, &ctx, "cache_folder", json!({})).await,
        custom
    );
    assert_eq!(
        call(&mut restarted, &ctx, "cache_folder", json!({"path":""})).await,
        default
    );
}

#[tokio::test]
async fn shared_station_loops_without_writable_list_id() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("player".parse().unwrap(), dir.path().join("player"));
    fake.replies
        .lock()
        .unwrap()
        .insert("library.skipped".into(), Outcome::Ok(json!([])));
    let mut player = Player::default();
    let request = Request {
        id: 1,
        engine: "player".parse().unwrap(),
        method: "set_queue".into(),
        params: json!({"ids":["server:one"],"start":0,"smart":true}),
        origin: Origin::Engine {
            engine: "playlists".parse().unwrap(),
        },
    };
    assert!(matches!(player.handle(request, &ctx).await, Outcome::Ok(_)));
    let mixer = player.mixer.lock().unwrap();
    assert!(mixer.list.is_none());
    assert!(mixer.smart);
    assert_eq!(mixer.successor(), Some(0));
}

#[tokio::test]
async fn pause_during_stream_handoff_cancels_retry_and_keeps_the_successor() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
    let mut player = Player::default();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mixer = player.mixer.clone();
    *mixer.lock().unwrap() = Mixer {
        ids: vec!["one".into(), "server:two".into(), "server:three".into()],
        current: Some(Clip {
            samples: vec![0.1; 32],
            lufs: None,
        }),
        frame: 16,
        advance_deadline: Some(deadline),
        ..Default::default()
    };
    let params = json!({"song":"one"});
    assert_eq!(
        mixer.lock().unwrap().pending_advance(&params),
        Some((1, deadline))
    );
    call(&mut player, &ctx, "pause", json!({})).await;
    advance_stream(ctx.clone(), params, mixer.clone(), deadline).await;
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.method != "advance_stream")
    );
    let m = mixer.lock().unwrap();
    assert!(m.status == Status::Paused);
    assert_eq!(m.index, 1);
    assert_eq!(m.frame, 0);
    assert!(m.advance_deadline.is_none());
    assert!(m.report().get("advancing_stream").is_none());
}

#[tokio::test]
async fn stream_handoff_bounds_retries_and_respects_denial() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
    let params = json!({"song":"server:two"});
    for (code, expected, budget) in [
        (ErrorCode::Busy, 3, 60),
        (ErrorCode::Denied, 1, 60),
        (ErrorCode::Timeout, 0, 0),
    ] {
        core.replies.lock().unwrap().insert(
            "player.advance_stream".into(),
            Outcome::Error(ApiError::new(code, "fixture")),
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(budget);
        let mut player = Player::default();
        let mixer = player.mixer.clone();
        *mixer.lock().unwrap() = Mixer {
            ids: vec!["one".into(), "server:two".into(), "server:three".into()],
            index: 1,
            current: Some(Clip {
                samples: vec![0.1; 32],
                lufs: None,
            }),
            frame: 16,
            advance_deadline: Some(deadline),
            ..Default::default()
        };
        call(&mut player, &ctx, "move", json!({"from":0,"to":2})).await;
        assert_eq!(
            mixer.lock().unwrap().pending_advance(&params),
            Some((1, deadline))
        );
        call(&mut player, &ctx, "move", json!({"from":2,"to":0})).await;
        call(&mut player, &ctx, "remove", json!({"queue_index":0})).await;
        assert_eq!(
            mixer.lock().unwrap().pending_advance(&params),
            Some((1, deadline))
        );
        advance_stream(ctx.clone(), params.clone(), mixer.clone(), deadline).await;
        {
            let m = mixer.lock().unwrap();
            assert_eq!(m.index, 1);
            assert_eq!(m.ids[m.index], "server:three");
            assert!(m.status == Status::Stopped);
            assert!(m.report().get("advancing_stream").is_none());
        }
        let mut calls = core.calls.lock().unwrap();
        assert_eq!(calls.len(), expected);
        assert!(calls.iter().all(|c| c.params == params));
        calls.clear();
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut mixer = Mixer {
        advance_deadline: Some(deadline),
        ..Default::default()
    };
    mixer.reset();
    advance_stream(ctx, params, Arc::new(Mutex::new(mixer)), deadline).await;
    assert!(core.calls.lock().unwrap().is_empty());
}
