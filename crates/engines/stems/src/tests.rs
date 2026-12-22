use super::*;
fn request(m: &str, p: Value) -> Request {
    Request {
        id: 1,
        engine: "stems".parse().unwrap(),
        method: m.into(),
        params: p,
        origin: Origin::LocalUi,
    }
}
#[tokio::test]
async fn explicit_requests_only() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let c = core.ctx("stems".parse().unwrap(), dir.path().into());
    let mut s = Stems::new(true);
    s.start(c.clone()).await.unwrap();
    assert_eq!(
        s.run(request("status", json!({})), &c).await.unwrap()["running"],
        false
    );
    assert!(core.calls.lock().unwrap().is_empty());
    assert!(
        s.run(request("prepare", json!({"song_ids":[]})), &c)
            .await
            .is_err()
    );
    for (m, p) in [
        ("set_quality", json!({"quality":"high"})),
        ("set_cache_cap", json!({"gb":2})),
        ("clear_cache", json!({})),
    ] {
        s.run(request(m, p), &c).await.unwrap();
    }
    assert_eq!(
        s.run(request("cache", json!({})), &c).await.unwrap(),
        json!({"cap":2000000000,"size":0,"quality":"high"})
    );
    core.replies.lock().unwrap().insert(
        "playlists.get".into(),
        Outcome::Ok(json!({"song_ids":["a","b","a"]})),
    );
    let p = s
        .run(
            request("prepare_playlist", json!({"playlist_id":"test"})),
            &c,
        )
        .await
        .unwrap();
    assert_eq!(p["total"], 2);
    s.run(request("cancel", json!({})), &c).await.unwrap();
    s.stop().await;
    assert!(s.progress().cancelled);
    assert_eq!(core.calls.lock().unwrap().len(), 1);
}
#[tokio::test]
#[ignore = "requires verified model and ONNX runtime"]
async fn prepare_and_play() {
    let dir = tempfile::tempdir().unwrap();
    let file = amp_pcm::tone();
    let core = Arc::new(FakeCore::default());
    let c = core.ctx("stems".parse().unwrap(), dir.path().into());
    core.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":file.path()})),
    );
    let mut s = Stems::default();
    s.start(c.clone()).await.unwrap();
    s.run(request("prepare", json!({"song_ids":["a"]})), &c)
        .await
        .unwrap();
    s.task.take().unwrap().await.unwrap();
    assert_eq!(s.progress().completed, 1);
    let mut r = request("render", json!({"id":"a","part":"vocals"}));
    r.origin = Origin::Engine {
        engine: "player".parse().unwrap(),
    };
    let v = s.run(r, &c).await.unwrap();
    assert_eq!(
        amp_pcm::decode(Path::new(v["path"].as_str().unwrap()))
            .unwrap()
            .len(),
        96000
    );
}
