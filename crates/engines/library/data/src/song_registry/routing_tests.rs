//! Fixture-only format-3 activation. Production adoption is not exposed here.
use super::*;
use crate::{Preparation, coordination, preparation};
use serde_json::Value;
use std::{fs, time::Duration};

fn fixture(count: u8) -> (tempfile::TempDir, Vec<(PathBuf, Vec<u8>)>) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    coordination::library_id(&root).unwrap();
    let mut originals = Vec::new();
    for i in 0..count {
        let relative = PathBuf::from(format!("song-{i}.wav"));
        fs::write(root.join(&relative), [i]).unwrap();
        let p = Preparation {
            cue_in: i as f64,
            manual_override: true,
            ..Default::default()
        };
        preparation::save(&root, &relative, &p).unwrap();
        let document = preparation::portable(&root.join(relative));
        originals.push((document.clone(), fs::read(document).unwrap()));
    }
    let migration = prepare_scan(&root, |_| Ok(()))
        .unwrap()
        .into_preparation_migration("fixture")
        .unwrap();
    for record in migration.records() {
        let record = record.unwrap();
        let target = prepared_song::document(&root, record.song_id()).unwrap();
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        coordination::atomic_write(&target, record.value()).unwrap();
    }
    publish(&root, &load(&root).unwrap(), migration.registry()).unwrap();
    let file = root.join("ampdj/library.json");
    let mut marker: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    marker["version"] = 3.into();
    marker["preparation"] = "song-id".into();
    marker["store"] = "json".into();
    fs::write(file, serde_json::to_vec(&marker).unwrap()).unwrap();
    assert!(uses_registered_preparation(&root).unwrap());
    coordination::library_id(&root).unwrap();
    (temp, originals)
}
#[test]
fn normal_reader_and_guarded_writer_follow_twenty_registered_moves() {
    let (temp, originals) = fixture(20);
    let root = temp.path().canonicalize().unwrap();
    let base = load(&root).unwrap();
    fs::create_dir(root.join("moved")).unwrap();
    let mut observations = Vec::new();
    for i in 0..20 {
        let from = root.join(format!("song-{i}.wav"));
        let relative = format!("moved/renamed-{i}.wav");
        fs::rename(&from, root.join(&relative)).unwrap();
        observations.push(Observation {
            path: relative,
            sha256: preparation::fingerprint(&root.join(format!("moved/renamed-{i}.wav"))).unwrap(),
        });
    }
    let next = base.registry().reconcile(&observations).unwrap();
    publish(&root, &base, &next).unwrap();
    for (i, observation) in observations.iter().enumerate() {
        let audio = root.join(&observation.path);
        let (mut p, revision) = preparation::load_with_revision(&audio).unwrap();
        let id = registered_id(&p).unwrap().to_owned();
        assert_eq!(p.cue_in, i as f64);
        p.cue_in += 0.25;
        preparation::save_if_unchanged(
            &root,
            Path::new(&observation.path),
            &p,
            revision.as_deref(),
        )
        .unwrap();
        let saved = preparation::load(&audio).unwrap();
        assert_eq!(registered_id(&saved), Some(id.as_str()));
        assert_eq!(saved.cue_in, i as f64 + 0.25);
        assert_eq!(fs::read(&audio).unwrap(), [i as u8]);
        assert!(!preparation::portable(&audio).exists());
    }
    for (path, bytes) in originals {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}
#[test]
fn missing_id_record_replacement_audio_and_rebinding_never_read_or_write_legacy_cues() {
    for failure in ["missing", "audio", "id", "hash", "format"] {
        let (temp, originals) = fixture(2);
        let root = temp.path().canonicalize().unwrap();
        let relative = Path::new("song-0.wav");
        let audio = root.join(relative);
        let (mut p, revision) = preparation::load_with_revision(&audio).unwrap();
        let target = preparation::document(&audio).unwrap();
        let before = fs::read(&target).unwrap();
        match failure {
            "missing" => fs::remove_file(&target).unwrap(),
            "audio" => fs::write(&audio, [99]).unwrap(),
            "id" => {
                let other = preparation::load(&root.join("song-1.wav")).unwrap();
                p.extensions
                    .insert(ID_FIELD.into(), registered_id(&other).unwrap().into());
            }
            "hash" => p.source_sha256 = None,
            "format" => {
                let marker = root.join("ampdj/library.json");
                let mut v: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
                v["preparation"] = "path".into();
                fs::write(marker, serde_json::to_vec(&v).unwrap()).unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            preparation::save_if_unchanged(&root, relative, &p, revision.as_deref()).is_err(),
            "{failure}"
        );
        if matches!(failure, "missing" | "audio" | "format") {
            assert!(preparation::load(&audio).is_err(), "{failure}");
        }
        if failure != "missing" {
            assert_eq!(fs::read(target).unwrap(), before);
        }
        for (path, bytes) in originals {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }
}
#[test]
fn analysis_claim_and_protected_proposal_use_same_id_record_as_editor() {
    let (temp, originals) = fixture(1);
    let root = temp.path().canonicalize().unwrap();
    let relative = Path::new("song-0.wav");
    let audio = root.join(relative);
    let (mut automatic, revision) = preparation::load_with_revision(&audio).unwrap();
    let id = registered_id(&automatic).unwrap().to_owned();
    automatic.cue_in = 9.;
    automatic.bpm = Some(150.);
    let lease = match coordination::Lease::claim(
        &root,
        relative,
        crate::engine_api::JOB_TYPE,
        "worker",
        Duration::from_secs(60),
    )
    .unwrap()
    {
        coordination::Claimed::Owned(lease) => lease,
        _ => panic!("expected lease"),
    };
    preparation::publish_claimed(&root, relative, &automatic, revision.as_deref(), &lease).unwrap();
    let saved = preparation::load(&audio).unwrap();
    assert_eq!(saved.cue_in, 0.);
    assert_eq!(saved.bpm, None);
    assert_eq!(registered_id(&saved), Some(id.as_str()));
    assert_eq!(saved.extensions["analysis_recommendation"]["cue_in"], 9.);
    assert_eq!(saved.extensions["analysis_recommendation"]["bpm"], 150.);
    for (path, bytes) in originals {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}
#[test]
fn catalog_conversion_preserves_id_format_and_remains_the_only_authority() {
    let (temp, _) = fixture(1);
    let root = temp.path().canonicalize().unwrap();
    let audio = root.join("song-0.wav");
    crate::catalog_db::compact(&root).unwrap();
    let marker: Value =
        serde_json::from_slice(&fs::read(root.join("ampdj/library.json")).unwrap()).unwrap();
    assert_eq!(marker["version"], 3);
    assert_eq!(marker["preparation"], "song-id");
    assert_eq!(marker["store"], "catalog.ampdb");
    let (mut p, revision) = preparation::load_with_revision(&audio).unwrap();
    p.cue_in = 2.;
    preparation::save_if_unchanged(&root, Path::new("song-0.wav"), &p, revision.as_deref())
        .unwrap();
    assert_eq!(preparation::load(&audio).unwrap().cue_in, 2.);
    fs::rename(crate::catalog_db::path(&root), root.join("missing-catalog")).unwrap();
    assert!(preparation::load(&audio).is_err());
    assert!(coordination::library_id(&root).is_err());
    assert!(!crate::catalog_db::path(&root).exists());
}

#[test]
fn missing_identity_marker_cannot_reenroll_or_select_legacy_preparation() {
    for retain_registry in [true, false] {
        let (temp, originals) = fixture(1);
        let root = temp.path().canonicalize().unwrap();
        let audio = root.join("song-0.wav");
        let (prepared, revision) = preparation::load_with_revision(&audio).unwrap();
        let target = preparation::document(&audio).unwrap();
        let canonical = fs::read(&target).unwrap();
        fs::remove_file(root.join("ampdj/library.json")).unwrap();
        if !retain_registry {
            fs::remove_file(root.join("ampdj/song-registry.json")).unwrap();
        }
        assert!(
            preparation::load(&audio)
                .unwrap_err()
                .contains("identity is missing")
        );
        assert!(
            preparation::save_if_unchanged(
                &root,
                Path::new("song-0.wav"),
                &prepared,
                revision.as_deref()
            )
            .unwrap_err()
            .contains("identity is missing")
        );
        assert!(
            coordination::Lease::claim(
                &root,
                Path::new("song-0.wav"),
                crate::engine_api::JOB_TYPE,
                "worker",
                Duration::from_secs(60)
            )
            .is_err()
        );
        assert!(coordination::library_id(&root).is_err());
        assert!(!root.join("ampdj/library.json").exists());
        assert_eq!(fs::read(target).unwrap(), canonical);
        for (path, bytes) in originals {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }
}

#[test]
fn uncached_nested_audio_discovers_identity_loss_at_its_real_library_root() {
    let (source, _) = fixture(1);
    let source = source.path().canonicalize().unwrap();
    let fresh = tempfile::tempdir().unwrap();
    let root = fresh.path().canonicalize().unwrap();
    // Filesystem-only copy, intentionally no register/enroll/library_id call.
    fs::create_dir_all(root.join("subdir/.ampverse/tracks")).unwrap();
    fs::create_dir_all(root.join("ampdj/tracks/song-id")).unwrap();
    fs::copy(
        source.join("ampdj/song-registry.json"),
        root.join("ampdj/song-registry.json"),
    )
    .unwrap();
    for entry in fs::read_dir(source.join("ampdj/tracks/song-id")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(
            entry.path(),
            root.join("ampdj/tracks/song-id").join(entry.file_name()),
        )
        .unwrap();
    }
    let audio = root.join("subdir/song.wav");
    fs::write(&audio, [0]).unwrap();
    let legacy = root.join("subdir/.ampverse/tracks/song.wav.json");
    let bytes = serde_json::to_vec(&Preparation {
        cue_in: 42.,
        ..Default::default()
    })
    .unwrap();
    fs::write(&legacy, &bytes).unwrap();
    assert!(
        preparation::load(&audio)
            .unwrap_err()
            .contains("identity is missing")
    );
    assert_eq!(crate::storage::root_for(&audio), root);
    assert!(!root.join("ampdj/library.json").exists());
    assert!(!root.join("subdir/ampdj/library.json").exists());
    assert_eq!(fs::read(legacy).unwrap(), bytes);
}

#[test]
fn unadopted_export_remains_readable_when_identity_write_failed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir(root.join("ampdj")).unwrap();
    let marker = root.join("ampdj/library.json");
    let bytes = b"unrelated file must be kept";
    fs::write(&marker, bytes).unwrap();
    let audio = root.join("clip.wav");
    fs::write(&audio, b"local export").unwrap();
    assert!(!uses_registered_preparation(&root).unwrap());
    assert!(preparation::load_with_revision(&audio).unwrap().1.is_none());
    assert!(preparation::save(&root, Path::new("clip.wav"), &Preparation::default()).is_err());
    assert_eq!(fs::read(marker).unwrap(), bytes);
}

#[test]
fn library_scan_uses_id_cues_instead_of_retained_path_catalog_rows() {
    let (temp, _) = fixture(1);
    let root = temp.path().canonicalize().unwrap();
    let audio = root.join("song-0.wav");
    crate::catalog_db::compact(&root).unwrap();
    let (mut p, revision) = preparation::load_with_revision(&audio).unwrap();
    let id = registered_id(&p).unwrap().to_owned();
    p.cue_in = 13.;
    preparation::save_if_unchanged(&root, Path::new("song-0.wav"), &p, revision.as_deref())
        .unwrap();
    let legacy = crate::catalog_db::read(&preparation::portable(&audio))
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&legacy).unwrap()["cue_in"],
        0.
    );
    let library = crate::scan(&root).unwrap();
    assert_eq!(library.tracks.len(), 1);
    assert_eq!(library.tracks[0].preparation.cue_in, 13.);
    assert_eq!(
        registered_id(&library.tracks[0].preparation),
        Some(id.as_str())
    );
}

#[test]
fn optional_proposals_preserve_registered_preparation_without_legacy_fallback() {
    for missing in [false, true] {
        let (temp, originals) = fixture(1);
        let root = temp.path().canonicalize().unwrap();
        let rel = Path::new("song-0.wav");
        let audio = root.join(rel);
        let (mut initial, bytes) = preparation::load_with_revision(&audio).unwrap();
        initial.manual_override = false;
        preparation::save_if_unchanged(&root, rel, &initial, bytes.as_deref()).unwrap();
        let (base, bytes) = preparation::load_with_revision(&audio).unwrap();
        let mut proposed = base.clone();
        proposed.bpm = Some(128.);
        let lease = match coordination::Lease::claim(
            &root,
            rel,
            "structure-proposal-1",
            "worker",
            Duration::from_secs(30),
        )
        .unwrap()
        {
            coordination::Claimed::Owned(lease) => lease,
            _ => panic!("expected optional lease"),
        };
        let record = preparation::document(&audio).unwrap();
        if missing {
            fs::remove_file(&record).unwrap();
        }
        let result =
            preparation::publish_proposal_claimed(&root, rel, &proposed, bytes.as_deref(), &lease);
        if missing {
            assert!(result.is_err());
            assert!(!record.exists());
        } else {
            result.unwrap();
            let saved = preparation::load(&audio).unwrap();
            assert_eq!(saved.bpm, base.bpm);
            assert_eq!(registered_id(&saved), registered_id(&base));
            assert_eq!(
                saved.extensions["analysis_proposals"]
                    .as_object()
                    .unwrap()
                    .len(),
                1
            );
        }
        for (path, original) in originals {
            assert_eq!(fs::read(path).unwrap(), original);
        }
        assert_eq!(fs::read(audio).unwrap(), [0]);
    }
}
