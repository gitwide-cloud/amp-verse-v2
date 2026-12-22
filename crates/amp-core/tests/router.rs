use amp_core::Core;
use amp_demo::Demo;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use std::{
    fs,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

async fn setup() -> (TempDir, Core) {
    let dir = tempfile::tempdir().unwrap();
    let c = Core::new(dir.path().to_owned()).unwrap();
    c.install(Demo::default).await.unwrap();
    (dir, c)
}
fn req(engine: &str, method: &str) -> Request {
    Request {
        id: 7,
        engine: engine.parse().unwrap(),
        method: method.into(),
        params: json!({"hello":"v2"}),
        origin: Origin::LocalUi,
    }
}
async fn call(c: &Core, engine: &str, method: &str) -> Outcome {
    let r = c.request(req(engine, method), Origin::LocalUi).await;
    assert_eq!(r.id, 7);
    r.outcome
}
fn error(o: Outcome) -> ErrorCode {
    let Outcome::Error(e) = o else {
        panic!("Expected error")
    };
    e.code
}

#[tokio::test]
async fn dispatch() {
    let (_d, c) = setup().await;
    assert_eq!(
        call(&c, "demo", "echo").await,
        Outcome::Ok(json!({"hello":"v2"}))
    );
    assert_eq!(
        error(call(&c, "missing", "echo").await),
        ErrorCode::NotInstalled
    );
    assert_eq!(
        error(call(&c, "demo", "stub").await),
        ErrorCode::NotImplemented
    );
    assert_eq!(error(call(&c, "demo", "fail").await), ErrorCode::Failed);
    let guest = Origin::Guest {
        session: "test".into(),
    };
    assert_eq!(
        error(c.request(req("demo", "echo"), guest).await.outcome),
        ErrorCode::Denied
    );
    c.stop().await;
}
#[tokio::test]
async fn timeout_and_parallel_ping() {
    let (_d, c) = setup().await;
    let now = Instant::now();
    let (slow, _) = tokio::join!(call(&c, "demo", "slow"), async {
        sleep(Duration::from_millis(50)).await;
        assert_eq!(call(&c, "core", "ping").await, Outcome::Ok(json!("pong")));
        assert!(now.elapsed() < Duration::from_millis(900));
    });
    assert_eq!(error(slow), ErrorCode::Timeout);
    assert!((950..1800).contains(&now.elapsed().as_millis()));
}
#[tokio::test]
async fn overload() {
    let (_d, c) = setup().await;
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..258 {
        let c = c.clone();
        tasks.spawn(async move { call(&c, "demo", "slow").await });
    }
    let first = timeout(Duration::from_millis(900), tasks.join_next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(error(first), ErrorCode::Busy);
}
#[tokio::test]
async fn restart_once() {
    let (_d, c) = setup().await;
    let mut events = c.subscribe();
    assert_eq!(error(call(&c, "demo", "panic").await), ErrorCode::Failed);
    assert_eq!(
        call(&c, "demo", "echo").await,
        Outcome::Ok(json!({"hello":"v2"}))
    );
    assert_eq!(error(call(&c, "demo", "panic").await), ErrorCode::Failed);
    assert_eq!(error(call(&c, "demo", "echo").await), ErrorCode::Failed);
    for (i, state) in ["restarting", "running", "failed"].iter().enumerate() {
        let e = timeout(Duration::from_secs(1), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(e.topic, "core.engines");
        assert_eq!(e.seq, i as u64 + 2);
        assert_eq!(e.data["state"], *state);
    }
}
#[tokio::test]
async fn persistence_and_log_privacy() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("settings.json");
    fs::write(&path, r#"{"unknown":{"v":1}}"#).unwrap();
    let open = || Core::new(d.path().to_owned()).unwrap();
    let mut r = req("core", "settings.set");
    r.params = json!({"engine":"demo","value":{"label":"fixture-name"}});
    assert_eq!(
        open().request(r, Origin::LocalUi).await.outcome,
        Outcome::Ok(Value::Null)
    );
    let mut r = req("core", "settings.get");
    r.params = json!({"engine":"demo"});
    assert_eq!(
        open().request(r, Origin::LocalUi).await.outcome,
        Outcome::Ok(json!({"label":"fixture-name"}))
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap()["unknown"]["v"],
        1
    );
    assert!(
        !fs::read_to_string(d.path().join("logs/core.log"))
            .unwrap()
            .contains("fixture-name")
    );
}

#[test]
fn subengine_owns_its_topics() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(dir.path().into()).unwrap();
    let mut bus = core.subscribe();
    core.announce(&"dj".parse().unwrap(), "dj.ai.plan", json!({}));
    core.announce(&"dj.ai".parse().unwrap(), "dj.ai.plan", json!({}));
    let event = bus.try_recv().unwrap();
    assert_eq!(event.engine.as_str(), "dj.ai");
    assert_eq!(event.seq, 1);
    assert!(bus.try_recv().is_err());
}

#[tokio::test]
async fn removing_proxy_cancels_active_and_queued_calls_and_allows_reinstall() {
    let dir = tempfile::tempdir().unwrap();
    let c = Core::new(dir.path().to_owned()).unwrap();
    let id = "demo".parse().unwrap();
    c.install_dyn(Box::new(Demo::default())).await.unwrap();
    let active = call(&c, "demo", "slow");
    let queued = call(&c, "demo", "echo");
    let remove = async {
        tokio::task::yield_now().await;
        c.remove(&id).await.unwrap();
    };
    let (a, b, ()) = timeout(Duration::from_millis(500), async {
        tokio::join!(biased; active, queued, remove)
    })
    .await
    .unwrap();
    assert_eq!(error(a), ErrorCode::NotInstalled);
    assert_eq!(error(b), ErrorCode::NotInstalled);
    assert_eq!(
        error(call(&c, "demo", "echo").await),
        ErrorCode::NotInstalled
    );
    c.install(Demo::default).await.unwrap();
    assert!(c.remove(&id).await.is_err());
    assert!(matches!(call(&c, "demo", "echo").await, Outcome::Ok(_)));
    c.stop().await;
}

#[derive(Default)]
struct Fixture;
#[async_trait::async_trait]
impl Engine for Fixture {
    fn manifest(&self) -> Manifest {
        let mut manifest = Demo::default().manifest();
        manifest.id = "player".parse().unwrap();
        manifest.topics = vec!["player.position".into()];
        manifest
            .topic_permissions
            .insert("player.position".into(), "player.read".into());
        manifest.version = "2.0.0-alpha.3".into();
        let mut play = MethodSpec::local("play");
        play.permission = Some("player.control".into());
        play.allowed.push(OriginKind::Addon);
        play.addon_doc = Some(AddonDoc {
            params: json!({}),
            reply: json!({}),
            params_example: json!({}),
            reply_example: json!(null),
        });
        manifest.methods.push(play);
        manifest
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, r: Request, _: &Ctx) -> Outcome {
        Outcome::Ok(json!(r.origin))
    }
    async fn stop(&mut self) {}
}

#[tokio::test]
async fn addon_access_tracks_grants_uses_and_removal() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(dir.path().into()).unwrap();
    core.install(Fixture::default).await.unwrap();
    let id = EngineId::new("demo").unwrap();
    let origin = Origin::Addon { id: id.clone() };
    let call = |target: &str, method: &str| core.request(req(target, method), origin.clone());
    assert_eq!(
        error(call("player", "play").await.outcome),
        ErrorCode::Denied
    );
    core.install_addon(
        Box::new(Demo::default()),
        amp_core::AddonAccess {
            uses: [("player".parse().unwrap(), ">=1".parse().unwrap())].into(),
            requested: ["player.control", "player.read", "events.subscribe:player.*"]
                .map(String::from)
                .into(),
            grants: Default::default(),
        },
    )
    .await
    .unwrap();
    let denied = call("player", "play").await.outcome;
    assert_eq!(
        denied,
        Outcome::error(
            ErrorCode::Denied,
            "This add-on doesn't have permission: player.control"
        )
    );
    assert!(core.grant(&id, "library.read", true).is_err());
    let event = Announcement {
        engine: "player".parse().unwrap(),
        topic: "player.position".into(),
        seq: 1,
        data: json!({}),
    };
    core.grant(&id, "events.subscribe:player.*", true).unwrap();
    assert!(!core.addon_event_allowed(&id, &event));
    core.grant(&id, "player.read", true).unwrap();
    assert!(core.addon_event_allowed(&id, &event));
    core.grant(&id, "player.read", false).unwrap();
    assert!(!core.addon_event_allowed(&id, &event));
    core.grant(&id, "player.control", true).unwrap();
    assert_eq!(
        call("player", "play").await.outcome,
        Outcome::Ok(json!(origin))
    );
    assert_eq!(
        error(call("player", "echo").await.outcome),
        ErrorCode::Denied
    );
    assert_eq!(
        error(call("missing", "play").await.outcome),
        ErrorCode::Denied
    );
    core.grant(&id, "player.control", false).unwrap();
    assert_eq!(call("player", "play").await.outcome, denied);
    core.remove(&id).await.unwrap();
    assert_eq!(
        error(call("player", "play").await.outcome),
        ErrorCode::Denied
    );
    core.stop().await;
}

#[test]
fn addon_history_is_scoped_bounded_and_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(dir.path().into()).unwrap();
    let mut lines = String::new();
    for t in 0..502 {
        let row = json!({"addon":"community.acme.first","call":{"unix_ms":t,"outcome":"ok","method":"player.pause","elapsed_ms":2}});
        lines.push_str(&format!("{row}\n"));
    }
    fs::write(dir.path().join("logs/addons.log.1"), lines).unwrap();
    let other = EngineId::new("community.acme.second").unwrap();
    core.addon_stderr(&other, 100);
    assert!(core.addon_log(&other).unwrap().is_empty());
    let history = core
        .addon_log(&EngineId::new("community.acme.first").unwrap())
        .unwrap();
    assert_eq!(history.len(), 500);
    assert_eq!(history[0].unix_ms, 501);
    assert_eq!(history[499].unix_ms, 2);
}
