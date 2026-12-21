use super::*;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use std::sync::Arc;
async fn call(p: &mut Podcasts, c: &Ctx, method: &str, params: Value) -> Value {
    let req = Request {
        id: 1,
        engine: "podcasts".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match p.handle(req, c).await {
        Outcome::Ok(v) => v,
        Outcome::Error(e) => panic!("{method}: {e:?}"),
    }
}
#[tokio::test]
async fn offline_feed_cache_and_progress_survive_restart() {
    let temp = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    core.replies
        .lock()
        .unwrap()
        .insert("player.play_episode".into(), Outcome::Ok(Value::Null));
    let ctx = core.ctx("podcasts".parse().unwrap(), temp.path().to_path_buf());
    let mut p = Podcasts::default();
    p.start(ctx.clone()).await.unwrap();
    let url = "https://example.org/feed";
    p.fixtures
        .insert(url.into(), include_str!("../fixtures/feed.xml").into());
    assert_eq!(call(&mut p, &ctx, "list", json!({})).await, json!([]));
    let feed = call(&mut p, &ctx, "subscribe", json!({"url":url})).await;
    assert_eq!(feed["author"], "Publisher");
    assert_eq!(feed["categories"], json!(["Technology"]));
    assert_eq!(
        call(&mut p, &ctx, "list", json!({"query":"shwo publishre"})).await[0]["id"],
        feed["id"]
    );
    assert_eq!(
        call(&mut p, &ctx, "list", json!({"query":"missing"})).await,
        json!([])
    );
    let key = json!({"id":feed["id"]});
    call(&mut p, &ctx, "refresh", key.clone()).await;
    let items = call(&mut p, &ctx, "episodes", key.clone()).await;
    assert_eq!(
        call(
            &mut p,
            &ctx,
            "episodes",
            json!({"id":feed["id"],"query":"episdoe publisher show"})
        )
        .await,
        items
    );
    assert_eq!(
        call(
            &mut p,
            &ctx,
            "episodes",
            json!({"id":feed["id"],"query":"missing"})
        )
        .await,
        json!([])
    );
    assert_eq!(items[0]["episode"]["duration"], "12:34");
    let id = items[0]["episode"]["id"].clone();
    let episode = json!({"episode":id});
    call(&mut p, &ctx, "download", episode.clone()).await;
    assert_eq!(
        call(
            &mut p,
            &ctx,
            "downloads",
            json!({"query":"publisher episdoe"})
        )
        .await[0]["episode"]["id"],
        id
    );
    call(
        &mut p,
        &ctx,
        "set_progress",
        json!({"episode":id,"seconds":15.25}),
    )
    .await;
    p.stop().await;
    drop(p);
    let mut p = Podcasts::default();
    p.start(ctx.clone()).await.unwrap();
    assert_eq!(
        call(&mut p, &ctx, "episodes", key.clone()).await[0]["seconds"],
        15.25
    );
    call(&mut p, &ctx, "unsubscribe", key).await;
    assert_eq!(
        call(&mut p, &ctx, "downloads", json!({"query":"episdoe"})).await[0]["episode"]["id"],
        id
    );
    assert_eq!(
        call(&mut p, &ctx, "downloads", json!({"query":"missing"})).await,
        json!([])
    );
    assert_eq!(
        call(&mut p, &ctx, "downloads", json!({})).await[0]["downloaded"],
        true
    );
    call(&mut p, &ctx, "play", episode.clone()).await;
    {
        let calls = core.calls.lock().unwrap();
        assert_eq!(calls[0].method, "play_episode");
        assert_eq!(calls[0].params["seconds"], 15.25);
    }
    call(&mut p, &ctx, "delete_download", episode).await;
    assert_eq!(call(&mut p, &ctx, "downloads", json!({})).await, json!([]));
}
