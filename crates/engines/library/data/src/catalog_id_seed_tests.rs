use super::*;
use crate::{
    Preparation, preparation,
    song_registry::{self, PreparationMigration, StagedMigration},
};

fn fixture(
    sharded: bool,
    count: usize,
) -> (tempfile::TempDir, PreparationMigration, StagedMigration) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    coordination::library_id(&root).unwrap();
    for i in 0..count {
        let relative = PathBuf::from(format!("song-{i}.wav"));
        fs::write(root.join(&relative), i.to_le_bytes()).unwrap();
        preparation::save(
            &root,
            &relative,
            &Preparation {
                cue_in: i as f64 + 1.,
                manual_override: true,
                ..Default::default()
            },
        )
        .unwrap();
    }
    crate::catalog_db::compact(&root).unwrap();
    if sharded {
        let _migration =
            coordination::Lock::acquire(&root.join("ampdj/catalog-migration")).unwrap();
        let _publication =
            coordination::Lock::acquire(&root.join("ampdj/catalog-publication")).unwrap();
        catalog_shards::migrate(&root, true).unwrap();
    }
    let plan = song_registry::prepare_scan(&root, |_| Ok(()))
        .unwrap()
        .into_preparation_migration("fixture")
        .unwrap();
    let staged = plan.stage(|_| Ok(())).unwrap();
    (temp, plan, staged)
}
fn original_rows(plan: &PreparationMigration) -> Vec<(PathBuf, Vec<u8>)> {
    plan.registry()
        .songs
        .values()
        .flat_map(|song| song.present.iter())
        .map(|path| {
            let document = preparation::portable(&plan.root().join(path));
            let bytes = crate::catalog_db::read(&document).unwrap().unwrap();
            (document, bytes)
        })
        .collect()
}
fn unchanged(plan: &PreparationMigration, rows: &[(PathBuf, Vec<u8>)], marker: &[u8]) {
    for (path, bytes) in rows {
        assert_eq!(
            crate::catalog_db::read(path).unwrap().as_deref(),
            Some(bytes.as_slice())
        );
    }
    assert_eq!(
        fs::read(plan.root().join("ampdj/library.json")).unwrap(),
        marker
    );
    assert!(!plan.root().join("ampdj/song-registry.json").exists());
    for path in plan
        .registry()
        .songs
        .values()
        .flat_map(|song| &song.present)
    {
        assert!(
            song_registry::registered_id(&preparation::load(&plan.root().join(path)).unwrap())
                .is_none()
        );
    }
}
#[test]
fn both_catalog_formats_initialize_once_without_adoption_or_original_changes() {
    for sharded in [false, true] {
        let (_temp, plan, staged) = fixture(sharded, 4);
        let marker = fs::read(plan.root().join("ampdj/library.json")).unwrap();
        let rows = original_rows(&plan);
        assert_eq!(
            staged
                .initialize_catalog(&plan, |p| {
                    if p.completed == 1 {
                        assert_eq!(
                            preparation::load(&plan.root().join("song-0.wav"))
                                .unwrap()
                                .cue_in,
                            1.
                        );
                    }
                    Ok(())
                })
                .unwrap(),
            4
        );
        unchanged(&plan, &rows, &marker);
        let current = fs::read(crate::catalog_db::path(plan.root())).unwrap();
        assert_eq!(staged.initialize_catalog(&plan, |_| Ok(())).unwrap(), 0);
        assert_eq!(
            fs::read(crate::catalog_db::path(plan.root())).unwrap(),
            current
        );
        // Fixture-only registry adoption proves initialized records reach the
        // existing ID reader. Production registry/format publication is separate.
        song_registry::publish(
            plan.root(),
            &song_registry::load(plan.root()).unwrap(),
            plan.registry(),
        )
        .unwrap();
        for song in plan.registry().songs.values() {
            let path = song.present.first().unwrap();
            let reference = song_registry::Reference::from_current(plan.registry(), path).unwrap();
            assert_eq!(
                song_registry::load_preparation(plan.root(), &reference)
                    .unwrap()
                    .preparation()
                    .cue_in,
                preparation::load(&plan.root().join(path)).unwrap().cue_in
            );
        }
    }
}
#[test]
fn cancellation_keeps_the_current_catalog_and_retry_succeeds() {
    for sharded in [false, true] {
        for cancel_at in [0, 1, 3] {
            let (_temp, plan, staged) = fixture(sharded, 4);
            let before = fs::read(crate::catalog_db::path(plan.root())).unwrap();
            assert!(
                staged
                    .initialize_catalog(&plan, |p| if p.completed == cancel_at {
                        Err("cancel".into())
                    } else {
                        Ok(())
                    })
                    .err()
                    .unwrap()
                    .contains("cancel")
            );
            assert_eq!(
                fs::read(crate::catalog_db::path(plan.root())).unwrap(),
                before
            );
            for record in plan.records() {
                let record = record.unwrap();
                assert!(
                    crate::catalog_db::read(
                        &plan
                            .root()
                            .join(format!("ampdj/tracks/song-id/{}.json", record.song_id()))
                    )
                    .unwrap()
                    .is_none()
                );
            }
            assert_eq!(staged.initialize_catalog(&plan, |_| Ok(())).unwrap(), 4);
        }
    }
}
#[test]
fn final_verification_failure_does_not_publish_partial_id_records() {
    for sharded in [false, true] {
        let (_temp, plan, _staged) = fixture(sharded, 4);
        let before = fs::read(crate::catalog_db::path(plan.root())).unwrap();
        let mut checks = 0;
        let result = initialize(
            plan.root(),
            plan.records(),
            || {
                checks += 1;
                if checks == 2 {
                    Err("verification failed".into())
                } else {
                    plan.verify()
                }
            },
            |_| Ok(()),
        );
        assert!(result.unwrap_err().contains("verification failed"));
        assert_eq!(checks, 2);
        assert_eq!(
            fs::read(crate::catalog_db::path(plan.root())).unwrap(),
            before
        );
        for record in plan.records() {
            let record = record.unwrap();
            assert!(
                crate::catalog_db::read(
                    &plan
                        .root()
                        .join(format!("ampdj/tracks/song-id/{}.json", record.song_id()))
                )
                .unwrap()
                .is_none()
            );
        }
    }
}
#[test]
fn a_concurrent_catalog_edit_is_retained_instead_of_overwritten() {
    for sharded in [false, true] {
        let (_temp, plan, _staged) = fixture(sharded, 4);
        let document = plan.root().join("ampdj/playlists/concurrent.json");
        let value = serde_json::json!({"name":"Concurrent edit","tracks":[]});
        let mut checks = 0;
        let result = initialize(
            plan.root(),
            plan.records(),
            || {
                checks += 1;
                if checks == 2 {
                    crate::catalog_db::write(&document, &serde_json::to_vec(&value).unwrap())?;
                }
                Ok(())
            },
            |_| Ok(()),
        );
        assert!(result.unwrap_err().contains("Catalog changed"));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &crate::catalog_db::read(&document).unwrap().unwrap()
            )
            .unwrap(),
            value
        );
        for record in plan.records() {
            let record = record.unwrap();
            assert!(
                crate::catalog_db::read(
                    &plan
                        .root()
                        .join(format!("ampdj/tracks/song-id/{}.json", record.song_id()))
                )
                .unwrap()
                .is_none()
            );
        }
    }
}
#[test]
fn conflicting_existing_id_cues_are_never_overwritten() {
    for sharded in [false, true] {
        let (_temp, plan, staged) = fixture(sharded, 4);
        let record = plan.records().next().unwrap().unwrap();
        let target = plan
            .root()
            .join(format!("ampdj/tracks/song-id/{}.json", record.song_id()));
        let mut changed = record.value().clone();
        changed["cue_in"] = 77.0.into();
        coordination::atomic_write(&target, &changed).unwrap();
        let before = fs::read(crate::catalog_db::path(plan.root())).unwrap();
        assert!(
            staged
                .initialize_catalog(&plan, |_| Ok(()))
                .err()
                .unwrap()
                .contains("Existing ID preparation differs")
        );
        assert_eq!(
            fs::read(crate::catalog_db::path(plan.root())).unwrap(),
            before
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &crate::catalog_db::read(&target).unwrap().unwrap()
            )
            .unwrap(),
            changed
        );
    }
}
#[test]
fn new_shards_stay_within_the_existing_five_hundred_record_limit() {
    let (_temp, plan, staged) = fixture(true, 501);
    let previous = super::super::open_read(plan.root())
        .unwrap()
        .query_row("SELECT MAX(id) FROM shards", [], |r| r.get::<_, i64>(0))
        .unwrap();
    assert_eq!(staged.initialize_catalog(&plan, |_| Ok(())).unwrap(), 501);
    let db = super::super::open_read(plan.root()).unwrap();
    let mut query = db
        .prepare("SELECT count FROM shards WHERE id>?1 ORDER BY id")
        .unwrap();
    let counts: Vec<i64> = query
        .query_map([previous], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(counts, vec![500, 1]);
    let registered: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM locations WHERE key LIKE 'tracks/song-id/%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(registered, 501);
}

#[test]
fn cancellation_during_final_rehash_and_final_checkpoint_keeps_index_unchanged() {
    for sharded in [false, true] {
        for cancel_at in [2, 6] {
            let (_temp, plan, staged) = fixture(sharded, 4);
            let before = fs::read(crate::catalog_db::path(plan.root())).unwrap();
            let mut full = 0;
            let result = staged.initialize_catalog(&plan, |p| {
                if p.completed == p.total {
                    full += 1;
                    if full == cancel_at {
                        return Err("late cancellation".into());
                    }
                }
                Ok(())
            });
            assert!(result.err().unwrap().contains("late cancellation"));
            assert_eq!(
                fs::read(crate::catalog_db::path(plan.root())).unwrap(),
                before
            );
            for record in plan.records() {
                let record = record.unwrap();
                assert!(
                    crate::catalog_db::read(
                        &plan
                            .root()
                            .join(format!("ampdj/tracks/song-id/{}.json", record.song_id()))
                    )
                    .unwrap()
                    .is_none()
                );
            }
        }
    }
}
#[test]
fn initial_verification_hash_is_cancellable_within_a_long_source() {
    let (_temp, old_plan, _staged) = fixture(true, 1);
    let root = old_plan.root().to_path_buf();
    fs::write(root.join("song-0.wav"), vec![7; 3 * 1024 * 1024]).unwrap();
    let plan = song_registry::prepare_scan(&root, |_| Ok(()))
        .unwrap()
        .into_preparation_migration("fixture")
        .unwrap();
    let staged = plan.stage(|_| Ok(())).unwrap();
    let before = fs::read(crate::catalog_db::path(&root)).unwrap();
    let mut calls = 0;
    let result = staged.initialize_catalog(&plan, |p| {
        assert_eq!(p.completed, 0);
        calls += 1;
        if calls == 2 {
            Err("hash cancellation".into())
        } else {
            Ok(())
        }
    });
    assert!(result.err().unwrap().contains("hash cancellation"));
    assert_eq!(fs::read(crate::catalog_db::path(&root)).unwrap(), before);
}
