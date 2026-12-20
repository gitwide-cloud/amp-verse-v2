use super::*;
use crate::coordination::{Claimed, Lease};
use std::time::Duration;

fn claimed(root: &Path) -> Lease {
    match Lease::claim(
        root,
        Path::new("song.wav"),
        "structure-proposal-1",
        "worker",
        Duration::from_secs(30),
    )
    .unwrap()
    {
        Claimed::Owned(lease) => lease,
        _ => panic!("expected explicit structure lease"),
    }
}
fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("song.wav"), b"generated fixture audio").unwrap();
    let mut p = Preparation {
        bpm: Some(120.),
        beat_offset: Some(0.1),
        ..Default::default()
    };
    p.extensions.insert("energy".into(), serde_json::json!(0.4));
    save(root.path(), Path::new("song.wav"), &p).unwrap();
    root
}
fn candidate(audio: &Path, base: &Preparation) -> Preparation {
    let mut p = base.clone();
    p.bpm = Some(128.);
    p.beat_offset = Some(0.2);
    p.source_sha256 = Some(fingerprint(audio).unwrap());
    p.extensions.insert("energy".into(), serde_json::json!(0.8));
    p.extensions.insert(
        "structure_grid".into(),
        serde_json::json!({"beats":[0.2,0.66875],"reviewed":false}),
    );
    p
}
#[test]
fn proposal_only_preserves_active_unreviewed_and_reviewed_values() {
    for reviewed in [false, true] {
        let root = fixture();
        let audio = root.path().join("song.wav");
        if reviewed {
            let (mut p, bytes) = load_with_revision(&audio).unwrap();
            p.extensions
                .insert("grid_reviewed".into(), serde_json::json!(true));
            save_if_unchanged(root.path(), Path::new("song.wav"), &p, bytes.as_deref()).unwrap();
        }
        let (base, bytes) = load_with_revision(&audio).unwrap();
        let result = candidate(&audio, &base);
        let lease = claimed(root.path());
        publish_proposal_claimed(
            root.path(),
            Path::new("song.wav"),
            &result,
            bytes.as_deref(),
            &lease,
        )
        .unwrap();
        let mut saved = load(&audio).unwrap();
        let proposals = saved.extensions.remove("analysis_proposals").unwrap();
        saved.extensions.remove("analysis_recommendation");
        saved.extensions.remove("_amp_sync");
        let mut unchanged = base;
        unchanged.extensions.remove("_amp_sync");
        assert_eq!(
            saved, unchanged,
            "Even unreviewed active values must not be promoted"
        );
        let records = proposals.as_object().unwrap();
        assert_eq!(records.len(), 1);
        let record = records.values().next().unwrap();
        assert_eq!(record["analysis_type"], "structure-proposal-1");
        assert_eq!(record["proposal"]["bpm"], 128.);
        assert_eq!(record["proposal"]["structure_grid"]["reviewed"], false);
        assert!(record["proposal"].get("analysis_proposals").is_none());
        assert_eq!(fs::read(audio).unwrap(), b"generated fixture audio");
    }
}
#[test]
fn stale_proposal_snapshot_cannot_overwrite_concurrent_manual_edit() {
    let root = fixture();
    let rel = Path::new("song.wav");
    let audio = root.path().join(rel);
    let (mut manual, bytes) = load_with_revision(&audio).unwrap();
    let result = candidate(&audio, &manual);
    let lease = claimed(root.path());
    manual.cue_in = 2.;
    manual.manual_override = true;
    save_if_unchanged(root.path(), rel, &manual, bytes.as_deref()).unwrap();
    let after_edit = revision(&audio).unwrap();
    assert!(publish_proposal_claimed(root.path(), rel, &result, bytes.as_deref(), &lease).is_err());
    assert_eq!(revision(&audio).unwrap(), after_edit);
}
#[test]
fn proposal_requires_source_fingerprint_and_current_lease() {
    let root = fixture();
    let rel = Path::new("song.wav");
    let audio = root.path().join(rel);
    let (base, bytes) = load_with_revision(&audio).unwrap();
    let mut result = candidate(&audio, &base);
    let lease = claimed(root.path());
    result.source_sha256 = None;
    assert!(publish_proposal_claimed(root.path(), rel, &result, bytes.as_deref(), &lease).is_err());
    assert_eq!(revision(&audio), bytes);
    result.source_sha256 = Some(fingerprint(&audio).unwrap());
    lease.finish().unwrap();
    assert!(publish_proposal_claimed(root.path(), rel, &result, bytes.as_deref(), &lease).is_err());
    assert_eq!(revision(&audio), bytes);
}

#[test]
fn replaced_source_cannot_receive_a_proposal() {
    let root = fixture();
    let rel = Path::new("song.wav");
    let audio = root.path().join(rel);
    let (base, bytes) = load_with_revision(&audio).unwrap();
    let result = candidate(&audio, &base);
    let lease = claimed(root.path());
    fs::write(&audio, b"replacement fixture").unwrap();
    assert!(publish_proposal_claimed(root.path(), rel, &result, bytes.as_deref(), &lease).is_err());
    assert_eq!(revision(&audio), bytes);
    assert_eq!(fs::read(audio).unwrap(), b"replacement fixture");
}

#[test]
fn optional_proposal_cannot_complete_the_primary_heuristic_job() {
    let root = fixture();
    let rel = Path::new("song.wav");
    let audio = root.path().join(rel);
    let (base, bytes) = load_with_revision(&audio).unwrap();
    let result = candidate(&audio, &base);
    let lease = match Lease::claim(
        root.path(),
        rel,
        crate::engine_api::JOB_TYPE,
        "worker",
        Duration::from_secs(30),
    )
    .unwrap()
    {
        Claimed::Owned(lease) => lease,
        _ => panic!("expected primary lease"),
    };
    assert!(
        publish_proposal_claimed(root.path(), rel, &result, bytes.as_deref(), &lease)
            .unwrap_err()
            .contains("distinct analysis job")
    );
    assert_eq!(revision(&audio), bytes);
    lease.verify_locked().unwrap();
}
#[test]
fn new_optional_proposal_keeps_prior_proposals_and_recommendation() {
    let root = fixture();
    let rel = Path::new("song.wav");
    let audio = root.path().join(rel);
    let (mut base, bytes) = load_with_revision(&audio).unwrap();
    base.extensions.insert(
        "analysis_proposals".into(),
        serde_json::json!({"prior":{"proposal":{"bpm":121.}}}),
    );
    base.extensions.insert(
        "analysis_recommendation".into(),
        serde_json::json!({"bpm":121.}),
    );
    save_if_unchanged(root.path(), rel, &base, bytes.as_deref()).unwrap();
    let (base, bytes) = load_with_revision(&audio).unwrap();
    let result = candidate(&audio, &base);
    let lease = claimed(root.path());
    publish_proposal_claimed(root.path(), rel, &result, bytes.as_deref(), &lease).unwrap();
    let saved = load(&audio).unwrap();
    let proposals = saved.extensions["analysis_proposals"].as_object().unwrap();
    assert_eq!(proposals.len(), 2);
    assert_eq!(
        proposals["prior"],
        base.extensions["analysis_proposals"]["prior"]
    );
    assert_eq!(
        saved.extensions["analysis_recommendation"],
        base.extensions["analysis_recommendation"]
    );
    let added = proposals.iter().find(|(key, _)| *key != "prior").unwrap().1;
    assert!(added["proposal"].get("analysis_proposals").is_none());
    assert!(added["proposal"].get("analysis_recommendation").is_none());
}

#[test]
fn cancelled_optional_result_never_publishes_or_completes_its_lease() {
    let root = fixture();
    let rel = Path::new("song.wav");
    let audio = root.path().join(rel);
    let (base, bytes) = load_with_revision(&audio).unwrap();
    let result = candidate(&audio, &base);
    let lease = claimed(root.path());
    let cancel = std::sync::atomic::AtomicBool::new(true);
    assert!(
        publish_proposal_claimed_cancellable(
            root.path(),
            rel,
            &result,
            bytes.as_deref(),
            &lease,
            &cancel
        )
        .is_err()
    );
    assert_eq!(revision(&audio), bytes);
    lease.verify_locked().unwrap();
}

#[test]
fn cancellation_at_commit_rolls_back_file_and_catalog_publication() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    struct ClearHook;
    impl Drop for ClearHook {
        fn drop(&mut self) {
            OPTIONAL_COMMIT_HOOK.with(|h| {
                h.borrow_mut().take();
            });
        }
    }
    for catalog in [false, true] {
        let root = fixture();
        if catalog {
            crate::catalog_db::compact(root.path()).unwrap();
        }
        let rel = Path::new("song.wav");
        let audio = root.path().join(rel);
        let (base, bytes) = load_with_revision(&audio).unwrap();
        let result = candidate(&audio, &base);
        let lease = claimed(root.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let fired = cancel.clone();
        let _clear = ClearHook;
        OPTIONAL_COMMIT_HOOK.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || fired.store(true, Ordering::Release)))
        });
        let error = publish_proposal_claimed_cancellable(
            root.path(),
            rel,
            &result,
            bytes.as_deref(),
            &lease,
            &cancel,
        )
        .unwrap_err();
        assert!(
            cancel.load(Ordering::Acquire),
            "Cancellation must arrive at the real commit callback"
        );
        assert!(error.contains("cancelled"));
        assert_eq!(revision(&audio), bytes);
        assert_eq!(load(&audio).unwrap(), base);
        lease.verify_locked().unwrap();
        assert_eq!(fs::read(audio).unwrap(), b"generated fixture audio");
    }
}
