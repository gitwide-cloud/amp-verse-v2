use super::*;
fn request(m: &str, p: serde_json::Value) -> Request {
    Request {
        id: 1,
        engine: "stems".parse().unwrap(),
        method: m.into(),
        params: p,
        origin: Origin::LocalUi,
    }
}
#[tokio::test]
async fn no_background_jobs_or_render_files() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("stems".parse().unwrap(), dir.path().into());
    let mut engine = Stems;
    engine.start(ctx.clone()).await.unwrap();
    for m in ["prepare", "prepare_playlist", "render"] {
        assert!(!engine.manifest().methods.iter().any(|s| s.name == m));
        assert!(matches!(
            engine.handle(request(m, json!({})), &ctx).await,
            Outcome::Error(_)
        ));
    }
    assert!(core.calls.lock().unwrap().is_empty());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn clear_only_known_legacy_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("{}.ampstem", "a".repeat(64)));
    let keep = dir.path().join(format!("{}.ampstem", "b".repeat(64)));
    fs::write(&file, b"AMPSTEM1fixture").unwrap();
    fs::write(&keep, b"not a stem").unwrap();
    assert_eq!(legacy_cache(dir.path(), false).unwrap(), 15);
    legacy_cache(dir.path(), true).unwrap();
    assert!(!file.exists() && keep.exists());
}
