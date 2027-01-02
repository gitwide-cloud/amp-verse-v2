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
        stream: None,
        parts: None,
        song: channel.to_string(),
        samples: Arc::new(samples),
        key: Some("8A".into()),
        bpm: Some(120.),
        cues: vec![(0, 0.)],
    }
}
#[test]
fn side_decks_mix_after_the_crossfader_and_loop() {
    let mut m = Mixer::default();
    m.side[0].load(tone(0));
    m.side[0].playing = true;
    m.cross = 1.; // all the way to B: side decks still play
    let mut out = vec![0.; 2 * 4800];
    m.render(&mut out);
    assert!(out.as_chunks::<2>().0.iter().any(|p| p[0].abs() > 1e-3));
    assert!(m.live());
    // A one-beat loop at 120 BPM is 24000 frames; the deck stays inside it.
    let start = m.side[0].pos;
    m.side_loop[0] = Some((start, start + 24000., 1));
    let mut more = vec![0.; 2 * 60000];
    m.render(&mut more);
    assert!(m.side[0].pos >= start && m.side[0].pos < start + 24000.);
    assert_eq!(m.state().side[0].loop_beats, 1);
    assert_eq!(m.state().side.len(), 4);
}
#[test]
fn deck_loops_hold_the_playhead_and_show_in_state() {
    let mut m = Mixer::default();
    m.decks[0].load(tone(0));
    m.decks[0].playing = true;
    let len = m.decks[0].beat_frames(1.).unwrap();
    let start = m.decks[0].pos;
    m.deck_loop[0] = Some((start, start + len, 1));
    let mut out = vec![0.; 2 * 60000];
    m.render(&mut out);
    assert!(m.decks[0].pos >= start && m.decks[0].pos < start + len);
    assert_eq!(m.state().loops, [1, 0]);
    assert!(m.state().a.level > 0.);
}
#[test]
fn transition_filter_closes_the_outgoing_deck_and_resets_after_the_blend() {
    let mut m = Mixer::default();
    m.decks[0].load(tone(0));
    m.decks[1].load(tone(1));
    m.decks[0].playing = true;
    m.cross = -1.;
    m.schedule(
        Transition {
            deck: Deck::B,
            at_seconds: 0.,
            duration: 0.5,
            cue_seconds: 0.,
            filter: wire::TransitionFilter::Sweep,
        },
        "",
    )
    .unwrap();
    let mut out = vec![0.; 2 * 12000];
    m.render(&mut out);
    assert!(
        out[22000..]
            .as_chunks::<2>()
            .0
            .iter()
            .all(|p| p[0].abs() < 0.21)
    );
    // Halfway: the outgoing deck is high-passed, the incoming one still low-passed.
    assert!(m.decks[0].high_pass && m.decks[0].hz > 200.);
    assert!(!m.decks[1].high_pass && m.decks[1].hz < 20000.);
    let mut rest = vec![0.; 2 * 24000];
    m.render(&mut rest);
    assert!(!m.state().transitioning);
    for d in &m.decks {
        assert!(!d.high_pass);
        assert_eq!(d.hz, amp_pcm::filter_hz(0.));
    }
}
#[test]
fn transition_hits_planned_downbeat_even_across_callback_boundaries() {
    let mut m = Mixer::default();
    m.decks[0].load(tone(0));
    m.decks[1].load(tone(1));
    m.decks[0].playing = true;
    m.cross = -1.;
    m.schedule(
        Transition {
            deck: Deck::B,
            at_seconds: 1.,
            duration: 0.25,
            cue_seconds: 0.5,
            filter: Default::default(),
        },
        "",
    )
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
    m.schedule(
        Transition {
            deck: Deck::B,
            at_seconds: 0.,
            duration: 2.,
            cue_seconds: 1.,
            filter: Default::default(),
        },
        "",
    )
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
async fn media_pause_freezes_scheduled_and_running_handoffs_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    for incoming in [1, 0] {
        let mut dj = Dj::default();
        let from = 1 - incoming;
        {
            let mut m = dj.mixer.lock().unwrap();
            m.manual = false;
            m.decks[0].load(tone(0));
            m.decks[1].load(tone(1));
            m.decks[from].playing = true;
            m.cross = if from == 0 { -1. } else { 1. };
            m.schedule(
                Transition {
                    deck: if incoming == 1 { Deck::B } else { Deck::A },
                    at_seconds: 0.25,
                    duration: 0.25,
                    cue_seconds: 0.,
                    filter: Default::default(),
                },
                "",
            )
            .unwrap();
        }
        for blending in [false, true] {
            let before = dj.mixer.lock().unwrap().state();
            assert_eq!(before.transitioning, blending);
            assert_eq!(before.scheduled, !blending);
            for _ in 0..2 {
                dj.run(
                    request(false, "media_transport", json!({"action":"pause"})),
                    &ctx,
                )
                .await
                .unwrap();
            }
            {
                let mut m = dj.mixer.lock().unwrap();
                let mut silence = vec![1.; 2 * 30000];
                m.render(&mut silence);
                assert!(silence.iter().all(|&sample| sample == 0.));
                let after = m.state();
                assert!(!after.a.playing && !after.b.playing);
                assert_eq!(after.crossfader, before.crossfader);
                assert_eq!(after.a.seconds, before.a.seconds);
                assert_eq!(after.b.seconds, before.b.seconds);
                assert_eq!(after.transitioning, before.transitioning);
                assert_eq!(after.scheduled, before.scheduled);
            }
            let err = dj
                .run(request(true, "state", json!({})), &ctx)
                .await
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::Busy);
            dj.run(
                request(false, "media_transport", json!({"action":"play"})),
                &ctx,
            )
            .await
            .unwrap();
            let mut m = dj.mixer.lock().unwrap();
            assert!(m.decks[from].playing);
            assert_eq!(m.decks[incoming].playing, blending);
            m.render(&mut vec![0.; 2 * 18000]);
        }
        let mut m = dj.mixer.lock().unwrap();
        assert!(!m.decks[from].playing && m.decks[incoming].playing);
        let mut out = [0.; 480];
        m.render(&mut out);
        assert!(
            out.as_chunks::<2>()
                .0
                .iter()
                .any(|p| p[incoming].abs() > 0.1)
        );
        assert!(out.as_chunks::<2>().0.iter().all(|p| p[from].abs() < 1e-5));
    }
}

#[tokio::test]
async fn paired_song_uses_extensionless_offline_copy_and_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    let id = format!("server:{}:track", "a".repeat(64));
    core.replies
        .lock()
        .unwrap()
        .insert("library.song".into(), Outcome::Ok(json!({"path":""})));
    let error = load(&ctx, id.clone()).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(error.message.contains("offline"));

    let copy = dir.path().join("offline");
    std::fs::copy(amp_pcm::tone().path(), &copy).unwrap();
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":copy,"preparation":{"bpm":120}})),
    );
    let audio = load(&ctx, id.clone()).await.unwrap();
    assert_eq!(audio.song, id);
    assert_eq!(audio.bpm, Some(120.));
    assert!(!audio.samples.is_empty());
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
        (false, "listen", json!({"deck":"b"})),
        (false, "listen", json!({"deck":null})),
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
        if method == "listen" {
            let m = dj.mixer.lock().unwrap();
            assert!(!m.manual);
            assert!(m.state().scheduled);
        }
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
    dj.run(request(false, "sample_volume", json!({"value":0.25})), &ctx)
        .await
        .unwrap();
    assert_eq!(dj.mixer.lock().unwrap().pad_gain, 0.25);
    assert!(
        dj.run(request(false, "sample_volume", json!({"value":1.5})), &ctx)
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

#[tokio::test]
async fn robot_is_deck_local_and_keeps_output_frequency_at_double_tempo() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = with_lab(dir.path());
    let mut dj = Dj::with_filters("lab", amp_lab_dsp::deck_filters);
    let set = |hz, mix| request(false, "set_robot", json!({"deck":"a","hz":hz,"mix":mix}));
    dj.run(set(1000, 1.0), &ctx).await.unwrap();
    for (hz, mix) in [(19, 1.), (2001, 1.), (1000, -0.1), (1000, 1.1)] {
        assert!(dj.run(set(hz, mix), &ctx).await.is_err());
    }
    let state = dj
        .run(request(false, "state", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(state["a"]["robot_hz"], 1000);
    assert_eq!(state["a"]["robot_mix"], 1.0);
    assert_eq!(state["b"]["robot_mix"], 0.0);
    {
        let mut mixer = dj.mixer.lock().unwrap();
        let mut audio = tone(0);
        audio.samples = Arc::new([0.4, -0.2].repeat(256));
        mixer.decks[0].audio = Some(audio);
        mixer.decks[0].rate = 2.;
        mixer.decks[0].playing = true;
        mixer.cross = -1.;
        let mut buf = [0.; 98];
        for part in buf.chunks_mut(14) {
            mixer.render(part);
        }
        for (i, scale) in [(0, 1.), (12, 0.), (24, -1.), (36, 0.), (48, 1.)] {
            assert!((buf[i * 2] - 0.4 * scale).abs() < 1e-5);
            assert!((buf[i * 2 + 1] + 0.2 * scale).abs() < 1e-5);
        }
    }
    dj.run(set(1000, 0.), &ctx).await.unwrap();
    let mut buf = [0.; 8];
    dj.mixer.lock().unwrap().render(&mut buf);
    assert!((buf[6] - 0.4).abs() < 1e-5);
}

#[tokio::test]
async fn lofi_is_stereo_and_never_holds_a_fader_or_pre_seek_sample() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = with_lab(dir.path());
    let mut dj = Dj::with_filters("lab", amp_lab_dsp::deck_filters);
    {
        let mut mixer = dj.mixer.lock().unwrap();
        let mut audio = tone(0);
        audio.samples = Arc::new(vec![0.3, -0.7, 0.6, 0.9, -0.8, 0.4, 0.2, -0.2]);
        mixer.decks[0].load(audio);
        mixer.decks[0].playing = true;
        mixer.cross = -1.;
    }
    let set = |bits, hold, mix| {
        request(
            false,
            "set_lofi",
            json!({"deck":"a","bits":bits,"hold_frames":hold,"mix":mix}),
        )
    };
    dj.run(set(3, 4, 1.), &ctx).await.unwrap();
    for (bits, hold, mix) in [
        (1, 4, 1.),
        (17, 4, 1.),
        (3, 0, 1.),
        (3, 49, 1.),
        (3, 4, 1.1),
    ] {
        assert!(dj.run(set(bits, hold, mix), &ctx).await.is_err());
    }
    let state = dj
        .run(request(false, "state", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(state["a"]["lofi_bits"], 3);
    assert_eq!(state["a"]["lofi_hold_frames"], 4);
    assert_eq!(state["b"]["lofi_mix"], 0.0);
    let mut buf = [0.; 2];
    let mut mixer = dj.mixer.lock().unwrap();
    mixer.render(&mut buf);
    assert_eq!(buf, [0.25, -0.75]);
    mixer.decks[0].fader = 0.5;
    mixer.render(&mut buf);
    assert_eq!(buf, [0.125, -0.375]);
    mixer.decks[0].seek(2.);
    mixer.render(&mut buf);
    assert_eq!(buf, [-0.375, 0.25]);
    mixer.decks[0].load(tone(0));
    assert_eq!(json!(mixer.state())["a"]["lofi_mix"], 0.);
}

#[tokio::test]
async fn echo_uses_output_frames_and_discards_history_on_seek() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = with_lab(dir.path());
    let mut dj = Dj::with_filters("lab", amp_lab_dsp::deck_filters);
    {
        let mut mixer = dj.mixer.lock().unwrap();
        let mut audio = tone(0);
        Arc::make_mut(&mut audio.samples).fill(0.);
        Arc::make_mut(&mut audio.samples)[..2].copy_from_slice(&[0.5, -0.25]);
        mixer.decks[0].load(audio);
        mixer.decks[0].playing = true;
        mixer.decks[0].rate = 2.;
        mixer.cross = -1.;
    }
    let set = |ms, feedback, mix| {
        request(
            false,
            "set_echo",
            json!({"deck":"a","delay_ms":ms,"feedback":feedback,"mix":mix}),
        )
    };
    dj.run(set(10, 0.5, 0.5), &ctx).await.unwrap();
    for (ms, feedback, mix) in [(0, 0., 1.), (2001, 0., 1.), (10, 1., 1.), (10, 0., -1.)] {
        assert!(dj.run(set(ms, feedback, mix), &ctx).await.is_err());
    }
    let state = dj
        .run(request(false, "state", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(state["a"]["echo_delay_ms"], 10);
    assert_eq!(state["a"]["echo_feedback"], 0.5);
    assert_eq!(state["b"]["echo_mix"], 0.0);
    let mut mixer = dj.mixer.lock().unwrap();
    let mut buf = [0.; 1922];
    for part in buf.chunks_mut(74) {
        mixer.render(part);
    }
    for (i, frame) in buf.as_chunks::<2>().0.iter().enumerate() {
        let gain = match i {
            0 => 1.,
            480 => 0.5,
            960 => 0.25,
            _ => 0.,
        };
        assert!(
            (frame[0] - 0.5 * gain).abs() < 1e-5 && (frame[1] + 0.25 * gain).abs() < 1e-5,
            "frame {i}"
        );
    }
    mixer.decks[0].seek(5000.);
    mixer.render(&mut buf);
    assert!(buf.iter().all(|x| *x == 0.));
}

#[tokio::test]
async fn flanger_sweeps_in_output_time_and_clears_on_seek() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = with_lab(dir.path());
    let mut dj = Dj::with_filters("lab", amp_lab_dsp::deck_filters);

    let mut audio = tone(0);
    Arc::make_mut(&mut audio.samples).fill(0.);
    Arc::make_mut(&mut audio.samples)[8640..8642].copy_from_slice(&[0.5, -0.25]);
    dj.mixer.lock().unwrap().decks[0].load(audio);
    let set = |rate, depth, mix| {
        request(
            false,
            "set_flanger",
            json!({"deck":"a","rate_hz":rate,"depth_ms":depth,"mix":mix}),
        )
    };
    dj.run(set(5., 9., 0.5), &ctx).await.unwrap();
    for (rate, depth, mix) in [(0., 9., 1.), (5., 10., 1.), (1., 1., 1.1)] {
        assert!(dj.run(set(rate, depth, mix), &ctx).await.is_err());
    }
    let state = dj
        .run(request(false, "state", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(state["a"]["flanger_mix"], 0.5);
    assert_eq!(state["b"]["flanger_mix"], 0.);
    let mut mixer = dj.mixer.lock().unwrap();
    mixer.decks[0].playing = true;
    mixer.cross = -1.;
    let mut buf = vec![0.; 9602];
    for chunk in buf.chunks_mut(74) {
        mixer.render(chunk);
    }
    // Half a 5 Hz cycle reaches the full 10 ms delay.
    for i in [8640, 9600] {
        assert!((buf[i] - 0.25).abs() < 1e-5 && (buf[i + 1] + 0.125).abs() < 1e-5);
    }
    mixer.decks[0].seek(4320.);
    mixer.render(&mut buf[..2]);
    mixer.decks[0].seek(6000.);
    mixer.render(&mut buf[..1000]);
    assert!(buf[..1000].iter().all(|x| *x == 0.));
}

#[tokio::test]
async fn brake_slows_to_a_sample_accurate_stop_without_changing_tempo() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = with_lab(dir.path());
    let mut dj = Dj::with_filters("lab", amp_lab_dsp::deck_filters);
    let brake = |ms| request(false, "brake", json!({"deck":"a","duration_ms":ms}));
    assert!(dj.run(brake(100), &ctx).await.is_err());
    {
        let mut m = dj.mixer.lock().unwrap();
        m.cross = -1.;
        let d = &mut m.decks[0];
        d.load(tone(0));
        d.playing = true;
        d.locked = true;
        d.rate = 1.5;
    }
    for ms in [0, 5001] {
        assert!(dj.run(brake(ms), &ctx).await.is_err());
    }
    dj.run(brake(100), &ctx).await.unwrap();
    let mut m = dj.mixer.lock().unwrap();
    let mut buf = vec![0.; 9600];
    for part in buf[..4800].chunks_mut(74) {
        m.render(part);
    }
    assert!((m.decks[0].pos - 2700.).abs() < 1e-6);
    assert_eq!(m.decks[0].state().brake_remaining_ms, 50);
    assert_eq!(m.decks[1].state().brake_remaining_ms, 0);
    m.render(&mut buf[4800..9598]);
    assert!(m.decks[0].playing);
    m.render(&mut buf[9598..]);
    let d = &m.decks[0];
    assert!(!d.playing && d.locked);
    assert_eq!(d.rate, 1.5);
    assert!((d.pos - 3600.).abs() < 1e-6);
    assert!(buf[0] > 0.2 && buf[9598].abs() < 1e-6);
    m.render(&mut buf);
    assert!(buf.iter().all(|x| *x == 0.));
}

#[tokio::test]
async fn reverb_preserves_the_tail_across_blocks_and_clears_on_seek_and_bypass() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = with_lab(dir.path());
    let mut dj = Dj::with_filters("lab", amp_lab_dsp::deck_filters);
    {
        let mut m = dj.mixer.lock().unwrap();
        m.cross = -1.;
        let mut audio = tone(0);
        Arc::make_mut(&mut audio.samples).fill(0.);
        Arc::make_mut(&mut audio.samples)[..2].copy_from_slice(&[0.5, -0.25]);
        m.decks[0].load(audio);
        m.decks[0].playing = true;
    }
    let set = |ms, mix| {
        request(
            false,
            "set_reverb",
            json!({"deck":"a","decay_ms":ms,"mix":mix}),
        )
    };
    dj.run(set(500, 0.5), &ctx).await.unwrap();
    for (ms, mix) in [(99, 1.), (5001, 1.), (100, -0.1), (500, 1.1)] {
        assert!(dj.run(set(ms, mix), &ctx).await.is_err());
    }
    let state = dj
        .run(request(false, "state", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(state["a"]["reverb_decay_ms"], 500);
    assert_eq!(state["b"]["reverb_mix"], 0.);
    let mut buf = vec![0.; 6000];
    {
        let mut m = dj.mixer.lock().unwrap();
        for part in buf.chunks_mut(74) {
            m.render(part);
        }
        for (idx, want) in [
            (0, 0.25),
            (1, -0.125),
            (1187 * 2, 0.125),
            (1429 * 2 + 1, -0.0625),
        ] {
            assert!((buf[idx] - want).abs() < 1e-6);
        }
        m.decks[0].seek(5000.);
        m.render(&mut buf);
        assert!(buf.iter().all(|s| *s == 0.));
        m.decks[0].seek(0.);
        m.render(&mut buf[..2]);
    }
    dj.run(set(500, 0.), &ctx).await.unwrap();
    dj.run(set(500, 1.), &ctx).await.unwrap();
    dj.mixer.lock().unwrap().render(&mut buf);
    // Bypassing reverb leaves the upstream EQ running with f32 rounding.
    assert!(buf.iter().all(|s| s.abs() < 1e-6));
}

#[tokio::test]
async fn brake_finishing_between_ticks_announces_the_stopped_deck_once() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    let mut dj = Dj::default();
    dj.start(ctx.clone()).await.unwrap();
    // On this single-thread runtime the mixer can finish before the clock first polls.
    {
        let mut mixer = dj.mixer.lock().unwrap();
        mixer.decks[0].load(tone(0));
        mixer.decks[0].playing = true;
    }
    dj.run(
        request(false, "brake", json!({"deck":"a","duration_ms":10})),
        &ctx,
    )
    .await
    .unwrap();
    dj.mixer.lock().unwrap().render(&mut [0.; 960]);
    tokio::time::sleep(Duration::from_millis(220)).await;
    dj.stop().await;
    let events = core.events.lock().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].data["a"]["playing"], true);
    assert_eq!(events[1].topic, "dj.decks");
    assert_eq!(events[1].data["a"]["playing"], false);
    assert_eq!(events[1].data["a"]["brake_remaining_ms"], 0);
}

#[tokio::test]
async fn filters_cover_lab_without_taking_over_the_mix() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = with_lab(dir.path());
    let mut dj = Dj::with_filters("lab", amp_lab_dsp::deck_filters);
    dj.mixer.lock().unwrap().manual = false;
    let filters = dj
        .run(request(false, "filters", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(
        filters,
        json!([
            "set_eq",
            "set_filter",
            "set_auto_tune",
            "set_robot",
            "set_lofi",
            "set_flanger",
            "set_echo",
            "set_reverb",
            "brake"
        ])
    );
    assert!(!dj.mixer.lock().unwrap().manual);
    {
        let mut m = dj.mixer.lock().unwrap();
        m.cross = -1.;
        m.decks[0].load(tone(0));
        m.decks[0].playing = true;
    }
    dj.run(
        request(false, "set_auto_tune", json!({"deck":"a","strength":1})),
        &ctx,
    )
    .await
    .unwrap();
    let state = dj
        .run(request(false, "state", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(state["a"]["auto_tune_key"], "8A");
    assert_eq!(state["a"]["auto_tune_strength"], 1.);
    assert_eq!(state["b"]["auto_tune_strength"], 0.);
    dj.run(
        request(false, "set_auto_tune", json!({"deck":"a","strength":0})),
        &ctx,
    )
    .await
    .unwrap();
    for (value, hz, max) in [(-1., 80., 0.07), (1., 12000., 0.01), (0., 20000., 0.31)] {
        dj.run(
            request(false, "set_filter", json!({"deck":"a","filter":value})),
            &ctx,
        )
        .await
        .unwrap();
        let state = dj
            .run(request(false, "state", json!({})), &ctx)
            .await
            .unwrap();
        assert_eq!(state["a"]["filter_hz"], hz);
        assert_eq!(state["a"]["filter_high_pass"], value > 0.);
        assert_eq!(state["b"]["filter_hz"], 20000.);
        let mut buf = [0f32; 9600];
        dj.mixer.lock().unwrap().render(&mut buf);
        let peak = buf[4800..].iter().map(|s| s.abs()).fold(0f32, f32::max);
        assert!(peak < max && peak > 0.001, "{value}: {peak}");
        if value == 0. {
            assert!(peak > 0.29);
        }
    }
    for p in [
        json!({"deck":"a","filter":1.1}),
        json!({"deck":"a","filter":1,"hz":80}),
    ] {
        assert!(dj.run(request(false, "set_filter", p), &ctx).await.is_err());
    }
    dj.run(
        request(false, "set_filter", json!({"deck":"a","hz":500})),
        &ctx,
    )
    .await
    .unwrap();
    assert_eq!(dj.mixer.lock().unwrap().decks[0].hz, 500.);
}

fn with_lab(dir: &std::path::Path) -> Ctx {
    let core = Arc::new(FakeCore::default());
    core.replies.lock().unwrap().insert(
        "lab.filters".into(),
        Outcome::Ok(json!([
            "set_auto_tune",
            "set_robot",
            "set_lofi",
            "set_flanger",
            "set_reverb"
        ])),
    );
    core.ctx("dj".parse().unwrap(), dir.into())
}
#[tokio::test]
async fn dj_alone_keeps_normal_filters_and_rejects_lab_effects() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    let mut dj = Dj::default();
    assert_eq!(
        dj.run(request(false, "filters", json!({})), &ctx)
            .await
            .unwrap(),
        json!(BASIC_FILTERS)
    );
    dj.run(
        request(
            false,
            "set_echo",
            json!({"deck":"a","delay_ms":100,"feedback":0.1,"mix":0.5}),
        ),
        &ctx,
    )
    .await
    .unwrap();
    for method in FILTERS.into_iter().filter(|m| !BASIC_FILTERS.contains(m)) {
        assert_eq!(
            dj.run(request(false, method, json!({})), &ctx)
                .await
                .unwrap_err()
                .code,
            ErrorCode::NotInstalled
        );
    }
}

#[tokio::test]
async fn basic_stems_mix_in_dj_without_lab() {
    let file = amp_pcm::tone();
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":file.path()})),
    );
    let mut dj = Dj::default();
    for (three, custom) in [(false, false), (true, false), (true, true)] {
        let mut p = json!({"deck":"a","song":"original"});
        let mut gains = json!({"deck":"a","vocals":0,"backing":0});
        if custom {
            p["vocals"] = json!("vocals");
            p["drums"] = json!("drums");
        }
        if three {
            gains["drums"] = json!(1);
        }
        dj.run(request(false, "load_stems", p), &ctx).await.unwrap();
        dj.run(request(false, "set_stem_gains", gains), &ctx)
            .await
            .unwrap();
        let mut mixer = dj.mixer.lock().unwrap();
        assert_eq!(
            mixer.decks[0].state().stem_gains.len(),
            if three { 3 } else { 2 }
        );
        mixer.decks[0].playing = true;
        mixer.cross = -1.;
        let mut buf = [0.; 4096];
        mixer.render(&mut buf);
        assert_eq!(buf.iter().any(|s| s.abs() > 0.001), three);
    }
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.engine.as_str() == "library")
    );
}

#[tokio::test]
async fn headphone_cue_is_independent_and_focus_resume_restores_only_active_voices() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = Arc::new(FakeCore::default()).ctx("dj".parse().unwrap(), dir.path().into());
    let mut dj = Dj::default();
    dj.open("null".into(), true).unwrap();
    {
        let mut mixer = dj.mixer.lock().unwrap();
        mixer.decks[0].load(tone(0));
        mixer.decks[0].playing = true;
        mixer.decks[1].load(tone(1));
    }
    dj.run(request(false, "cue", json!({"deck":"b","index":0})), &ctx)
        .await
        .unwrap();
    {
        let mut mixer = dj.mixer.lock().unwrap();
        let mut preview = dj.preview.lock().unwrap();
        assert!(Arc::ptr_eq(
            &mixer.decks[1].audio.as_ref().unwrap().samples,
            &preview.audio.as_ref().unwrap().samples
        ));
        preview.seek(0.);
        let mut mix = [0.; 480];
        let mut phones = [0.; 480];
        mixer.render(&mut mix);
        mixer::preview_block(&mut preview, &mut phones);
        assert!(mix.as_chunks::<2>().0.iter().any(|p| p[0] != 0.));
        assert!(mix.as_chunks::<2>().0.iter().all(|p| p[1] == 0.));
        assert!(phones.as_chunks::<2>().0.iter().any(|p| p[1] != 0.));
        assert!(phones.as_chunks::<2>().0.iter().all(|p| p[0] == 0.));
    }
    for (action, playing) in [
        ("pause", false),
        ("pause", false),
        ("play", true),
        ("stop", false),
        ("play", false),
    ] {
        dj.run(
            request(false, "media_transport", json!({"action":action})),
            &ctx,
        )
        .await
        .unwrap();
        let mixer = dj.mixer.lock().unwrap();
        assert_eq!(mixer.decks[0].playing, playing);
        assert!(!mixer.decks[1].playing);
        assert_eq!(dj.preview.lock().unwrap().playing, playing);
    }
}

#[tokio::test]
async fn outside_load_uses_empty_then_off_air_or_explicit_deck() {
    let file = amp_pcm::tone();
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    let mut dj = Dj::default();
    let load = |deck: &str| request(false, "load_file", json!({"path":file.path(),"deck":deck}));
    for expected in ["A", "B"] {
        assert_eq!(dj.run(load("empty"), &ctx).await.unwrap()["deck"], expected);
    }
    {
        let mut m = dj.mixer.lock().unwrap();
        for d in &mut m.decks {
            d.playing = true;
        }
    }
    assert_eq!(
        dj.run(load("empty"), &ctx).await.unwrap_err().code,
        ErrorCode::Busy
    );
    assert_eq!(dj.run(load("A"), &ctx).await.unwrap()["deck"], "A");
    dj.mixer.lock().unwrap().cross = 1.;
    assert_eq!(dj.run(load("empty"), &ctx).await.unwrap()["deck"], "A");
}

#[test]
fn automatic_headphones_share_the_mix_at_the_selected_level_when_no_device_is_available() {
    let mut dj = Dj::default();
    dj.auto_phones(&output::Devices::default());
    assert!(dj.bus.shared.load(Ordering::Acquire));
    let mut voice = Voice::default();
    voice.load(tone(1));
    voice.playing = true;
    dj.bus.level.store(0.25f32.to_bits(), Ordering::Relaxed);
    let mut mixed = [0.4, 0.1];
    dj.bus.render(&mut voice, &mut mixed, true);
    assert_eq!(mixed[0], 0.4);
    assert!((mixed[1] - 0.175).abs() < 1e-5);
    voice.seek(0.);
    dj.bus.render(&mut voice, &mut mixed, false);
    assert_eq!(mixed[0], 0.);
    assert!((mixed[1] - 0.075).abs() < 1e-5);
}

#[tokio::test]
async fn lab_bass_only_uses_local_prepared_set() {
    let tone = amp_pcm::tone();
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    let mut dj = Dj::default();
    let p = json!({"deck":"a","song":"s","prepared":true});
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":tone.path()})),
    );
    assert!(
        dj.run(request(false, "load_stems", p.clone()), &ctx)
            .await
            .is_err()
    );
    core.replies.lock().unwrap().insert("library.song".into(),Outcome::Ok(json!({"path":tone.path(),"lab_stems":{"vocals":tone.path(),"drums":tone.path(),"bass":tone.path(),"melody":tone.path()}})));
    dj.run(request(false, "load_stems", p), &ctx).await.unwrap();
    dj.run(
        request(
            false,
            "set_stem_gains",
            json!({"deck":"a","vocals":0,"drums":0,"backing":0,"bass":1}),
        ),
        &ctx,
    )
    .await
    .unwrap();
    let mut mixer = dj.mixer.lock().unwrap();
    assert_eq!(mixer.decks[0].state().stem_gains, vec![0., 0., 0., 1.]);
    mixer.decks[0].playing = true;
    mixer.cross = -1.;
    let mut buf = [0.; 4096];
    mixer.render(&mut buf);
    assert!(buf.iter().any(|s| s.abs() > 0.001));
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.method == "song")
    );
}

#[test]
fn prepared_blends_duck_only_during_overlap_and_require_both_stems() {
    for (blend, both, outgoing, incoming) in [
        ("festival", true, false, false),
        ("mashup", true, true, false),
        ("steady", true, true, true),
        ("festival", false, true, true),
    ] {
        let mut m = Mixer::default();
        for (i, deck) in m.decks.iter_mut().enumerate() {
            let mut audio = tone(i);
            if both || i == 0 {
                audio.parts = Some(mixer::Parts {
                    vocals: Some(audio.samples.clone()),
                    drums: None,
                    bass: None,
                    three: false,
                    gains: [1.; 4],
                });
            }
            deck.load(audio);
        }
        m.decks[0].playing = true;
        m.schedule(
            Transition {
                deck: Deck::B,
                at_seconds: 0.,
                duration: 0.5,
                cue_seconds: 0.,
                filter: TransitionFilter::Off,
            },
            blend,
        )
        .unwrap();
        let mut buf = vec![0.; 24000];
        m.render(&mut buf);
        let present = |i| {
            buf[22000..]
                .as_chunks::<2>()
                .0
                .iter()
                .any(|p| f32::abs(p[i]) > 0.001)
        };
        assert_eq!(
            (present(0), present(1)),
            (outgoing, incoming),
            "{blend} both={both}"
        );
        m.render(&mut buf);
        assert!(!m.transitioning());
        assert!(buf[22000..].iter().any(|x| x.abs() > 0.05));
        for d in &m.decks {
            if let Some(parts) = &d.audio.as_ref().unwrap().parts {
                assert_eq!(parts.gains, [1.; 4]);
            }
        }
    }
}

#[tokio::test]
async fn auto_stems_optional_and_manual_dismissal_requires_matching_song() {
    let file = amp_pcm::tone();
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("dj".parse().unwrap(), dir.path().into());
    let mut dj = Dj::default();
    dj.run(request(true, "set_auto", json!({"on":true})), &ctx)
        .await
        .unwrap();
    for (path, ready) in [
        (dir.path().join("missing.wav"), false),
        (file.path().to_owned(), true),
    ] {
        core.replies.lock().unwrap().insert(
            "library.song".into(),
            Outcome::Ok(json!({"path":file.path(),"lab_stems":{"vocals":path}})),
        );
        dj.run(
            request(
                true,
                "load",
                json!({"deck":"a","song":"one","prepare_vocals":true}),
            ),
            &ctx,
        )
        .await
        .unwrap();
        assert_eq!(
            dj.mixer.lock().unwrap().decks[0]
                .audio
                .as_ref()
                .unwrap()
                .parts
                .is_some(),
            ready
        );
    }
    let dismiss = |song: &str| {
        request(
            false,
            "pause",
            json!({"deck":"a","dismiss":true,"song":song}),
        )
    };
    assert!(dj.run(dismiss("one"), &ctx).await.is_err());
    dj.run(request(true, "set_auto", json!({"on":false})), &ctx)
        .await
        .unwrap();
    assert!(dj.run(dismiss("stale"), &ctx).await.is_err());
    dj.run(dismiss("one"), &ctx).await.unwrap();
    assert!(dj.mixer.lock().unwrap().decks[0].audio.is_none());
}

#[test]
fn opening_cue_uses_ready_audio_only() {
    let mut voice = Voice::default();
    voice.load(tone(0));
    voice.start_at(0.5);
    assert_eq!(voice.pos, RATE / 2.);
    for late in [1.99, 2., -1., f64::NAN] {
        voice.start_at(late);
        assert_eq!(voice.pos, 0.);
    }
    voice.audio.as_mut().unwrap().cues = vec![(2, 0.5), (1, 0.25), (3, 1.5)];
    voice.start_at(1.99);
    assert_eq!(voice.pos, RATE / 2.);
}

#[test]
fn shortened_incoming_track_falls_back_to_start_when_cue_is_gone() {
    let mut m = Mixer::default();
    m.decks[0].load(tone(0));
    m.decks[1].load(tone(1));
    m.decks[0].playing = true;
    m.schedule(
        Transition {
            deck: Deck::B,
            at_seconds: 0.,
            duration: 0.1,
            cue_seconds: 1.,
            filter: TransitionFilter::Off,
        },
        "festival",
    )
    .unwrap();
    m.decks[1].audio.as_mut().unwrap().samples = Arc::new(vec![0.; 4096]);
    m.render(&mut [0.; 512]);
    assert!(m.decks[1].playing);
    assert_eq!(m.decks[1].pos, 256.);
}
