use super::*;
fn clicks(bpm: f64, bars: usize) -> Vec<f32> {
    let span = RATE * 60. / bpm;
    let mut pcm = vec![0.; (span * 4. * bars as f64).round() as usize];
    for i in 0..4 * bars {
        let at = (i as f64 * span).round() as usize;
        for n in 0..250 {
            pcm[at + n] = if i.is_multiple_of(4) { 0.95 } else { 0.45 }
                * (1. - n as f32 / 250.)
                * (0.055 * n as f32).sin();
        }
    }
    pcm
}
#[test]
fn click_downbeats() {
    for bpm in [90., 128., 174.] {
        let pcm = clicks(bpm, 8);
        let grid = grid::track(&pcm, None, &AtomicBool::new(false)).unwrap();
        assert!((grid.bpm - bpm).abs() < 0.5, "{bpm}: {}", grid.bpm);
        assert_eq!(grid.downbeats.len(), 8, "{bpm}: {:?}", grid.downbeats);
        for (i, t) in grid.downbeats.iter().enumerate() {
            assert!((t - i as f64 * 240. / bpm).abs() < 0.04, "{bpm}: {t}");
        }
    }
}
#[test]
fn optional_key_windows_cannot_discard_a_measured_grid() {
    let token = AtomicBool::new(false);
    let pcm = clicks(120., 4);
    let mut grid = grid::track(&pcm, Some(120.), &token).unwrap();
    // Below the key-window estimator's 40 BPM range.
    grid.bpm = 35.;
    let beats = grid.beats.clone();
    let result = structure::analyze(&pcm, grid, &json!({}), &token).unwrap();
    assert_eq!(result["bpm"], 35.);
    assert_eq!(result["beats"], json!(beats));
    assert!(result.get("sections").is_none());
    let grid = grid::track(&pcm, Some(120.), &token).unwrap();
    token.store(true, Ordering::Release);
    assert!(structure::analyze(&pcm, grid, &json!({}), &token).is_err());
}
#[test]
fn sixty_four_bars() {
    let mut pcm = clicks(120., 64);
    for (i, sample) in pcm.iter_mut().enumerate() {
        let bar = i / 22050;
        let (gain, hz) = match bar {
            0..16 => (0.13, 220.),
            16..24 => (0.2 + 0.045 * (bar - 16) as f32, 330.),
            24..40 => (0.68, 440.),
            40..48 => (0.08, 275.),
            _ => (0.23, 165.),
        };
        *sample =
            *sample * 0.35 + gain * (std::f32::consts::TAU * i as f32 * hz / RATE as f32).sin();
    }
    let token = AtomicBool::new(false);
    let grid = grid::track(&pcm, Some(120.), &token).unwrap();
    let result = structure::analyze(&pcm, grid, &json!({}), &token).unwrap();
    let sections = result["sections"].as_array().unwrap();
    assert_eq!(sections.len(), 5, "{sections:?}");
    for (s, (start, label)) in sections.iter().zip([
        (0., "intro"),
        (32., "build"),
        (48., "drop"),
        (80., "break"),
        (96., "outro"),
    ]) {
        assert!((s["start"].as_f64().unwrap() - start).abs() <= 2.);
        assert_eq!(s["label"], label, "{sections:?}");
    }
    assert!((result["mix_out"][0]["seconds"].as_f64().unwrap() - 96.).abs() <= 2.);
}
#[tokio::test]
async fn private_and_cancellable() {
    let root = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("deep".parse().unwrap(), root.path().into());
    let mut deep = Deep::default();
    let req = |name: &str, caller: &str| Request {
        id: 1,
        engine: "deep".parse().unwrap(),
        method: name.into(),
        params: json!({"id":"song"}),
        origin: Origin::Engine {
            engine: caller.parse().unwrap(),
        },
    };
    assert!(matches!(
        deep.handle(req("analyze", "player"), &ctx).await,
        Outcome::Error(ApiError {
            code: ErrorCode::Denied,
            ..
        })
    ));
    assert!(core.calls.lock().unwrap().is_empty());
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":root.path().join("missing.wav")})),
    );
    assert!(
        matches!(deep.handle(req("analyze","genius"),&ctx).await,Outcome::Ok(v) if v["pending"]==true)
    );
    assert!(
        matches!(deep.handle(req("cancel","genius"),&ctx).await,Outcome::Ok(v) if v["cancelled"]==true)
    );
    assert!(deep.job.is_none());
    assert!(check(&AtomicBool::new(true)).is_err());
}
