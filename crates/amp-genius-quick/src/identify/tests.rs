use super::*;
const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
fn row() -> Value {
    json!({"id":ID,"title":"One More Time","length":320000,"artist-credit":[{"name":"Daft Punk"}],"releases":[{"title":"Discovery"}]})
}

#[tokio::test]
async fn offline_then_embedded_direct_cached() {
    let dir = tempfile::tempdir().unwrap();
    let mut api = Lookup::new(dir.path().join("cache"));
    let path = dir.path().join("test.wav");
    let mut out = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..4410 {
        out.write_sample(0i16).unwrap();
    }
    out.finalize().unwrap();
    let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::Id3v2);
    tag.insert_text(ItemKey::MusicBrainzRecordingId, ID.to_owned());
    tag.save_to_path(&path, lofty::config::WriteOptions::default())
        .unwrap();
    let ids = embedded(&path);
    assert_eq!(ids.recording, ID);
    let song = json!({"path":path,"tags":{"title":"One More Time"}});
    let off = run(&json!({"online":false}), &song, ids, &mut api)
        .await
        .unwrap();
    assert_eq!(off["candidates"][0]["source"], "embedded_id");
    api.fixtures.push_back(("recording", row()));
    for _ in 0..2 {
        let res = run(&json!({"online":true}), &song, embedded(&path), &mut api)
            .await
            .unwrap();
        assert_eq!(res["candidates"][0]["score"], 1.0);
        assert_eq!(res["candidates"][0]["artist"], "Daft Punk");
    }
    assert!(api.fixtures.is_empty());
}

#[tokio::test]
async fn search_ranks_tags_and_filenames() {
    let dir = tempfile::tempdir().unwrap();
    let mut api = Lookup::new(dir.path().into());
    let opts = json!({"online":true,"duration":320.0});
    for song in [
        json!({"tags":{"artist":"Daft Punk","title":"One More Time","album":"Discovery"}}),
        json!({"tags":{"artist":"Unknown Artist","title":"Track 03"},"path":"Discovery/03 - Daft Punk - One More Time.mp3"}),
    ] {
        api.fixtures
            .push_back(("search", json!({"recordings":[row()]})));
        let res = run(&opts, &song, Embedded::default(), &mut api)
            .await
            .unwrap();
        assert_eq!(res["identify"], "matched");
        assert_eq!(res["candidates"][0]["source"], "tag_search");
        assert!(api.fixtures.is_empty());
        let res = run(&opts, &song, Embedded::default(), &mut api)
            .await
            .unwrap();
        assert_eq!(res["identify"], "matched");
        let q = Query::new(&song, Some(360.));
        assert_eq!(
            q.score("One More Time", "Daft Punk", "Discovery", Some(320.)),
            0.8
        );
        assert!(
            q.score(
                "One More Time (Remix)",
                "Daft Punk",
                "Discovery",
                Some(360.)
            ) <= 0.6
        );
    }
}
#[tokio::test]
async fn fingerprint_only_with_permission_and_key() {
    let dir = tempfile::tempdir().unwrap();
    let mut api = Lookup::new(dir.path().into());
    let song = json!({"tags":{"title":"Track 01","artist":"Unknown Artist"}});
    for (options, expected) in [
        (json!({"online":false}), "offline"),
        (json!({"online":true}), "no_key"),
    ] {
        assert_eq!(
            run(&options, &song, Embedded::default(), &mut api)
                .await
                .unwrap()["identify"],
            expected
        );
    }
    api.fixtures.push_back((
        "acoustic",
        json!({"status":"ok","results":[{"score":0.99,"recordings":[{"id":ID}]}]}),
    ));
    api.fixtures.push_back(("recording", row()));
    let options = json!({"online":true,"key":"dummy","fingerprint":"fixture","duration":320});
    let res = run(&options, &song, Embedded::default(), &mut api)
        .await
        .unwrap();
    assert_eq!(res["candidates"][0]["source"], "fingerprint");
    assert!(api.fixtures.is_empty());
}
#[tokio::test]
async fn validation_hides_key() {
    let mut api = Lookup::new(PathBuf::new());
    api.fixtures.push_back(("acoustic", json!({"status":"ok"})));
    assert_eq!(check("dummy", &mut api).await.unwrap()["valid"], true);
    api.fixtures.push_back((
        "acoustic",
        json!({"status":"error","error":{"message":"invalid dummy"}}),
    ));
    let res = check("dummy", &mut api).await.unwrap();
    assert_eq!(res["valid"], false);
    assert!(!res.to_string().contains("dummy"));
}
