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
        let play = calls.iter().find(|r| r.method == "play_episode").unwrap();
        assert_eq!(play.params["seconds"], 15.25);
    }
    call(&mut p, &ctx, "delete_download", episode).await;
    assert_eq!(call(&mut p, &ctx, "downloads", json!({})).await, json!([]));
}

#[tokio::test]
async fn ad_preferences_default_off_and_override_global_on() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("podcasts".parse().unwrap(), dir.path().into());
    let mut p = Podcasts::default();
    p.start(ctx.clone()).await.unwrap();
    let url = "https://example.org/feed";
    p.fixtures
        .insert(url.into(), include_str!("../fixtures/feed.xml").into());
    let show = call(&mut p, &ctx, "subscribe", json!({"url":url})).await;
    let id = show["id"].clone();
    let episode = call(&mut p, &ctx, "episodes", json!({"id":id})).await[0]["episode"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!p.enabled(&episode));
    assert_eq!(
        call(&mut p, &ctx, "settings", json!({})).await["skip_ads"],
        false
    );
    assert_eq!(
        call(&mut p, &ctx, "show_settings", json!({"id":id})).await["skip_ads"],
        "default"
    );
    call(&mut p, &ctx, "set_settings", json!({"skip_ads":true})).await;
    assert!(p.enabled(&episode));
    call(
        &mut p,
        &ctx,
        "set_show_settings",
        json!({"id":id,"skip_ads":"off"}),
    )
    .await;
    assert!(!p.enabled(&episode));
    drop(p);
    let mut p = Podcasts::default();
    p.start(ctx.clone()).await.unwrap();
    assert_eq!(
        call(&mut p, &ctx, "settings", json!({})).await["skip_ads"],
        true
    );
    assert!(!p.enabled(&episode));
    assert!(serde_json::from_value::<wire::GlobalSettings>(json!({"unknown":true})).is_err());
    assert!(serde_json::from_value::<wire::ShowSettings>(json!({"id":id,"unknown":true})).is_err());
}
