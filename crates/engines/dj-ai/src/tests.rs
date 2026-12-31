use super::*;
use std::sync::Arc;

fn request(method: &str, params: Value) -> Request {
    Request {
        id: 1,
        engine: "dj.ai".parse().unwrap(),
        origin: Origin::LocalUi,
        method: method.into(),
        params,
    }
}
fn reply(core: &FakeCore, key: &str, value: Value) {
    core.replies
        .lock()
        .unwrap()
        .insert(key.into(), Outcome::Ok(value));
}
fn setup() -> (tempfile::TempDir, Arc<FakeCore>, Ctx) {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    for m in [
        "load",
        "play",
        "pause",
        "transition",
        "set_auto",
        "cancel_transition",
    ] {
        reply(&core, &format!("dj.{m}"), Value::Null);
    }
    reply(
        &core,
        "library.song",
        json!({"preparation":{"key":"8A","bpm":120.}}),
    );
    reply(
        &core,
        "playlists.get",
        json!({"song_ids":["a1","b1","a2","b2"]}),
    );
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"a":{"song":"a1","duration":120.0,"playing":true,"seconds":1.0},"b":{"playing":false}}),
    );
    let ctx = core.ctx("dj.ai".parse().unwrap(), dir.path().into());
    (dir, core, ctx)
}
#[tokio::test]
async fn live_tricks_and_personal_mood_reach_the_mixer() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    for (style, filter) in [
        ("festival", "echo_out"),
        ("hype", "high_pass"),
        ("steady", "off"),
        ("basic", "off"),
        ("mashup", "sweep"),
        ("chill", "low_pass"),
    ] {
        ai.run(
            &ctx,
            request(
                "set_vibe",
                json!({"energy_style":style,"mood_skips":["b1"]}),
            ),
        )
        .await
        .unwrap();
        assert_eq!(ai.next[0].song, "a2");
        let calls = core.calls.lock().unwrap();
        let t = calls
            .iter()
            .rev()
            .find(|r| r.method == "transition")
            .unwrap();
        assert_eq!(t.params["filter"], filter);
        assert_eq!(t.params["blend"], style);
    }
    ai.run(&ctx, request("set_filter", json!({"filter":"off"})))
        .await
        .unwrap();
    assert_eq!(ai.trick(), "off");
    ai.run(&ctx, request("set_filter", json!({"filter":"auto"})))
        .await
        .unwrap();
    assert_eq!(ai.trick(), "low_pass");
}
#[tokio::test]
async fn festival_start_uses_first_unskipped_drop_and_protects_shared_sources() {
    let (_dir, core, ctx) = setup();
    reply(
        &core,
        "playlists.get",
        json!({"playlist":{"id":"party","kind":"playlist"},"song_ids":["bad","a1","b1","c1"]}),
    );
    reply(
        &core,
        "library.song",
        json!({"preparation":{"bpm":120.,"duration":120.},"dj_pads":[[3,44.,"drop","Drop"]]}),
    );
    let mut ai = DjAi::default();
    for (owner, expected) in [(Value::Null, json!("party")), (json!("other"), Value::Null)] {
        let mut r = start();
        r.params["energy_style"] = json!("festival");
        r.params["as_profile"] = owner;
        r.params["mood_skips"] = json!(["bad"]);
        ai.run(&ctx, r).await.unwrap();
        assert_eq!(ai.current.as_deref(), Some("a1"));
        assert_eq!(
            core.calls
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|r| r.method == "play")
                .unwrap()
                .params["cue_seconds"],
            42.
        );
        let result = ai
            .run(
                &ctx,
                request("skip_next", json!({"song":"b1","index":0,"dislike":true})),
            )
            .await
            .unwrap();
        assert_eq!(result["editable_source"], expected);
        ai.run(&ctx, request("stop", json!({}))).await.unwrap();
    }
}
#[tokio::test]
async fn live_vibe_preserves_song_and_queue() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    let before = (ai.current.clone(), ai.remaining.clone());
    ai.run(&ctx, request("set_vibe", json!({"energy_style":"chill"})))
        .await
        .unwrap();
    assert_eq!(ai.style, "chill");
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"transitioning":true}),
    );
    ai.run(&ctx, request("set_vibe", json!({"energy_style":"hype"})))
        .await
        .unwrap();
    assert_eq!(ai.style, "hype");
    assert_eq!(ai.current, before.0);
    assert_eq!(ai.remaining, before.1);
}
#[tokio::test]
async fn busy_hold_preserves_plan_and_skip_follows_the_planned_song() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    let planned = ai.next[0].song.clone();
    assert!(
        ai.run(&ctx, request("skip", json!({"song":"stale-deck"})))
            .await
            .is_err()
    );
    ai.remaining.push_front("other".to_string());
    let prior = ai.remaining.clone();
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"transitioning":true}),
    );
    assert!(
        ai.run(&ctx, request("hold", json!({"on":true})))
            .await
            .is_err()
    );
    assert!(!ai.hold);
    assert!(ai.run(&ctx, request("skip_next", json!({}))).await.is_err());
    assert_eq!(ai.remaining, prior);
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"a":{"song":"a1","duration":120.0,"playing":true,"seconds":1.0},"b":{"playing":false}}),
    );
    ai.run(&ctx, request("skip_next", json!({}))).await.unwrap();
    assert!(!ai.remaining.contains(&planned));
    assert_eq!(ai.remaining.front().unwrap(), "other");
    let before_request = ai.remaining.clone();
    let entry = ai.run(&ctx, add()).await.unwrap();
    ai.run(&ctx, request("play_next", json!({"request":entry["id"]})))
        .await
        .unwrap();
    assert_eq!(ai.next[0].song, "hit");
    ai.run(&ctx, request("skip_next", json!({}))).await.unwrap();
    assert_eq!(ai.remaining, before_request);
    assert!(ai.queue.pending.is_empty());
}

#[tokio::test]
async fn indexed_skip_checks_the_preview_and_removes_only_the_selected_occurrence() {
    let (_dir, core, ctx) = setup();
    reply(
        &core,
        "playlists.get",
        json!({"song_ids":["a1","dup","other","dup","tail"]}),
    );
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    let plan = ai.plan();
    assert_eq!(plan["next"][0]["deck"], "b");
    assert_eq!(plan["next"][1]["deck"], "a");
    assert!(plan["next"][0]["handoff"].is_string());
    for params in [
        json!({"index":2}),
        json!({"index":2,"song":"wrong"}),
        json!({"index":8,"song":"dup"}),
    ] {
        assert!(ai.run(&ctx, request("skip_next", params)).await.is_err());
    }
    ai.run(&ctx, request("skip_next", json!({"index":2,"song":"dup"})))
        .await
        .unwrap();
    assert_eq!(
        ai.remaining.iter().map(String::as_str).collect::<Vec<_>>(),
        ["dup", "other", "tail"]
    );
}

fn start() -> Request {
    request(
        "start",
        json!({"playlist_id":"party","energy_style":"steady"}),
    )
}
fn prepare() -> Request {
    let mut r = start();
    r.params["prepare_only"] = json!(true);
    r
}

#[tokio::test]
async fn prepare_only_is_silent_until_explicit_start_and_reuses_the_deck() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"a":{"song":"a1","playing":false,"seconds":0.0,"duration":120.0},"b":{"playing":false}}),
    );
    for req in [prepare(), prepare(), request("plan", json!({}))] {
        let plan = ai.run(&ctx, req).await.unwrap();
        assert_eq!(plan["ready"], true);
        assert_eq!(plan["running"], false);
        assert_eq!(plan["current"], "a1");
        assert!(ai.timer.is_none());
        assert!(ai.current.is_none());
    }
    assert!(
        !core
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r.method.as_str(), "play" | "transition"))
    );
    let plan = ai.run(&ctx, start()).await.unwrap();
    assert_eq!(plan["running"], true);
    assert_eq!(plan["ready"], false);
    let calls = core.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|r| r.method == "load" && r.params["deck"] == "a")
            .count(),
        1
    );
    assert_eq!(calls.iter().filter(|r| r.method == "play").count(), 1);
}

#[tokio::test]
async fn changed_or_failed_preparation_never_starts_a_different_song() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    let deck = |song: &str| {
        reply(
            &core,
            "dj.state",
            json!({"manual":false,"a":{"song":song,"playing":false},"b":{"playing":false}}),
        )
    };
    deck("a1");
    ai.run(&ctx, prepare()).await.unwrap();
    deck("changed");
    assert!(ai.run(&ctx, start()).await.is_err());
    assert_eq!(ai.plan()["ready"], false);
    assert!(ai.run(&ctx, prepare()).await.is_err());
    assert_eq!(ai.plan()["ready"], false);
    assert!(
        !core
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r.method.as_str(), "play" | "transition"))
    );
}

fn add() -> Request {
    request("add_request", json!({"song":"hit","from":"audience"}))
}

#[tokio::test]
async fn request_changes_persist_and_manual_play_never_auto_starts() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.start(ctx.clone()).await.unwrap();
    let entry = ai.run(&ctx, add()).await.unwrap();
    drop(ai);
    let mut ai = DjAi::default();
    ai.start(ctx.clone()).await.unwrap();
    let list = ai.run(&ctx, request("requests", json!({}))).await.unwrap();
    assert_eq!(list, json!([entry]));
    let select = json!({"request":entry["id"]});
    ai.run(&ctx, request("play_next", select.clone()))
        .await
        .unwrap();
    ai.run(&ctx, request("mix_now", select.clone()))
        .await
        .unwrap();
    assert!(
        !core
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.engine.as_str() == "dj")
    );
    ai.run(&ctx, request("remove_request", select))
        .await
        .unwrap();
    assert!(ai.queue.pending.is_empty());
    ai.run(&ctx, add()).await.unwrap();
    ai.run(&ctx, request("block", json!({"guest":"audience"})))
        .await
        .unwrap();
    assert_eq!(
        ai.run(&ctx, add()).await.unwrap_err().code,
        ErrorCode::Denied
    );
    let mut fresh = DjAi::default();
    fresh.start(ctx.clone()).await.unwrap();
    assert!(fresh.queue.pending.is_empty());
    assert_eq!(
        fresh.run(&ctx, add()).await.unwrap_err().code,
        ErrorCode::Denied
    );
}
#[tokio::test]
async fn automatic_handoff_advances_only_after_dj_confirms() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    let plan = ai.run(&ctx, start()).await.unwrap();
    assert_eq!(plan["next"].as_array().unwrap().len(), 3);
    assert_eq!(plan["next"][0]["song"], "b1");
    assert_eq!(plan["safe_mode"], true);
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.engine.as_str() == "genius"
                && r.method == "need"
                && r.params["ids"][1] == "b1")
    );
    let entry = ai.run(&ctx, add()).await.unwrap();
    let select = json!({"request":entry["id"]});
    ai.run(&ctx, request("play_next", select.clone()))
        .await
        .unwrap();
    let plan = ai.run(&ctx, request("plan", json!({}))).await.unwrap();
    assert_eq!(plan["next"][0]["song"], "hit");
    ai.run(&ctx, request("mix_now", select)).await.unwrap();
    assert_eq!(ai.next[0].at_seconds, 0.);
    assert_eq!(ai.queue.pending.len(), 1);
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"a":{"song":"a1","playing":false},"b":{"song":"hit","playing":true,"seconds":2.,"duration":90.}}),
    );
    ai.advance(&ctx).await.unwrap();
    assert!(ai.queue.pending.is_empty());
    assert_eq!(ai.current.as_deref(), Some("hit"));
    assert_eq!(ai.next[0].song, "b1");
    ai.run(&ctx, request("skip", json!({}))).await.unwrap();
    assert_eq!(ai.next[0].at_seconds, 0.);
    ai.run(&ctx, request("stop", json!({}))).await.unwrap();
    assert!(ai.current.is_none());
    assert!(
        core.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.topic == "dj.ai.plan")
    );
}
#[tokio::test]
async fn takeover_preserves_guest_requests_and_stops_scheduling() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    reply(&core, "dj.state", json!({"manual":true}));
    core.calls.lock().unwrap().clear();
    ai.run(&ctx, add()).await.unwrap();
    assert!(ai.manual && ai.current.is_none());
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.engine.as_str() != "dj" || c.method == "state")
    );
    assert_eq!(ai.queue.pending.len(), 1);
    assert_eq!(
        ai.run(&ctx, request("tick", json!({})))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
}

#[tokio::test]
async fn deep_data_replaces_safe_plan_before_crossover() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    assert!(ai.next[0].safe_mode);
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"scheduled":true,"a":{"song":"a1","duration":120.,"playing":true,"seconds":10.},"b":{"song":"b1","playing":false}}),
    );
    reply(
        &core,
        "genius.result",
        json!({"downbeats":{"value":[0.,4.,8.,112.]},"duration":{"value":120.}}),
    );
    ai.check_deep = Some(tokio::time::Instant::now());
    ai.advance(&ctx).await.unwrap();
    assert!(!ai.next[0].safe_mode);
    assert_eq!(ai.next[0].at_seconds, 112.);
}

#[tokio::test]
async fn failed_second_deck_skips_unusable_song_without_hiding_denial() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.current = Some("a1".into());
    ai.remaining = ["bad".to_string(), "good".to_string()].into();
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"a":{"song":"a1","duration":120.0,"playing":true,"seconds":1.0},"b":{"song":"good","playing":false}}),
    );
    core.replies
        .lock()
        .unwrap()
        .insert("dj.load".into(), Outcome::Error(denied()));
    assert_eq!(
        ai.schedule(&ctx, false).await.unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(ai.remaining.len(), 2);
    core.replies
        .lock()
        .unwrap()
        .insert("dj.load".into(), Outcome::Error(failed()));
    ai.schedule(&ctx, false).await.unwrap();
    assert_eq!(ai.current.as_deref(), Some("a1"));
    assert_eq!(ai.next[0].song, "good");
    assert_eq!(ai.remaining.len(), 1);
}

#[tokio::test]
async fn retries_failed_preload_after_handoff_without_consuming_another_song() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.start(ctx.clone()).await.unwrap();
    ai.run(&ctx, start()).await.unwrap();
    ai.cancel_timer();
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"a":{"song":"a1","playing":false},"b":{"song":"b1","playing":true,"seconds":2.,"duration":90.}}),
    );
    core.replies
        .lock()
        .unwrap()
        .insert("dj.load".into(), Outcome::Error(busy()));
    assert!(ai.advance(&ctx).await.is_err());
    assert_eq!(ai.current.as_deref(), Some("b1"));
    assert!(ai.retry_at.is_some());
    reply(&core, "dj.load", Value::Null);
    ai.advance(&ctx).await.unwrap();
    assert!(ai.next.is_empty());
    ai.retry_at = Some(tokio::time::Instant::now());
    ai.advance(&ctx).await.unwrap();
    assert_eq!(ai.next[0].song, "a2");
    assert_eq!(ai.remaining.len(), 2);
    assert!(ai.retry_at.is_none());
}

#[tokio::test]
async fn resume_keeps_the_playlist_and_does_not_restart_audio() {
    let (_dir, core, ctx) = setup();
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    let remaining = ai.remaining.clone();
    reply(&core, "dj.state", json!({"manual":true}));
    assert!(ai.state(&ctx).await.is_err());
    core.calls.lock().unwrap().clear();
    reply(
        &core,
        "dj.state",
        json!({"manual":false,"a":{"playing":false},"b":{"song":"a1","duration":120.0,"playing":true,"seconds":27.0}}),
    );
    ai.run(&ctx, request("resume", json!({}))).await.unwrap();
    assert_eq!(ai.remaining, remaining);
    assert!(ai.on_b && !ai.manual);
    assert_eq!(ai.current.as_deref(), Some("a1"));
    {
        let calls = core.calls.lock().unwrap();
        let t = calls.iter().find(|r| r.method == "transition").unwrap();
        assert_eq!(t.params["filter"], "off");
    }
    assert!(
        ai.run(&ctx, request("set_filter", json!({"filter":"wobble"})))
            .await
            .is_err()
    );
    ai.run(&ctx, request("set_filter", json!({"filter":"sweep"})))
        .await
        .unwrap();
    assert_eq!(
        ai.run(&ctx, request("filter", json!({}))).await.unwrap(),
        json!({"filter":"sweep"})
    );
    {
        let calls = core.calls.lock().unwrap();
        assert!(calls.iter().any(|r| r.method == "transition"));
        assert!(
            !calls
                .iter()
                .any(|r| matches!(r.method.as_str(), "get" | "play"))
        );
    }
    // Hold (issue 360): no mix is planned while held; releasing plans one again.
    core.calls.lock().unwrap().clear();
    ai.run(&ctx, request("hold", json!({"on":true})))
        .await
        .unwrap();
    assert!(ai.plan()["hold"] == true && ai.plan()["next"] == json!([]));
    assert!(
        !core
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "transition")
    );
    ai.run(&ctx, request("hold", json!({"on":false})))
        .await
        .unwrap();
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "transition")
    );
}

#[tokio::test]
async fn source_session_starts_before_distant_reads_and_stops_cleanly() {
    let (_dir, core, ctx) = setup();
    let ids = [
        "a1", "b1", "b1", "b2", "a3", "b3", "a4", "b4", "a5", "b5", "a6",
    ];
    reply(
        &core,
        "playlists.get",
        json!({"dj_scope":"host/one","playlist":{"kind":"crate"},"song_ids":ids}),
    );
    reply(
        &core,
        "genius.result",
        json!({"downbeats":{"value":[0.,2.]},"vocal_map":{"value":[0.3]}}),
    );
    reply(&core, "player.dj_audio", json!({"ready":3}));
    let mut ai = DjAi::default();
    let mut req = start();
    req.params["source_type"] = json!("crate");
    ai.run(&ctx, req).await.unwrap();
    ai.cancel_timer();
    ai.advance(&ctx).await.unwrap();
    {
        let calls = core.calls.lock().unwrap();
        let play = calls.iter().position(|r| r.method == "play").unwrap();
        let arm = calls.iter().position(|r| r.method == "transition").unwrap();
        assert!(!calls[..play].iter().any(|r| r.method == "song"));
        assert!(!calls[..arm].iter().any(|r| r.params["id"] == "a4"));
        assert!(!calls.iter().any(|r| r.engine.as_str() == "genius"));
        let audio = calls.iter().find(|r| r.method == "dj_audio").unwrap();
        assert_eq!(audio.params["scope"], "host/one");
        assert_eq!(audio.params["prefetch_ids"], json!(ids[2..6]));
    }
    assert_eq!(
        ai.remaining,
        ids[1..]
            .iter()
            .map(|s| s.to_string())
            .collect::<VecDeque<_>>()
    );
    assert_eq!(ai.next.len(), 10);
    reply(&core, "player.dj_audio", json!({"ready":4}));
    ai.warm_audio(&ctx).await;
    ai.ahead.take().unwrap().await.unwrap();
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "result" && r.params["id"] == "b2")
    );
    ai.poll_audio(&ctx).await;
    assert_eq!(
        core.calls.lock().unwrap().last().unwrap().params["prefetch_ids"],
        json!(ids[2..])
    );
    ai.run(&ctx, request("stop", json!({}))).await.unwrap();
    tokio::task::yield_now().await;
    assert_eq!(
        core.calls.lock().unwrap().last().unwrap().params["prefetch_ids"],
        json!([])
    );
    assert!(ai.active.is_none() && ai.cache.is_none() && ai.ahead.is_none());
}

#[tokio::test]
async fn changed_owner_rejects_cached_tracks_and_ends_old_session() {
    let (_dir, core, ctx) = setup();
    reply(
        &core,
        "playlists.get",
        json!({"dj_scope":"one","song_ids":["a1","b1"]}),
    );
    reply(
        &core,
        "genius.result",
        json!({"downbeats":{"value":[0.,2.]}}),
    );
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    assert!(ai.active.is_some());
    reply(&core, "playlists.get", json!({"dj_scope":"two"}));
    assert_eq!(
        track(&ctx, "a1", ai.cache.as_ref(), true)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(
        ai.run(&ctx, request("plan", json!({})))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert!(ai.active.is_none() && ai.cache.is_none() && ai.current.is_none());
}

#[tokio::test]
async fn pinning_is_explicit_profile_scoped_and_reversible_mid_mix() {
    let (_dir, core, ctx) = setup();
    let list = |scope: &str| {
        reply(
            &core,
            "playlists.get",
            json!({"dj_scope":scope,"playlist":{"kind":"smart"},"song_ids":["a1","b1"]}),
        )
    };
    let mut ai = DjAi::default();
    let mut params = json!({"playlist_id":"party","source_type":"smart","offline":true});
    list("host/one");
    ai.run(&ctx, start()).await.unwrap();
    assert_eq!(
        ai.run(&ctx, request("set_offline", params.clone()))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    let status = ai
        .run(&ctx, request("offline_status", params.clone()))
        .await
        .unwrap();
    params["expected_scope"] = status["scope"].clone();
    let mut denied = request("set_offline", params.clone());
    denied.origin = Origin::Engine {
        engine: "remote".parse().unwrap(),
    };
    assert_eq!(
        ai.run(&ctx, denied).await.unwrap_err().code,
        ErrorCode::Denied
    );
    ai.run(&ctx, request("set_offline", params.clone()))
        .await
        .unwrap();
    list("host/two");
    assert_eq!(
        ai.run(&ctx, request("set_offline", params.clone()))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(
        ai.run(&ctx, request("offline_status", params.clone()))
            .await
            .unwrap()["offline"],
        false
    );
    list("host/one");
    assert_eq!(
        ai.run(&ctx, request("offline_status", params.clone()))
            .await
            .unwrap()["offline"],
        true
    );
    params["offline"] = json!(false);
    ai.run(&ctx, request("set_offline", params.clone()))
        .await
        .unwrap();
    assert_eq!(
        ai.run(&ctx, request("offline_status", params))
            .await
            .unwrap()["offline"],
        false
    );
    assert_eq!(ai.active.as_ref().unwrap()["id"], "a1");
    assert!(ai.pins.is_empty());
}

#[tokio::test]
async fn station_handoff_prepares_local_and_linked_songs() {
    for linked in [false, true] {
        let (_dir, core, ctx) = setup();
        let mut req = prepare();
        req.params["source_type"] = json!("smart");
        let mut list = json!({"playlist":{"kind":"smart"},"song_ids":["a1","b1"]});
        if linked {
            req.params["as_profile"] = json!("dad");
            list["playlist"] = json!({"kind":"playlist","smart":true});
            list["song_ids"] = json!(["server:abc:a1", "server:abc:b1"]);
        }
        reply(&core, "playlists.get", list.clone());
        reply(
            &core,
            "dj.state",
            json!({"manual":false,"a":{"song":list["song_ids"][0],"playing":false,"seconds":0.0,"duration":120.0},"b":{"playing":false}}),
        );
        let mut ai = DjAi::default();
        let result = ai.run(&ctx, req).await.unwrap();
        assert_eq!(result["ready"], true);
        let calls = core.calls.lock().unwrap();
        let load = calls.iter().find(|r| r.method == "load").unwrap();
        assert_eq!(load.params["song"], list["song_ids"][0]);
        if linked {
            let get = calls.iter().find(|r| r.method == "get").unwrap();
            assert_eq!(get.params["as_profile"], "dad");
        }
    }
}

#[tokio::test]
async fn saved_opener_loads_first_but_short_sets_stay_local() {
    let (dir, core, ctx) = setup();
    let ids: Vec<String> = ["a1", "b1", "a2"].into_iter().map(String::from).collect();
    let list = json!({"dj_scope":"viewer","playlist":{"kind":"smart"},"song_ids":ids});
    reply(&core, "playlists.get", list.clone());
    let scope = source_scope(&list, "party", None).unwrap().unwrap();
    source_cache::save_intros(
        dir.path(),
        &scope,
        &ids,
        &[vec![1, 0, 2], vec![0, 1, 2], vec![2, 1, 0]],
    )
    .unwrap();
    let mut ai = DjAi::default();
    ai.run(&ctx, start()).await.unwrap();
    ai.cancel_timer();
    assert_eq!(ai.current.as_deref(), Some("b1"));
    assert!(!ai.remaining.contains(&"b1".into()));
    ai.advance(&ctx).await.unwrap();
    assert!(
        !core
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.engine.as_str() == "genius")
    );
}
