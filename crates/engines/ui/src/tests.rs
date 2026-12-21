use super::*;
use std::sync::Arc;
fn context(dir: &std::path::Path) -> (Arc<FakeCore>, Ctx) {
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("ui".parse().unwrap(), dir.to_path_buf());
    (core, ctx)
}
async fn call(c: &Ctx, method: &str, params: Value) -> Result<Value, ApiError> {
    let req = Request {
        id: 1,
        origin: Origin::LocalUi,
        engine: "ui".parse().unwrap(),
        method: method.into(),
        params,
    };
    match Ui.handle(req, c).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
#[tokio::test]
async fn devices() {
    let dir = tempfile::tempdir().unwrap();
    let (_, ctx) = context(dir.path());
    for (w, h, input, tv, web, expected) in [
        (1920, 1080, "pointer", false, false, "desktop"),
        (390, 844, "touch", false, true, "phone"),
        (844, 390, "touch", false, false, "phone"),
        (1024, 768, "touch", false, true, "web"),
        (1280, 720, "remote", false, true, "tv"),
        (390, 844, "touch", true, true, "tv"),
        (480, 720, "keyboard", false, true, "web"),
    ] {
        let report =
            json!({"client":{"id":"test","width":w,"height":h,"input":input,"tv":tv,"web":web}});
        assert_eq!(call(&ctx, "layout", report).await.unwrap(), expected);
    }
    ctx.settings()
        .set(json!({"layout":"web","layouts":{"test":"phone"}}))
        .unwrap();
    let report = json!({"client":{"id":"test","width":1280,"height":720,"input":"pointer"}});
    assert_eq!(call(&ctx, "layout", report).await.unwrap(), "phone");
}
#[tokio::test]
async fn theme_announcement_preserves_settings() {
    let dir = tempfile::tempdir().unwrap();
    let (core, ctx) = context(dir.path());
    assert_eq!(
        call(&ctx, "theme", json!({})).await.unwrap()["name"],
        "system"
    );
    ctx.settings().set(json!({"layout":"tv"})).unwrap();
    for _ in 0..2 {
        call(&ctx, "set_theme", json!({"name":"dark"}))
            .await
            .unwrap();
    }
    assert_eq!(
        call(&ctx, "theme", json!({})).await.unwrap()["name"],
        "dark"
    );
    assert_eq!(ctx.settings().get()["layout"], "tv");
    let events = core.events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].topic, "ui.theme");
}
#[tokio::test]
async fn exact_limit_atomic_and_isolated_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let (_, ctx) = context(dir.path());
    let value = "x".repeat(MAX_BYTES - 8);
    call(
        &ctx,
        "set_screen_state",
        json!({"client":"../a","key":"k","value":value}),
    )
    .await
    .unwrap();
    assert!(
        call(
            &ctx,
            "set_screen_state",
            json!({"client":"../a","key":"b","value":0})
        )
        .await
        .is_err()
    );
    drop(ctx);
    let (_, ctx) = context(dir.path());
    assert_eq!(
        call(&ctx, "screen_state", json!({"client":"../a"}))
            .await
            .unwrap()["k"],
        value
    );
    assert_eq!(
        call(&ctx, "screen_state", json!({"client":"a"}))
            .await
            .unwrap(),
        json!({})
    );
}
