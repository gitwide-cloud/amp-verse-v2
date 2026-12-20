use super::*;
use crate::{Preparation, preparation, song_registry};
use std::panic::{AssertUnwindSafe, catch_unwind};
fn fixture(
    catalog: bool,
    count: usize,
) -> (
    tempfile::TempDir,
    PreparationMigration,
    StagedMigration,
    Vec<(PathBuf, Vec<u8>)>,
) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    coordination::library_id(&root).unwrap();
    let mut originals = Vec::new();
    for i in 0..count {
        let path = PathBuf::from(format!("song-{i}.wav"));
        fs::write(root.join(&path), i.to_le_bytes()).unwrap();
        preparation::save(
            &root,
            &path,
            &Preparation {
                cue_in: i as f64 + 1.,
                manual_override: true,
                ..Default::default()
            },
        )
        .unwrap();
        let document = preparation::portable(&root.join(&path));
        originals.push((document.clone(), fs::read(document).unwrap()));
        originals.push((root.join(path), i.to_le_bytes().to_vec()));
    }
    if catalog {
        crate::catalog_db::compact(&root).unwrap();
    }
    let plan = song_registry::prepare_scan(&root, |_| Ok(()))
        .unwrap()
        .into_preparation_migration("test-device")
        .unwrap();
    let staged = plan.stage(|_| Ok(())).unwrap();
    (temp, plan, staged, originals)
}
fn originals_unchanged(plan: &PreparationMigration, originals: &[(PathBuf, Vec<u8>)]) {
    for (path, bytes) in originals {
        if path.extension().is_some_and(|e| e == "json") && plan.binding.catalog {
            let before: Value = serde_json::from_slice(bytes).unwrap();
            let current: Value =
                serde_json::from_slice(&crate::catalog_db::read(path).unwrap().unwrap()).unwrap();
            assert_eq!(current, before);
        } else {
            assert_eq!(fs::read(path).unwrap(), *bytes);
        }
    }
}
#[test]
fn activation_switches_twenty_normal_reads_and_edits_without_touching_originals() {
    for catalog in [false, true] {
        let (_temp, plan, staged, originals) = fixture(catalog, 20);
        staged.activate(&plan, |_| Ok(())).unwrap();
        assert!(prepared_song::uses_registered_preparation(plan.root()).unwrap());
        let library = crate::scan(plan.root()).unwrap();
        assert_eq!(library.tracks.len(), 20);
        for i in 0..20 {
            let path = PathBuf::from(format!("song-{i}.wav"));
            let (mut p, revision) =
                preparation::load_with_revision(&plan.root().join(&path)).unwrap();
            assert!(song_registry::registered_id(&p).is_some());
            assert_eq!(p.cue_in, i as f64 + 1.);
            p.cue_in += 0.25;
            preparation::save_if_unchanged(plan.root(), &path, &p, revision.as_deref()).unwrap();
            assert_eq!(
                preparation::load(&plan.root().join(path)).unwrap().cue_in,
                i as f64 + 1.25
            );
        }
        assert_eq!(
            recover_activation(plan.root()).unwrap(),
            ActivationRecovery::None
        );
        assert_eq!(
            preparation::load(&plan.root().join("song-0.wav"))
                .unwrap()
                .cue_in,
            1.25
        );
        originals_unchanged(&plan, &originals);
    }
}
#[test]
fn injected_failure_at_every_boundary_recovers_without_losing_preparation() {
    for catalog in [false, true] {
        for fail in [
            Step::Journal,
            Step::Fence,
            Step::Registry,
            Step::Commit,
            Step::Finished,
        ] {
            let (_temp, plan, staged, originals) = fixture(catalog, 2);
            let marker = fs::read(marker_file(plan.root())).unwrap();
            let result = staged.activate_checked(
                &plan,
                |_| Ok(()),
                |step| {
                    if step == fail {
                        Err("injected publication failure".into())
                    } else {
                        Ok(())
                    }
                },
            );
            let committed = matches!(fail, Step::Commit | Step::Finished);
            assert_eq!(result.is_ok(), committed, "{fail:?}");
            if committed {
                assert!(prepared_song::uses_registered_preparation(plan.root()).unwrap());
            } else {
                assert_eq!(fs::read(marker_file(plan.root())).unwrap(), marker);
                assert!(!registry_file(plan.root()).exists());
                assert_eq!(
                    recover_activation(plan.root()).unwrap(),
                    ActivationRecovery::None
                );
                assert_eq!(
                    preparation::load(&plan.root().join("song-0.wav"))
                        .unwrap()
                        .cue_in,
                    1.
                );
            }
            originals_unchanged(&plan, &originals);
        }
    }
}
#[test]
fn interrupted_process_state_can_be_recovered_and_retried() {
    for crash in [Step::Journal, Step::Fence, Step::Registry, Step::Commit] {
        let (_temp, plan, staged, originals) = fixture(true, 2);
        let marker = fs::read(marker_file(plan.root())).unwrap();
        let crashed = catch_unwind(AssertUnwindSafe(|| {
            staged.activate_checked(
                &plan,
                |_| Ok(()),
                |step| {
                    if step == crash {
                        panic!("simulated process stop");
                    }
                    Ok(())
                },
            )
        }));
        assert!(crashed.is_err());
        if matches!(crash, Step::Fence | Step::Registry) {
            assert!(coordination::library_id(plan.root()).is_err());
            assert!(preparation::load(&plan.root().join("song-0.wav")).is_err());
        }
        let outcome = recover_activation(plan.root()).unwrap();
        if crash == Step::Commit {
            assert_eq!(outcome, ActivationRecovery::Committed);
        } else {
            assert_eq!(outcome, ActivationRecovery::RolledBack);
            assert_eq!(fs::read(marker_file(plan.root())).unwrap(), marker);
            assert!(!registry_file(plan.root()).exists());
            staged.activate(&plan, |_| Ok(())).unwrap();
        }
        originals_unchanged(&plan, &originals);
    }
}
#[test]
fn unexpected_registry_state_is_never_overwritten_during_recovery() {
    let (_temp, plan, staged, _) = fixture(false, 2);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        staged.activate_checked(
            &plan,
            |_| Ok(()),
            |step| {
                if step == Step::Fence {
                    panic!("stop");
                }
                Ok(())
            },
        )
    }));
    let unrelated = b"unrelated data must remain";
    fs::write(registry_file(plan.root()), unrelated).unwrap();
    assert!(
        recover_activation(plan.root())
            .unwrap_err()
            .contains("Registry changed")
    );
    assert_eq!(fs::read(registry_file(plan.root())).unwrap(), unrelated);
    assert_eq!(
        parse(&fs::read_to_string(marker_file(plan.root())).unwrap()).unwrap()["version"],
        4
    );
}
#[test]
fn tampered_journal_cannot_restore_a_different_registry() {
    let (_temp, plan, staged, _) = fixture(true, 2);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        staged.activate_checked(
            &plan,
            |_| Ok(()),
            |step| {
                if step == Step::Registry {
                    panic!("stop");
                }
                Ok(())
            },
        )
    }));
    let before = fs::read(registry_file(plan.root())).unwrap();
    let mut journal: Journal =
        serde_json::from_slice(&fs::read(journal_file(plan.root())).unwrap()).unwrap();
    journal.original_registry = Some(journal.next_registry.clone());
    write_journal(plan.root(), &journal).unwrap();
    assert!(recover_activation(plan.root()).is_err());
    assert_eq!(fs::read(registry_file(plan.root())).unwrap(), before);
}
#[test]
fn cancellation_before_commit_does_not_publish_a_journal_or_change_authority() {
    for catalog in [false, true] {
        let (_temp, plan, staged, originals) = fixture(catalog, 2);
        let marker = fs::read(marker_file(plan.root())).unwrap();
        assert!(
            staged
                .activate(&plan, |_| Err("cancelled".into()))
                .unwrap_err()
                .contains("cancelled")
        );
        assert_eq!(fs::read(marker_file(plan.root())).unwrap(), marker);
        assert!(!journal_file(plan.root()).exists());
        assert!(!registry_file(plan.root()).exists());
        originals_unchanged(&plan, &originals);
    }
}

#[test]
fn tampered_rollback_status_does_not_hide_an_incomplete_fence() {
    for crash in [Step::Fence, Step::Registry] {
        let (_temp, plan, staged, _) = fixture(true, 2);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            staged.activate_checked(
                &plan,
                |_| Ok(()),
                |step| {
                    if step == crash {
                        panic!("stop");
                    }
                    Ok(())
                },
            )
        }));
        let marker = fs::read(marker_file(plan.root())).unwrap();
        let registry = read_optional(&registry_file(plan.root()), MAX_JOURNAL_BYTES).unwrap();
        let mut journal: Journal =
            serde_json::from_slice(&fs::read(journal_file(plan.root())).unwrap()).unwrap();
        journal.status = Status::RolledBack;
        write_journal(plan.root(), &journal).unwrap();
        assert!(
            recover_activation(plan.root())
                .unwrap_err()
                .contains("does not match restored")
        );
        assert_eq!(fs::read(marker_file(plan.root())).unwrap(), marker);
        assert_eq!(
            read_optional(&registry_file(plan.root()), MAX_JOURNAL_BYTES).unwrap(),
            registry
        );
    }
}
#[test]
fn stale_closed_journal_never_reverts_later_registry_edits() {
    let (_temp, plan, staged, _) = fixture(false, 2);
    assert!(
        staged
            .activate_checked(
                &plan,
                |_| Ok(()),
                |step| if step == Step::Fence {
                    Err("stop".into())
                } else {
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(!journal_file(plan.root()).exists());
    let history = fs::read_dir(plan.root().join("ampdj/identity-activation-history"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::copy(history, journal_file(plan.root())).unwrap();
    let changed = b"later metadata must remain";
    fs::write(registry_file(plan.root()), changed).unwrap();
    assert!(
        recover_activation(plan.root())
            .unwrap_err()
            .contains("does not match restored")
    );
    assert_eq!(fs::read(registry_file(plan.root())).unwrap(), changed);
}
fn raw_source(root: &Path, folder: &Path) {
    let value = serde_json::json!({"sources":[{"id":"extra","root":folder,"library_id":coordination::token(),"locations":{}}]});
    let target = root.join("ampdj/music-sources.json");
    if !crate::catalog_db::write(&target, &serde_json::to_vec(&value).unwrap()).unwrap() {
        fs::write(target, serde_json::to_vec(&value).unwrap()).unwrap();
    }
}
#[test]
fn source_added_after_preflight_or_during_commit_prevents_activation() {
    for catalog in [false, true] {
        for late in [false, true] {
            let (_temp, plan, staged, _) = fixture(catalog, 2);
            let source = tempfile::tempdir().unwrap();
            let marker = fs::read(marker_file(plan.root())).unwrap();
            let mut added = false;
            let result = if late {
                staged.activate_checked(
                    &plan,
                    |_| Ok(()),
                    |step| {
                        if step == Step::Registry {
                            raw_source(plan.root(), source.path());
                        }
                        Ok(())
                    },
                )
            } else {
                staged.activate(&plan, |_| {
                    if !added {
                        raw_source(plan.root(), source.path());
                        added = true;
                    }
                    Ok(())
                })
            };
            assert!(result.unwrap_err().contains("Additional-source"));
            assert_eq!(fs::read(marker_file(plan.root())).unwrap(), marker);
            assert!(!registry_file(plan.root()).exists());
            assert_eq!(crate::music_sources::list(plan.root()).unwrap().len(), 1);
        }
    }
}
#[test]
fn registered_source_writes_reject_external_enrollment_without_touching_the_new_root() {
    let (_temp, plan, staged, _) = fixture(true, 2);
    staged.activate(&plan, |_| Ok(())).unwrap();
    let source = tempfile::tempdir().unwrap();
    assert!(
        crate::music_sources::add(plan.root(), source.path())
            .unwrap_err()
            .contains("ownership migration")
    );
    assert!(!source.path().join("ampdj").exists());
    let target = plan.root().join("ampdj/music-sources.json");
    assert!(
        coordination::atomic_write(&target, &serde_json::json!({"sources":[{}]}))
            .unwrap_err()
            .contains("ownership migration")
    );
    assert!(crate::music_sources::list(plan.root()).unwrap().is_empty());
    assert!(
        crate::music_sources::add_file(plan.root(), &plan.root().join("song-0.wav"))
            .unwrap()
            .is_empty()
    );
}
#[test]
fn new_audio_arriving_after_review_requires_a_new_plan() {
    let (_temp, plan, staged, _) = fixture(false, 2);
    let marker = fs::read(marker_file(plan.root())).unwrap();
    fs::write(plan.root().join("new.wav"), b"new song").unwrap();
    assert!(
        staged
            .activate(&plan, |_| Ok(()))
            .unwrap_err()
            .contains("Music files changed")
    );
    assert_eq!(fs::read(marker_file(plan.root())).unwrap(), marker);
    assert!(!registry_file(plan.root()).exists());
    assert!(plan.root().join("new.wav").exists());
}
#[test]
fn existing_registry_and_identity_bytes_are_restored_exactly() {
    let (_temp, old, _, _) = fixture(false, 2);
    song_registry::publish(
        old.root(),
        &song_registry::load(old.root()).unwrap(),
        old.registry(),
    )
    .unwrap();
    let plan = song_registry::prepare_scan(old.root(), |_| Ok(()))
        .unwrap()
        .into_preparation_migration("test-device")
        .unwrap();
    let staged = plan.stage(|_| Ok(())).unwrap();
    let before = fs::read(registry_file(plan.root())).unwrap();
    let marker = fs::read(marker_file(plan.root())).unwrap();
    assert!(
        staged
            .activate_checked(
                &plan,
                |_| Ok(()),
                |step| if step == Step::Registry {
                    Err("stop".into())
                } else {
                    Ok(())
                }
            )
            .is_err()
    );
    assert_eq!(fs::read(registry_file(plan.root())).unwrap(), before);
    assert_eq!(fs::read(marker_file(plan.root())).unwrap(), marker);
    assert_eq!(
        recover_activation(plan.root()).unwrap(),
        ActivationRecovery::None
    );
}
#[test]
fn no_pending_recovery_is_read_only() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        recover_activation(root.path()).unwrap(),
        ActivationRecovery::None
    );
    assert!(!root.path().join("ampdj").exists());
}

#[test]
fn ordinary_library_scan_recovers_pending_transaction_and_preserves_committed_edits() {
    for catalog in [false, true] {
        for crash in [Step::Fence, Step::Registry, Step::Commit] {
            let (_temp, plan, staged, originals) = fixture(catalog, 2);
            let _ = catch_unwind(AssertUnwindSafe(|| {
                staged.activate_checked(
                    &plan,
                    |_| Ok(()),
                    |step| {
                        if step == crash {
                            panic!("process stop");
                        }
                        Ok(())
                    },
                )
            }));
            if crash == Step::Commit {
                let (mut p, revision) =
                    preparation::load_with_revision(&plan.root().join("song-0.wav")).unwrap();
                p.cue_in = 7.25;
                preparation::save_if_unchanged(
                    plan.root(),
                    Path::new("song-0.wav"),
                    &p,
                    revision.as_deref(),
                )
                .unwrap();
            }
            let library = crate::scan(plan.root()).unwrap();
            let first = library
                .tracks
                .iter()
                .find(|track| track.path == Path::new("song-0.wav"))
                .unwrap();
            assert_eq!(
                first.preparation.cue_in,
                if crash == Step::Commit { 7.25 } else { 1. }
            );
            assert_eq!(
                song_registry::registered_id(&first.preparation).is_some(),
                crash == Step::Commit
            );
            assert!(!journal_file(plan.root()).exists());
            originals_unchanged(&plan, &originals);
        }
    }
}

#[test]
fn committed_recovery_rejects_replaced_content_evidence_without_closing_journal() {
    for catalog in [false, true] {
        let (_temp, plan, staged, originals) = fixture(catalog, 2);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            staged.activate_checked(
                &plan,
                |_| Ok(()),
                |step| {
                    if step == Step::Commit {
                        panic!("process stop");
                    }
                    Ok(())
                },
            )
        }));
        let mut registry = song_registry::load(plan.root()).unwrap().registry().clone();
        registry.songs.values_mut().next().unwrap().sha256 = "a".repeat(64);
        registry.validate().unwrap();
        let changed = serde_json::to_vec(&registry).unwrap();
        fs::write(registry_file(plan.root()), &changed).unwrap();
        let journal = fs::read(journal_file(plan.root())).unwrap();
        assert!(
            recover_activation(plan.root())
                .unwrap_err()
                .contains("identity evidence")
        );
        assert_eq!(fs::read(registry_file(plan.root())).unwrap(), changed);
        assert_eq!(fs::read(journal_file(plan.root())).unwrap(), journal);
        originals_unchanged(&plan, &originals);
    }
}

#[test]
fn queued_source_writer_is_rejected_after_activation_commits() {
    for catalog in [false, true] {
        let (_temp, plan, staged, _) = fixture(catalog, 2);
        let mut writer = None;
        staged.activate_checked(&plan, |_| Ok(()), |step| {
            if step == Step::Registry {
                let root = plan.root().to_path_buf();
                let (started, ready) = std::sync::mpsc::channel();
                writer = Some(std::thread::spawn(move || {
                    started.send(()).unwrap();
                    coordination::atomic_write(&root.join("ampdj/music-sources.json"),
                        &serde_json::json!({"version":1,"sources":[{"id":"late","path":"late"}]}))
                }));
                ready.recv().unwrap();
            }
            Ok(())
        }).unwrap();
        assert!(
            writer
                .unwrap()
                .join()
                .unwrap()
                .unwrap_err()
                .contains("ownership migration")
        );
        assert!(crate::music_sources::list(plan.root()).unwrap().is_empty());
        assert_eq!(crate::scan(plan.root()).unwrap().tracks.len(), 2);
    }
}

#[test]
fn ordinary_rescan_relinks_twenty_external_moves_and_retained_references() {
    for catalog in [false, true] {
        let (_temp, plan, staged, originals) = fixture(catalog, 20);
        staged.activate(&plan, |_| Ok(())).unwrap();
        let initial = crate::scan(plan.root()).unwrap();
        let ids: Vec<_> = initial
            .tracks
            .iter()
            .map(|t| {
                song_registry::registered_id(&t.preparation)
                    .unwrap()
                    .to_owned()
            })
            .collect();
        fs::create_dir(plan.root().join("moved")).unwrap();
        for i in 0..20 {
            fs::rename(
                plan.root().join(format!("song-{i}.wav")),
                plan.root().join(format!("moved/renamed-{i}.wav")),
            )
            .unwrap();
        }
        let after = crate::scan(plan.root()).unwrap();
        assert_eq!(after.tracks.len(), 20);
        for track in &after.tracks {
            let id = song_registry::registered_id(&track.preparation).unwrap();
            assert!(ids.iter().any(|old| old == id));
            let i: usize = track
                .path
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap()
                .strip_prefix("renamed-")
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(track.preparation.cue_in, i as f64 + 1.);
            let reference = song_registry::Reference {
                owner: None,
                song_id: id.into(),
                relative_path: format!("song-{i}.wav"),
            };
            assert_eq!(
                reference
                    .resolve(song_registry::load(plan.root()).unwrap().registry())
                    .unwrap(),
                Some(track.path.to_str().unwrap().replace('\\', "/").as_str())
            );
        }
        assert_eq!(
            song_registry::load(plan.root())
                .unwrap()
                .registry()
                .songs
                .len(),
            20
        );
        for (path, bytes) in originals
            .iter()
            .filter(|(path, _)| path.extension().is_some_and(|x| x == "json"))
        {
            if !catalog {
                assert_eq!(fs::read(path).unwrap(), *bytes);
            }
        }
    }
}

#[test]
fn registered_rescan_enrolls_new_audio_but_does_not_hide_missing_preparation() {
    let (_temp, plan, staged, _) = fixture(false, 2);
    staged.activate(&plan, |_| Ok(())).unwrap();
    fs::write(plan.root().join("new.wav"), b"new audio").unwrap();
    let library = crate::scan(plan.root()).unwrap();
    assert_eq!(library.tracks.len(), 3);
    assert!(
        library
            .tracks
            .iter()
            .all(|t| song_registry::registered_id(&t.preparation).is_some())
    );
    fs::remove_file(plan.root().join("new.wav")).unwrap();
    crate::scan(plan.root()).unwrap();
    let registry = fs::read(registry_file(plan.root())).unwrap();
    let ledger = song_registry::load(plan.root()).unwrap();
    let id = ledger.registry().id_at("song-0.wav").unwrap();
    fs::remove_file(prepared_song::document(plan.root(), id).unwrap()).unwrap();
    fs::rename(
        plan.root().join("song-0.wav"),
        plan.root().join("renamed.wav"),
    )
    .unwrap();
    assert!(
        crate::scan(plan.root())
            .unwrap_err()
            .to_string()
            .contains("Missing ID preparation")
    );
    assert_eq!(fs::read(registry_file(plan.root())).unwrap(), registry);
}

#[test]
fn registered_rescan_checks_offline_canonical_preparation_before_publishing() {
    let (_temp, plan, staged, _) = fixture(false, 2);
    staged.activate(&plan, |_| Ok(())).unwrap();
    let before = fs::read(registry_file(plan.root())).unwrap();
    let registry = song_registry::load(plan.root()).unwrap();
    let id = registry.registry().id_at("song-0.wav").unwrap();
    fs::remove_file(plan.root().join("song-0.wav")).unwrap();
    fs::remove_file(prepared_song::document(plan.root(), id).unwrap()).unwrap();
    fs::rename(
        plan.root().join("song-1.wav"),
        plan.root().join("moved.wav"),
    )
    .unwrap();
    assert!(
        crate::scan(plan.root())
            .unwrap_err()
            .to_string()
            .contains("Missing ID preparation")
    );
    assert_eq!(fs::read(registry_file(plan.root())).unwrap(), before);
}

#[test]
fn new_content_and_reused_path_get_separate_id_preparation_without_overwriting_old_cues() {
    for catalog in [false, true] {
        let (_temp, plan, stage, originals) = fixture(catalog, 2);
        stage.activate(&plan, |_| Ok(())).unwrap();
        let original = song_registry::load(plan.root()).unwrap();
        let old_id = original.registry().id_at("song-0.wav").unwrap().to_owned();
        fs::rename(
            plan.root().join("song-0.wav"),
            plan.root().join("moved.wav"),
        )
        .unwrap();
        fs::write(plan.root().join("fresh.wav"), b"fresh audio").unwrap();
        let first = crate::scan(plan.root()).unwrap();
        assert_eq!(first.tracks.len(), 3);
        assert_eq!(
            crate::resolve(plan.root(), Path::new("song-0.wav")).unwrap(),
            plan.root().join("moved.wav")
        );
        // A former path still has old cue data. Never assign it to replacement bytes.
        fs::write(plan.root().join("song-0.wav"), b"replacement audio").unwrap();
        let before = fs::read(registry_file(plan.root())).unwrap();
        assert!(
            crate::scan(plan.root())
                .unwrap_err()
                .to_string()
                .contains("another song")
        );
        assert_eq!(fs::read(registry_file(plan.root())).unwrap(), before);
        assert_eq!(
            song_registry::load_preparation(
                plan.root(),
                &song_registry::Reference {
                    owner: None,
                    song_id: old_id,
                    relative_path: "song-0.wav".into()
                }
            )
            .unwrap()
            .preparation()
            .cue_in,
            1.
        );
        for (path, bytes) in originals
            .iter()
            .filter(|(p, _)| p.extension().is_some_and(|e| e == "json"))
        {
            if !catalog {
                assert_eq!(fs::read(path).unwrap(), *bytes);
            }
        }
    }
}

#[test]
fn smart_aliases_are_normalized_in_memory_without_rewriting_saved_rules() {
    let (_temp, plan, stage, _) = fixture(false, 2);
    stage.activate(&plan, |_| Ok(())).unwrap();
    let mut settings = crate::show::Settings::default();
    let ledger = song_registry::load(plan.root()).unwrap();
    let id = ledger.registry().id_at("song-0.wav").unwrap();
    let mut next = ledger.registry().clone();
    let alias = format!("song_{}", "a".repeat(64));
    next.songs
        .get_mut(id)
        .unwrap()
        .aliases
        .insert(alias.clone());
    song_registry::publish(plan.root(), &ledger, &next).unwrap();
    settings.playlists[0].allowed = vec![alias.clone()];
    settings.playlists[0].excluded = vec![alias.clone()];
    settings.playlists[0].preferred = vec![alias.clone()];
    settings.playlists[0].recognition_song = Some(alias);
    settings.save(plan.root()).unwrap();
    let path = plan.root().join("ampdj/smart-playlists.json");
    let raw = fs::read(&path).unwrap();
    let loaded = crate::show::Settings::load(plan.root()).unwrap();
    assert_eq!(loaded.playlists[0].allowed, vec![id.to_owned()]);
    assert_eq!(loaded.playlists[0].excluded, vec![id.to_owned()]);
    assert_eq!(loaded.playlists[0].preferred, vec![id.to_owned()]);
    assert_eq!(loaded.playlists[0].recognition_song.as_deref(), Some(id));
    assert_eq!(fs::read(path).unwrap(), raw);
}

#[test]
fn missing_active_ledger_never_reenrolls_audio_or_changes_canonical_cues() {
    for catalog in [false, true] {
        let (_temp, plan, stage, _) = fixture(catalog, 2);
        stage.activate(&plan, |_| Ok(())).unwrap();
        let ledger = song_registry::load(plan.root()).unwrap();
        let id = ledger.registry().id_at("song-0.wav").unwrap();
        let target = prepared_song::document(plan.root(), id).unwrap();
        let before = prepared_song::read_record(plan.root(), &target, catalog).unwrap();
        fs::remove_file(registry_file(plan.root())).unwrap();
        assert!(
            crate::scan(plan.root())
                .unwrap_err()
                .to_string()
                .contains("ledger is missing")
        );
        assert!(!registry_file(plan.root()).exists());
        assert_eq!(
            prepared_song::read_record(plan.root(), &target, catalog).unwrap(),
            before
        );
    }
}
#[test]
fn new_content_cannot_silently_replace_an_existing_preparation_id() {
    let (_temp, plan, stage, _) = fixture(false, 1);
    stage.activate(&plan, |_| Ok(())).unwrap();
    let ledger = song_registry::load(plan.root()).unwrap();
    let id = ledger.registry().id_at("song-0.wav").unwrap();
    let audio = plan.root().join("fresh.wav");
    fs::write(&audio, b"fresh content").unwrap();
    let mut p = Preparation {
        cue_in: 3.,
        source_sha256: Some(preparation::fingerprint(&audio).unwrap()),
        ..Default::default()
    };
    p.extensions
        .insert(song_registry::ID_FIELD.into(), id.into());
    fs::write(crate::sidecar(&audio), serde_json::to_vec(&p).unwrap()).unwrap();
    let before = fs::read(registry_file(plan.root())).unwrap();
    assert!(
        crate::scan(plan.root())
            .unwrap_err()
            .to_string()
            .contains("another permanent song ID")
    );
    assert_eq!(fs::read(registry_file(plan.root())).unwrap(), before);
}

#[test]
fn nested_library_owner_cannot_be_activated_as_main_root_preparation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    coordination::library_id(&root).unwrap();
    let nested = root.join("album");
    fs::create_dir(&nested).unwrap();
    coordination::library_id(&nested).unwrap();
    fs::write(root.join("outer.wav"), b"outer audio").unwrap();
    fs::write(nested.join("inner.wav"), b"inner audio").unwrap();
    preparation::save(
        &nested,
        Path::new("inner.wav"),
        &Preparation {
            manual_override: true,
            cue_in: 7.,
            ..Default::default()
        },
    )
    .unwrap();
    let prep = preparation::portable(&nested.join("inner.wav"));
    let original = fs::read(&prep).unwrap();
    let plan = song_registry::prepare_scan(&root, |_| Ok(()))
        .unwrap()
        .into_preparation_migration("test-device")
        .unwrap();
    let staged = plan.stage(|_| Ok(())).unwrap();
    let error = staged.activate(&plan, |_| Ok(())).unwrap_err();
    assert!(
        error.contains("Nested or foreign preparation ownership"),
        "{error}"
    );
    assert_eq!(fs::read(prep).unwrap(), original);
    assert_eq!(fs::read(nested.join("inner.wav")).unwrap(), b"inner audio");
    assert!(!root.join("ampdj/song-registry.json").exists());
    assert!(!root.join("ampdj/tracks/song-id").exists());
    assert!(!prepared_song::uses_registered_preparation(&root).unwrap());
}
#[test]
fn nested_owner_introduced_after_planning_rejects_the_stale_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    coordination::library_id(&root).unwrap();
    let nested = root.join("album");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("inner.wav"), b"inner audio").unwrap();
    let plan = song_registry::prepare_scan(&root, |_| Ok(()))
        .unwrap()
        .into_preparation_migration("test-device")
        .unwrap();
    let staged = plan.stage(|_| Ok(())).unwrap();
    coordination::library_id(&nested).unwrap();
    let error = staged.activate(&plan, |_| Ok(())).unwrap_err();
    assert!(error.contains("ownership changed"), "{error}");
    assert!(!root.join("ampdj/song-registry.json").exists());
    assert!(!root.join("ampdj/tracks/song-id").exists());
    assert_eq!(fs::read(nested.join("inner.wav")).unwrap(), b"inner audio");
}

#[test]
fn nested_owner_created_during_final_commit_is_rejected_and_recovered() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    coordination::library_id(&root).unwrap();
    let nested = root.join("album");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("inner.wav"), b"inner audio").unwrap();
    let plan = song_registry::prepare_scan(&root, |_| Ok(()))
        .unwrap()
        .into_preparation_migration("test-device")
        .unwrap();
    let staged = plan.stage(|_| Ok(())).unwrap();
    let error = staged
        .activate_checked(
            &plan,
            |_| Ok(()),
            |step| {
                if matches!(step, Step::Registry) {
                    coordination::library_id(&nested)?;
                }
                Ok(())
            },
        )
        .unwrap_err();
    assert!(error.contains("ownership changed"), "{error}");
    assert!(!prepared_song::uses_registered_preparation(&root).unwrap());
    assert!(!root.join("ampdj/song-registry.json").exists());
    assert_eq!(fs::read(nested.join("inner.wav")).unwrap(), b"inner audio");
    assert_eq!(recover_activation(&root).unwrap(), ActivationRecovery::None);
}
#[test]
fn activated_root_never_enrolls_an_independently_owned_nested_library() {
    for catalog in [false, true] {
        let (_temp, plan, staged, _originals) = fixture(catalog, 1);
        staged.activate(&plan, |_| Ok(())).unwrap();
        let root = plan.root();
        let before = fs::read(root.join("ampdj/song-registry.json")).unwrap();
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        coordination::library_id(&nested).unwrap();
        fs::write(nested.join("inner.wav"), b"nested own audio").unwrap();
        preparation::save(
            &nested,
            Path::new("inner.wav"),
            &Preparation {
                manual_override: true,
                cue_in: 9.,
                ..Default::default()
            },
        )
        .unwrap();
        let prep = preparation::portable(&nested.join("inner.wav"));
        let nested_before = fs::read(&prep).unwrap();
        let error = crate::scan(root).unwrap_err().to_string();
        assert!(
            error.contains("Nested or foreign preparation ownership"),
            "{error}"
        );
        assert_eq!(
            fs::read(root.join("ampdj/song-registry.json")).unwrap(),
            before
        );
        assert_eq!(fs::read(prep).unwrap(), nested_before);
        let foreign_id = song_registry::legacy_id("nested/inner.wav");
        let target = prepared_song::document(root, &foreign_id).unwrap();
        assert!(!target.exists());
        assert!(crate::catalog_db::read(&target).unwrap().is_none());
        assert_eq!(
            fs::read(nested.join("inner.wav")).unwrap(),
            b"nested own audio"
        );
    }
}

#[test]
fn offline_nested_preparation_never_becomes_parent_owned_on_activation() {
    for catalog in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        coordination::library_id(&root).unwrap();
        if catalog {
            crate::catalog_db::compact(&root).unwrap();
        }
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        coordination::library_id(&nested).unwrap();
        let audio = nested.join("missing.wav");
        fs::write(&audio, b"independently owned audio").unwrap();
        let sha256 = preparation::fingerprint(&audio).unwrap();
        preparation::save(
            &nested,
            Path::new("missing.wav"),
            &Preparation {
                manual_override: true,
                cue_in: 11.,
                source_sha256: Some(sha256.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        if catalog {
            crate::catalog_db::compact(&nested).unwrap();
        }
        let (_, original) = preparation::load_with_revision(&audio).unwrap();
        assert!(original.is_some());
        let registry = song_registry::Registry::default()
            .reconcile(&[song_registry::Observation {
                path: "nested/missing.wav".into(),
                sha256,
            }])
            .unwrap();
        song_registry::publish(&root, &song_registry::load(&root).unwrap(), &registry).unwrap();
        fs::remove_file(&audio).unwrap();
        let ledger = fs::read(registry_file(&root)).unwrap();
        let marker = fs::read(marker_file(&root)).unwrap();
        let plan = song_registry::prepare_scan(&root, |_| Ok(()))
            .unwrap()
            .into_preparation_migration("test-device")
            .unwrap();
        let staged = plan.stage(|_| Ok(())).unwrap();
        let error = staged.activate(&plan, |_| Ok(())).unwrap_err();
        assert!(
            error.contains("Nested or foreign preparation ownership"),
            "{error}"
        );
        assert_eq!(fs::read(registry_file(&root)).unwrap(), ledger);
        assert_eq!(fs::read(marker_file(&root)).unwrap(), marker);
        assert_eq!(preparation::load_with_revision(&audio).unwrap().1, original);
        assert!(!root.join("ampdj/tracks/song-id").exists());
        assert!(!prepared_song::uses_registered_preparation(&root).unwrap());
        assert!(!audio.exists());
    }
}
