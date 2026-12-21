use super::*;
use std::time::Duration;
fn tone(channel: usize) -> Audio {
    let samples = (0..96000)
        .flat_map(|i| {
            let mut pair = [0.; 2];
            pair[channel] = (std::f32::consts::TAU * 440. * i as f32 / RATE as f32).cos() * 0.3;
            pair
        })
        .collect();
    Audio {
        song: channel.to_string(),
        samples,
        bpm: Some(120.),
        cues: vec![(0, 0.)],
    }
}
#[test]
fn transition_hits_planned_downbeat_even_across_callback_boundaries() {
    let mut m = Mixer::default();
    m.decks[0].load(tone(0));
    m.decks[1].load(tone(1));
    m.decks[0].playing = true;
    m.cross = -1.;
    m.schedule(Transition {
        deck: Deck::B,
        at_seconds: 1.,
        duration: 0.25,
        cue_seconds: 0.5,
    })
    .unwrap();
    assert!(m.state().scheduled);
    let mut out = vec![0.; 2 * 72000];
    for block in out.chunks_mut(734) {
        m.render(block);
    }
    let entry = out
        .as_chunks::<2>()
        .0
        .iter()
        .position(|p| p[1].abs() > 1e-6)
        .unwrap();
    assert_eq!(entry, 48000);
    assert!(!m.decks[0].playing);
    assert!(m.decks[1].playing);
    assert_eq!(m.decks[1].pos, 48000.);
    assert_eq!(m.cross, 1.);
    assert!(!m.state().transitioning);
}
#[test]
fn short_incoming_track_survives_an_overlong_fade_at_double_speed() {
    let mut m = Mixer::default();
    m.decks[0].load(tone(0));
    m.decks[1].load(tone(1));
    m.decks[0].playing = true;
    m.decks[1].rate = 2.;
    m.cross = -1.;
    m.schedule(Transition {
        deck: Deck::B,
        at_seconds: 0.,
        duration: 2.,
        cue_seconds: 1.,
    })
    .unwrap();
    let mut out = vec![0.; 2 * 12000];
    m.render(&mut out);
    assert_eq!(m.cross, 1.);
    assert!(!m.decks[0].playing);
    assert!(m.decks[1].playing);
    assert_eq!(m.decks[1].pos, 72000.);
    assert!(out.last().unwrap().abs() > 0.1);
}
#[test]
fn key_lock_preserves_tone_during_tempo_change() {
    let mut m = Mixer::default();
    m.decks[0].load(tone(0));
    m.decks[0].locked = true;
    m.decks[0].playing = true;
    m.decks[0].rate = 1.2;
    let mut audio = vec![0.; 96000];
    m.render(&mut audio);
    let crossings = audio
        .as_chunks::<2>()
        .0
        .windows(2)
        .filter(|frames| frames[0][0] < 0. && frames[1][0] >= 0.)
        .count();
    assert!(crossings.abs_diff(440) < 4, "{crossings}");
    assert!((m.decks[0].pos - 57600.).abs() < 1.);
}
fn request(ai: bool, method: &str, params: Value) -> Request {
    Request {
        id: 1,
        engine: "dj".parse().unwrap(),
        origin: if ai {
            Origin::Engine {
                engine: "dj.ai".parse().unwrap(),
            }
        } else {
            Origin::LocalUi
        },
        method: method.into(),
        params,
    }
}
#[tokio::test]
async fn controls_takeover_preview_sampler_and_live_notifications() {
    let file = amp_pcm::tone();
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    core.replies.lock().unwrap().insert("library.song".into(),Outcome::Ok(json!({"path":file.path(),"preparation":{"bpm":120},"cues":[{"number":1,"seconds":0.25}]})));
    let mut dj = Dj::default();
    dj.start(ctx.clone()).await.unwrap();
    for (ai, method, p) in [
        (false, "set_output", json!({"device_id":"null"})),
        (false, "set_preview_output", json!({"device_id":"null"})),
        (false, "preview", json!({"song":"headphones"})),
        (false, "stop_preview", json!({})),
        (false, "sample_load", json!({"pad":8,"song":"pad"})),
        (false, "sample_trigger", json!({"pad":8})),
        (false, "sample_stop", json!({"pad":8})),
        (true, "set_auto", json!({"on":true})),
        (true, "pause", json!({"deck":"b"})),
        (true, "load", json!({"deck":"a","song":"one"})),
        (true, "load", json!({"deck":"b","song":"two"})),
        (true, "play", json!({"deck":"a"})),
        (
            true,
            "transition",
            json!({"deck":"b","at_seconds":0.9,"duration":0.1,"cue_seconds":0.}),
        ),
        (false, "set_crossfader", json!({"value":0.})),
        (
            false,
            "set_eq",
            json!({"deck":"b","low":-6.,"mid":0.,"high":0.}),
        ),
        (false, "set_filter", json!({"deck":"b","hz":4000.})),
        (false, "set_fader", json!({"deck":"b","value":0.5})),
        (false, "set_key_lock", json!({"deck":"b","on":true})),
        (false, "set_tempo", json!({"deck":"b","rate":1.1})),
        (false, "sync", json!({"deck":"b"})),
        (false, "cue", json!({"deck":"b","index":1})),
    ] {
        assert!(
            matches!(
                dj.handle(request(ai, method, p), &ctx).await,
                Outcome::Ok(_)
            ),
            "{method}"
        );
    }
    let view = dj
        .run(request(true, "state", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(view["manual"], true);
    assert_eq!(view["scheduled"], false);
    assert_eq!(view["b"]["seconds"], 0.25);
    assert_eq!(view["b"]["rate"], 1.);
    assert!(matches!(
        dj.handle(request(true, "play", json!({"deck":"b"})), &ctx)
            .await,
        Outcome::Error(ApiError {
            code: ErrorCode::Denied,
            ..
        })
    ));
    assert!(
        dj.run(request(false, "set_auto", json!({"on":true})), &ctx)
            .await
            .is_err()
    );
    assert!(
        dj.run(request(false, "set_crossfader", json!({"value":1.5})), &ctx)
            .await
            .is_err()
    );
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        if !dj.mixer.lock().unwrap().live()
            && core
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.method == "set_live" && r.params["live"] == false)
        {
            break;
        }
    }
    let changes: Vec<_> = core
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "set_live")
        .map(|r| r.params["live"].as_bool().unwrap())
        .collect();
    assert_eq!(changes, vec![true, false]);
    assert!(
        core.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.topic == "dj.decks")
    );
    dj.stop().await;
}
