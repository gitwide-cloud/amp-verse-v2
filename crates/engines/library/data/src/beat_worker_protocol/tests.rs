use super::*;
use serde_json::{Value, json};
fn fixtures() -> Vec<Value> {
    serde_json::from_str(include_str!("generated-worker-responses.json")).unwrap()
}
fn expected(value: &Value) -> Expected {
    Expected {
        job: JobIdentity {
            job_id: "a".repeat(32),
            source_sha256: value["source_sha256"].as_str().unwrap().into(),
            pack_sha256: "4a474f90f992e54142714b4a0a812d638bb0a8da48d26e99d438c5a9ba2c34f5".into(),
            base_revision_sha256: value["base_revision_sha256"].as_str().unwrap().into(),
        },
        model: ModelIdentity {
            model_sha256: "d8ead5140562ac243a090537a27df03564dcfed15293372bba3b276c0065cab2".into(),
            runtime_sha256: "ad9665887025474170d3e71cd28021e7e811c5bf201bc365f953e34a2c4989cc"
                .into(),
        },
        samples: value["samples"].as_u64().unwrap() as usize,
        channels: value["channels"].as_u64().unwrap() as usize,
        memory_limit: MemoryLimit::LinuxAddressSpace,
    }
}
#[test]
fn captured_actual_worker_outputs_validate_without_promoting_confidence() {
    for value in fixtures() {
        let context = expected(&value);
        let result = validate(&serde_json::to_vec(&value).unwrap(), &context).unwrap();
        assert_eq!(result.proposal().unwrap(), value);
        assert!(!result.beats().is_empty());
        assert!(!result.downbeats().is_empty());
        assert_eq!(result.median_bpm(), value["median_bpm"].as_f64());
    }
}
#[test]
fn every_identity_component_is_bound_to_the_pending_job() {
    let original = fixtures().remove(0);
    let context = expected(&original);
    for field in [
        "job_id",
        "source_sha256",
        "pack_sha256",
        "base_revision_sha256",
        "model_sha256",
        "runtime_sha256",
        "engine",
        "operation",
    ] {
        let mut value = original.clone();
        value[field] = json!("f".repeat(if field == "job_id" { 32 } else { 64 }));
        assert!(
            validate(&serde_json::to_vec(&value).unwrap(), &context).is_err(),
            "{field}"
        );
    }
}
#[test]
fn invalid_geometry_telemetry_or_approval_never_validates() {
    let original = fixtures().remove(0);
    let context = expected(&original);
    for (field, replacement) in [
        ("protocol", json!(2)),
        ("provider", json!("cuda")),
        ("telemetry", json!(true)),
        ("samples", json!(1)),
        ("channels", json!(3)),
        ("duration", json!(100.)),
        ("frames", json!(1)),
        ("chunks", json!(3)),
        ("confidence", json!(0.95)),
        ("meter", json!(4)),
        ("reviewed", json!(true)),
        ("median_bpm", json!(123.)),
        ("memory_limit_mib", json!(0)),
        ("deadline_seconds", json!(200)),
        ("elapsed_seconds", json!(120.)),
        ("peak_rss_bytes", json!(0)),
        ("memory_limit_kind", json!("other")),
        ("unexpected", json!(true)),
        ("threads", json!({"intra":8,"inter":1})),
    ] {
        let mut value = original.clone();
        value[field] = replacement;
        assert!(
            validate(&serde_json::to_vec(&value).unwrap(), &context).is_err(),
            "{field}"
        );
    }
}
#[test]
fn unordered_duplicate_and_out_of_source_events_are_rejected() {
    let original = fixtures().remove(0);
    let context = expected(&original);
    for field in ["beats", "downbeats"] {
        for events in [
            json!([0.5, 0.5]),
            json!([1., 0.5]),
            json!([-0.1, 0.5]),
            json!([0., 10000.]),
            json!([null]),
        ] {
            let mut value = original.clone();
            value[field] = events;
            assert!(validate(&serde_json::to_vec(&value).unwrap(), &context).is_err());
        }
    }
}
#[test]
fn response_and_pending_context_have_hard_bounds() {
    let original = fixtures().remove(0);
    let mut context = expected(&original);
    assert!(validate(&vec![b' '; MAX_RESPONSE + 1], &context).is_err());
    assert!(validate(b"", &context).is_err());
    assert!(validate(br#"{"beats":[NaN]}"#, &context).is_err());
    let bytes = serde_json::to_vec(&original).unwrap();
    context.job.job_id = "a".repeat(31);
    assert!(validate(&bytes, &context).is_err());
    context = expected(&original);
    context.model.runtime_sha256 = "x".repeat(64);
    assert!(validate(&bytes, &context).is_err());
    context = expected(&original);
    context.samples = MAX_FRAMES * 441;
    assert!(validate(&bytes, &context).is_err());
}

#[test]
fn preview_preserves_variable_event_times_and_window_edges() {
    let preview=Preview::from_proposal(&json!({"duration":6.,"beats":[0.,0.5,1.03,1.61,2.25,2.96,3.7,4.5,5.4],"downbeats":[0.,2.25,5.4]})).unwrap();
    assert_eq!(preview.duration(), 6.);
    assert_eq!(preview.beat_count(), 9);
    assert_eq!(preview.downbeat_count(), 3);
    assert_eq!(preview.visible_beats(1., 3.), [1.03, 1.61, 2.25, 2.96]);
    assert_eq!(preview.visible_downbeats(2.25, 5.4), [2.25, 5.4]);
    assert!(preview.visible_beats(3., 1.).is_empty());
    assert!(preview.visible_beats(f64::NAN, 3.).is_empty());
    assert!(preview.visible_beats(0., f64::INFINITY).is_empty());
}
#[test]
fn preview_rejects_unbounded_or_invalid_metadata_before_rendering() {
    for beats in [
        json!([-0.1, 0.5]),
        json!([0.5, 0.5]),
        json!([0.6, 0.5]),
        json!([7.]),
        json!([null]),
        json!(["0.5"]),
        json!(
            (0..=MAX_FRAMES)
                .map(|i| i as f64 / MAX_FRAMES as f64)
                .collect::<Vec<_>>()
        ),
    ] {
        assert!(
            Preview::from_proposal(&json!({"duration":6.,"beats":beats,"downbeats":[]})).is_err()
        );
    }
    for duration in [json!(0.), json!(601.), json!(null)] {
        assert!(
            Preview::from_proposal(&json!({"duration":duration,"beats":[],"downbeats":[]}))
                .is_err()
        );
    }
    assert!(
        Preview::from_proposal(&json!({"duration":6.,"beats":[],"downbeats":[2.,1.]})).is_err()
    );
}
#[test]
fn silent_proposal_preview_does_not_invent_a_grid() {
    let preview =
        Preview::from_proposal(&json!({"duration":8.,"beats":[],"downbeats":[]})).unwrap();
    assert_eq!(preview.beat_count(), 0);
    assert_eq!(preview.downbeat_count(), 0);
    assert!(preview.visible_beats(0., 8.).is_empty());
    assert_eq!(preview.click(1.), 0.);
}

#[test]
fn suggestion_clicks_follow_irregular_events_without_an_invented_meter_or_tail() {
    let beats = [0.125, 0.43, 0.96, 1.49];
    let preview = Preview::from_proposal(&json!({
        "duration":2., "beats":beats, "downbeats":[0.125,0.96]
    }))
    .unwrap();
    for frame in 0..16000 {
        let seconds = frame as f64 / 8000.;
        let audible = beats
            .iter()
            .any(|beat| seconds >= *beat && seconds - beat < 0.02);
        if !audible {
            assert_eq!(preview.click(seconds), 0., "Unexpected click at {seconds}");
        }
    }
    let crossings = |event: f64| {
        let samples: Vec<_> = (1..159)
            .map(|i| preview.click(event + i as f64 / 8000.))
            .collect();
        assert!(samples.iter().any(|v| v.abs() > 0.05));
        samples
            .windows(2)
            .filter(|pair| pair[0].is_sign_positive() != pair[1].is_sign_positive())
            .count()
    };
    assert!(
        crossings(0.125) > crossings(0.43) + 15,
        "Only reported downbeats get the high accent"
    );
    assert_eq!(preview.click(f64::NAN), 0.);
    assert_eq!(preview.click(-1.), 0.);
    assert_eq!(preview.click(2.1), 0.);
}
