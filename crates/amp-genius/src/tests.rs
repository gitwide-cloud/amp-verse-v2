use super::*;
use std::sync::Arc;
fn fixture() -> (tempfile::TempDir, Arc<FakeCore>, Ctx) {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("genius".parse().unwrap(), dir.path().join("engines/genius"));
    core.replies
        .lock()
        .unwrap()
        .insert("library.apply_analysis".into(), Outcome::Ok(json!({})));
    (dir, core, ctx)
}
fn req(m: &str, p: Value) -> Request {
    Request {
        id: 1,
        engine: "genius".parse().unwrap(),
        method: m.into(),
        params: p,
        origin: Origin::LocalUi,
    }
}
#[tokio::test]
async fn learning_is_scoped_and_manual_wins() {
    let (_dir, _core, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    for (id, genre, confidence) in [
        ("weak", "DnB", 0.3),
        ("ok", "DnB", 0.9),
        ("other", "Rock", 0.2),
    ] {
        g.db()
            .unwrap()
            .save(
                id,
                &json!({"bpm":{"confidence":confidence,"value":87}}),
                &json!({"genre":genre}),
            )
            .unwrap();
    }
    for _ in 0..3 {
        g.dispatch(req("feedback",json!({"id":"x","kind":"tempo_double","before":87,"after":174,"features":{"genre":"DnB"}})),&c).await.unwrap();
    }
    assert_eq!(g.jobs.len(), 1);
    assert_eq!(g.jobs[0].id, "weak");
    assert_eq!(
        g.db().unwrap().priors(&json!({"genre":"DnB"})).unwrap()["bpm"],
        174
    );
    g.dispatch(
        req(
            "feedback",
            json!({"id":"x","kind":"mix_skipped","before":null,"after":null,"features":[1,0,0,0]}),
        ),
        &c,
    )
    .await
    .unwrap();
    assert!(g.db().unwrap().weights().unwrap()[0] < 1.);
    let uuid = "b25378ee-41cb-4c23-95b7-499a38661a0c";
    for (m, p) in [
        (
            "accept_id",
            json!({"id":"x","candidate":format!("https://musicbrainz.org/recording/{uuid}")}),
        ),
        (
            "set_grid",
            json!({"id":"x","grid":{"bpm":174,"beat_offset":0.12}}),
        ),
        ("set_key", json!({"id":"x","key":"8A"})),
    ] {
        g.dispatch(req(m, p), &c).await.unwrap();
    }
    g.merge(&c, "x", "deep", json!({"bpm":87,"key":"5B"}))
        .await
        .unwrap();
    g.merge(
        &c,
        "x",
        "identified",
        json!({"identify":"matched","candidates":[{"score":1,"mbid":"other"}]}),
    )
    .await
    .unwrap();
    let r = g.db().unwrap().read("x").unwrap();
    assert_eq!(r["identity"]["value"]["mbid"], uuid);
    assert_eq!(r["bpm"]["value"], 174);
    assert_eq!(r["key"]["value"], "8A");
}
#[tokio::test]
async fn phone_cache_and_outbox_survive_restart() {
    let (_dir, f, c) = fixture();
    let mut g = Genius::new(Role::Phone);
    g.start(c.clone()).await.unwrap();
    let result = json!({"content_hash":{"value":"hash","source":"quick","confidence":1.0}});
    let reply = "server.genius_request".to_string();
    f.replies
        .lock()
        .unwrap()
        .insert(reply.clone(), Outcome::Ok(result.clone()));
    let p = json!({"id":"track","content_hash":"hash"});
    assert_eq!(
        g.dispatch(req("result", p.clone()), &c).await.unwrap(),
        result
    );
    f.replies
        .lock()
        .unwrap()
        .insert("server.has_songs".into(), Outcome::Ok(json!([true])));
    g.dispatch(
        req("analyze", json!({"ids":["track"],"priority":"deck"})),
        &c,
    )
    .await
    .unwrap();
    assert_eq!(g.jobs[0].stage, "queued");
    assert_eq!(f.calls.lock().unwrap().last().unwrap().method, "has_songs");
    f.replies.lock().unwrap().clear();
    for (method, params) in [
        ("set_key", json!({"id":"track","key":"99X"})),
        ("set_grid", json!({"id":"track","grid":{"bpm":-1}})),
        (
            "feedback",
            json!({"id":"track","kind":"unknown","features":{},"before":0,"after":1}),
        ),
        ("accept_id", json!({"id":"track","candidate":"not-an-id"})),
        ("set_tags", json!({"id":"track","tags":null})),
    ] {
        assert!(g.dispatch(req(method, params), &c).await.is_err());
    }
    assert_eq!(g.db().unwrap().status().unwrap()["outbox"], 0);
    for key in ["8A", "9B"] {
        g.dispatch(req("set_key", json!({"id":"track","key":key})), &c)
            .await
            .unwrap();
    }
    g.stop().await;
    g.start(c.clone()).await.unwrap();
    assert_eq!(g.dispatch(req("result", p), &c).await.unwrap(), result);
    assert_eq!(g.db().unwrap().status().unwrap()["outbox"], 2);
    f.calls.lock().unwrap().clear();
    f.replies
        .lock()
        .unwrap()
        .insert(reply, Outcome::Ok(json!(true)));
    assert_eq!(g.flush(&c).await.unwrap()["outbox"], 0);
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls[0].params["params"]["key"], "8A");
    assert_eq!(calls[1].params["params"]["key"], "9B");
}
#[tokio::test]
async fn connected_desktop_only_runs_local_songs() {
    let (_dir, f, c) = fixture();
    let mut g = Genius::new(Role::Desktop);
    g.start(c.clone()).await.unwrap();
    g.paired = true;
    f.replies
        .lock()
        .unwrap()
        .insert("server.genius_request".into(), Outcome::Ok(json!(true)));
    for present in [true, false] {
        f.replies
            .lock()
            .unwrap()
            .insert("server.has_songs".into(), Outcome::Ok(json!([present])));
        g.dispatch(req("need", json!({"ids":["track"],"within_s":5})), &c)
            .await
            .unwrap();
        assert_eq!(g.jobs.is_empty(), present);
    }
    g.merge(&c, "track", "deep", json!({"bpm":123}))
        .await
        .unwrap();
    assert_eq!(
        f.calls.lock().unwrap().last().unwrap().params["method"],
        "upload"
    );
}
#[tokio::test]
async fn setup_never_exposes_key() {
    let (dir, f, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    let secret = format!("fixture-{}", std::process::id());
    let path = dir.path().join("secrets/acoustid.key");
    g.dispatch(req("setup", json!({"online":false})), &c)
        .await
        .unwrap();
    assert!(!path.exists());
    for valid in [false, true] {
        f.replies.lock().unwrap().insert(
            "quick.validate_key".into(),
            Outcome::Ok(json!({"valid":valid})),
        );
        let v = g
            .dispatch(req("setup", json!({"online":true,"key":secret})), &c)
            .await;
        assert_eq!(v.is_ok(), valid);
        assert_eq!(path.exists(), valid);
        if valid {
            assert_eq!(v.unwrap()["key"], "set");
            assert_eq!(fs::read_to_string(&path).unwrap(), secret)
        }
        assert!(
            !vault::status(&c, Role::Server)
                .to_string()
                .contains(&secret)
        );
        assert!(!c.settings().get().to_string().contains(&secret));
    }
}

struct Stub(&'static str);
#[async_trait::async_trait]
impl Engine for Stub {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: self.0.parse().unwrap(),
            version: "1.0.0".into(),
            topics: vec![],
            module: None,
            topic_permissions: Default::default(),
            depends_on: vec![],
            methods: [
                "song",
                "apply_analysis",
                "scan",
                "identify",
                "analyze",
                "validate_key",
            ]
            .map(|m| {
                let mut s = MethodSpec::local(m);
                s.allowed = vec![OriginKind::Engine];
                s
            })
            .into(),
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<()> {
        Ok(())
    }
    async fn stop(&mut self) {}
    async fn handle(&mut self, r: Request, _: &Ctx) -> Outcome {
        Outcome::Ok(match r.method.as_str() {
            "scan" => json!({"bpm":90,"fingerprint":"synthetic"}),
            "analyze" => json!({"bpm":180}),
            "identify" => json!({"identify":"offline"}),
            "validate_key" => json!({"valid":false}),
            _ => json!({}),
        })
    }
}
#[tokio::test]
async fn routed_pipeline_and_redaction() {
    let dir = tempfile::tempdir().unwrap();
    let core = amp_core::Core::new(dir.path().into()).unwrap();
    for name in ["library", "quick", "deep"] {
        core.install(move || Stub(name)).await.unwrap();
    }
    core.install(|| Genius::new(Role::Server)).await.unwrap();
    let secret = format!("invalid-{}", std::process::id());
    let setup = core
        .request(
            req("setup", json!({"online":true,"key":secret})),
            Origin::LocalUi,
        )
        .await;
    assert!(matches!(setup.outcome, Outcome::Error(_)));
    let offer = req("key_exchange", json!({"op":"offer_key","acoustid":secret}));
    let refused = core
        .request(
            offer,
            Origin::Engine {
                engine: "server".parse().unwrap(),
            },
        )
        .await;
    assert!(matches!(refused.outcome, Outcome::Error(_)));
    let export = core
        .request(
            req("key_exchange", json!({"op":"shared_keys"})),
            Origin::LocalUi,
        )
        .await;
    assert!(matches!(export.outcome, Outcome::Error(_)));
    vault::store(
        &dir.path().join("engines/genius"),
        Role::Server,
        &secret,
        false,
    )
    .unwrap();
    let allowed = core
        .request(
            req("key_exchange", json!({"op":"shared_keys","name":"Lab"})),
            Origin::Engine {
                engine: "server".parse().unwrap(),
            },
        )
        .await;
    assert!(matches!(allowed.outcome,Outcome::Ok(ref v) if v["acoustid"]==secret));
    let mut settings = req("settings.get", json!({"engine":"genius"}));
    settings.engine = "core".parse().unwrap();
    let response = core.request(settings, Origin::LocalUi).await;
    assert!(!json!(response).to_string().contains(&secret));
    let mut bus = core.subscribe();
    core.request(
        req("analyze", json!({"ids":["x"],"priority":"deck"})),
        Origin::LocalUi,
    )
    .await;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let event = bus.recv().await.unwrap();
            if event.topic == "genius.done" && event.data["stage"] == "deep" {
                break;
            }
        }
    })
    .await
    .unwrap();
    let response = core
        .request(req("result", json!({"id":"x"})), Origin::LocalUi)
        .await;
    assert_eq!(json!(response)["ok"]["bpm"]["value"], 180);
    core.stop().await;
    let log = fs::read_to_string(dir.path().join("logs/core.log")).unwrap();
    assert!(log.contains("validate_key") && !log.contains(&secret));
}

#[tokio::test]
async fn shared_analysis_checkout_populates_server_results() {
    let (_dir, _fake, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    g.enqueue(vec!["one".into()], Priority::Normal).unwrap();
    g.db()
        .unwrap()
        .save(
            "one",
            &json!({"key":{"value":"A","source":"manual"}}),
            &json!({}),
        )
        .unwrap();
    g.task = Some(tokio::spawn(async {}));
    g.complete(&c, json!({"serial":g.serial,"stage":"identified","data":{
        "checkout":"complete","fields":{"bpm":{"value":120,"source":"deep"},"key":{"value":"B","source":"deep"}}
    }})).await.unwrap();
    let fields = g.db().unwrap().read("one").unwrap();
    assert_eq!(fields["key"]["value"], "A");
    assert_eq!(fields["bpm"]["value"], 120);
    assert!(g.jobs.is_empty());
}

#[tokio::test]
async fn shared_retries_are_delayed_bounded_and_cancelable() {
    let (_dir, _fake, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    g.enqueue(vec!["one".into()], Priority::Normal).unwrap();
    for (index, state) in ["busy", "unavailable", "busy", "busy"]
        .into_iter()
        .enumerate()
    {
        g.task = Some(tokio::spawn(async {}));
        let before = tokio::time::Instant::now();
        g.complete(
            &c,
            json!({"serial":g.serial,"stage":"identified","data":{"checkout":state}}),
        )
        .await
        .unwrap();
        if index < 3 {
            assert_eq!(g.jobs.len(), 1);
            assert!(
                g.checkout_backoff["one"].1 >= before + std::time::Duration::from_secs(1 << index)
            );
        }
    }
    assert!(g.jobs.is_empty());
    assert!(g.checkout_backoff.is_empty());
    g.enqueue(vec!["one".into()], Priority::Normal).unwrap();
    g.task = Some(tokio::spawn(async {}));
    g.complete(
        &c,
        json!({"serial":g.serial,"stage":"identified","data":{"checkout":"busy"}}),
    )
    .await
    .unwrap();
    g.enqueue(vec!["ready".into()], Priority::Normal).unwrap();
    g.schedule(&c);
    assert_eq!(g.jobs[0].id, "ready");
    g.dispatch(req("cancel", json!({"id":"one"})), &c)
        .await
        .unwrap();
    assert!(g.checkout_backoff.is_empty());
}

#[tokio::test]
async fn live_deferral_checks_in_shared_track_before_deep() {
    let (_dir, fake, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    g.enqueue(vec!["one".into()], Priority::Normal).unwrap();
    g.live = true;
    g.task = Some(tokio::spawn(async {}));
    g.complete(&c,json!({"serial":g.serial,"stage":"identified","data":{"checkout":"owned","identify":"offline"}})).await.unwrap();
    assert_eq!(g.jobs[0].stage, "deep");
    assert_eq!(
        fake.calls.lock().unwrap().last().unwrap().params,
        json!({"id":"one","checkin":true})
    );
    g.schedule(&c);
    assert!(g.task.is_none());
}

#[tokio::test]
async fn priorities_and_live_pause() {
    let (_dir, _f, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    g.enqueue(vec!["x".into(), "y".into(), "x".into()], Priority::Normal)
        .unwrap();
    g.enqueue(vec!["y".into()], Priority::Deck).unwrap();
    assert_eq!(g.jobs.len(), 2);
    assert_eq!(g.jobs[0].id, "y");
    g.jobs.remove(0);
    g.jobs[0].stage = "deep".into();
    let mut live = req("set_live", json!({"live":true}));
    live.origin = Origin::Engine {
        engine: "dj".parse().unwrap(),
    };
    g.dispatch(live, &c).await.unwrap();
    g.schedule(&c);
    assert!(g.task.is_none());
    g.dispatch(req("cancel", json!({"id":"x"})), &c)
        .await
        .unwrap();
    assert!(g.jobs.is_empty());
}

#[tokio::test]
async fn desktop_checks_a_large_library_in_batches() {
    let (_dir, f, c) = fixture();
    let mut g = Genius::new(Role::Desktop);
    g.start(c.clone()).await.unwrap();
    g.paired = true;
    f.replies.lock().unwrap().insert(
        "server.has_songs".into(),
        Outcome::Ok(json!(vec![false; 2000])),
    );
    let ids: Vec<_> = (0..20000).map(|i| i.to_string()).collect();
    let reply = g
        .dispatch(req("analyze", json!({"ids":ids,"priority":"normal"})), &c)
        .await
        .unwrap();
    assert_eq!(reply["queued"], 20000);
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.len(), 10);
    assert!(
        calls
            .iter()
            .all(|r| r.method == "has_songs" && r.params["ids"].as_array().unwrap().len() == 2000)
    );
}
#[tokio::test]
async fn uploads_resume_at_the_last_verified_device_offset_and_reject_overflow() {
    use sha2::{Digest, Sha256};
    let (_dir, _f, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    let hash = format!("{:x}", Sha256::digest(b"abc"));
    let audio = json!({"size":3,"sha256":hash});
    let start = json!({"audio":audio});
    let chunk = json!({"audio":audio,"offset":0,"data":"YQ=="});
    let mut oversize = start.clone();
    oversize["audio"]["size"] = json!(128 * 1024 * 1024 + 1);
    assert!(g.input(&c, "first", "upload", &oversize).is_err());
    assert_eq!(g.input(&c, "first", "upload", &start).unwrap()["offset"], 0);
    assert_eq!(g.input(&c, "first", "upload", &chunk).unwrap()["offset"], 1);
    assert!(g.input(&c, "first", "upload", &chunk).is_err());
    assert_eq!(g.input(&c, "first", "upload", &start).unwrap()["offset"], 1);
    assert_eq!(
        g.input(&c, "another", "upload", &start).unwrap()["offset"],
        0
    );
    assert!(g.input(&c, "another", "analyze", &start).is_err());
    assert!(
        g.input(
            &c,
            "first",
            "upload",
            &json!({"audio":audio,"offset":1,"data":"YWJj"})
        )
        .is_err()
    );
    g.input(
        &c,
        "first",
        "upload",
        &json!({"audio":audio,"offset":1,"data":"YWE="}),
    )
    .unwrap();
    assert!(
        g.input(
            &c,
            "first",
            "analyze",
            &json!({"audio":audio,"priority":"normal"})
        )
        .is_err()
    );
    assert!(g.jobs.is_empty());
    assert_eq!(g.inputs.len(), 1);
    g.stop().await;
    assert_eq!(
        fs::read_dir(c.data_dir().join("incoming")).unwrap().count(),
        0
    );
}

#[tokio::test]
async fn sharing_keeps_own_keys_and_never_serializes_credentials_into_settings() {
    let (_server, sf, s) = fixture();
    let (_desktop, df, d) = fixture();
    let mut desktop = Genius::new(Role::Desktop);
    desktop.start(d.clone()).await.unwrap();
    let mut server = Genius::new(Role::Server);
    server.start(s.clone()).await.unwrap();
    for fake in [&sf, &df] {
        fake.replies.lock().unwrap().insert(
            "quick.validate_key".into(),
            Outcome::Ok(json!({"valid":true})),
        );
    }
    d.settings().set(json!({"paired":true})).unwrap();
    let first = format!("fixture-one-{}", std::process::id());
    let second = format!("fixture-two-{}", std::process::id());
    let own = format!("fixture-own-{}", std::process::id());
    let status = |has: bool, admin: bool| {
        df.replies.lock().unwrap().insert(
            "server.key_status".into(),
            Outcome::Ok(
                json!({"granted":true,"enabled":true,"admin":admin,"has_acoustid_key":has}),
            ),
        );
    };
    status(true, false);
    for value in [&first, &second] {
        vault::configure(&s, Role::Server, json!({"online":true,"key":value}))
            .await
            .unwrap();
        let reply = sharing::exchange(&s, &json!({"op":"shared_keys","name":"Test Computer"}))
            .await
            .unwrap();
        df.replies
            .lock()
            .unwrap()
            .insert("server.shared_keys".into(), Outcome::Ok(reply));
        sharing::sync(&d).await.unwrap();
        assert!(vault::read(&d.data_dir(), Role::Desktop).as_ref() == Some(value));
        let info = vault::status(&d, Role::Desktop);
        assert_eq!(info["key_source"], "shared");
        assert_eq!(info["key_from"], "Test Computer");
        assert!(!info.to_string().contains(value));
    }
    vault::configure(&s, Role::Server, json!({"clear_key":true}))
        .await
        .unwrap();
    status(false, false);
    sharing::sync(&d).await.unwrap();
    assert!(vault::read(&d.data_dir(), Role::Desktop).is_none());
    vault::configure(&d, Role::Desktop, json!({"online":true,"key":own}))
        .await
        .unwrap();
    status(true, true);
    sharing::sync(&d).await.unwrap();
    assert!(vault::read(&d.data_dir(), Role::Desktop).as_ref() == Some(&own));
    status(false, false);
    sharing::sync(&d).await.unwrap();
    assert_eq!(vault::status(&d, Role::Desktop)["reason"], "admin");
    assert!(
        !df.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "offer_key")
    );
    status(false, true);
    df.replies
        .lock()
        .unwrap()
        .insert("server.offer_key".into(), Outcome::Ok(json!(true)));
    sharing::sync(&d).await.unwrap();
    let mut offer = df
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.method == "offer_key")
        .unwrap()
        .params
        .clone();
    offer["op"] = json!("offer_key");
    offer["from"] = json!("Test Laptop");
    sharing::exchange(&s, &offer).await.unwrap();
    assert_eq!(vault::status(&s, Role::Server)["key_source"], "shared");
    assert!(vault::read(&s.data_dir(), Role::Server).as_ref() == Some(&own));
    assert!(sharing::exchange(&s, &offer).await.is_err());
    vault::configure(&s, Role::Server, json!({"share_keys":false}))
        .await
        .unwrap();
    assert!(sharing::exchange(&s, &offer).await.is_err());
    assert!(vault::read(&s.data_dir(), Role::Server).is_none());
    for ctx in [&s, &d] {
        let settings = ctx.settings().get().to_string();
        for k in [&own, &first, &second] {
            assert!(!settings.contains(k));
        }
    }
}

#[tokio::test]
async fn dj_catalog_lookups_leave_normal_phone_results_untouched() {
    let (_dir, f, c) = fixture();
    let mut g = Genius::new(Role::Phone);
    g.start(c.clone()).await.unwrap();
    let track = format!("server:{}:42", "a".repeat(64));
    let old = json!({"bpm":{"value":116.0,"source":"deep","confidence":1.0}});
    let new = json!({"downbeats":{"value":[0.,1.],"source":"deep","confidence":1.0}});
    g.receive(&track, &old).unwrap();
    f.replies
        .lock()
        .unwrap()
        .insert("server.genius_request".into(), Outcome::Ok(new.clone()));
    for origin in [
        Origin::Engine {
            engine: "dj.ai".parse().unwrap(),
        },
        Origin::Addon {
            id: "dj".parse().unwrap(),
        },
    ] {
        let mut r = req("result", json!({"id":track,"ephemeral":true}));
        r.origin = origin;
        assert_eq!(g.dispatch(r, &c).await.unwrap(), new);
    }
    assert_eq!(
        g.dispatch(req("result", json!({"id":track})), &c)
            .await
            .unwrap(),
        old
    );
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].params["params"], json!({"id":"42"}));
}

#[tokio::test]
async fn catalog_phone_analysis_preserves_local_id_and_never_transfers_audio() {
    let (_dir, f, c) = fixture();
    let mut g = Genius::new(Role::Phone);
    g.start(c.clone()).await.unwrap();
    let source = "a".repeat(64);
    let track = format!("server:{source}:album:42");
    let fields = json!({"bpm":{"value":116.0,"source":"deep","confidence":1.0}});
    f.replies
        .lock()
        .unwrap()
        .insert("server.genius_request".into(), Outcome::Ok(fields.clone()));
    g.dispatch(req("need", json!({"ids":[track],"within_s":5})), &c)
        .await
        .unwrap();
    assert_eq!(g.jobs[0].stage, "queued");
    let result = transfer::phone(&c, &g.jobs[0], 0, 1, false, &Default::default())
        .await
        .unwrap();
    g.task = Some(tokio::spawn(async {}));
    assert_eq!(
        g.complete(&c, json!({"serial":0,"stage":"received","data":result}))
            .await
            .unwrap(),
        true
    );
    assert_eq!(
        g.dispatch(req("result", json!({"id":track})), &c)
            .await
            .unwrap(),
        fields
    );
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    for call in calls.iter() {
        assert_eq!(call.engine.as_str(), "server");
        assert_eq!(call.method, "genius_request");
        assert_eq!(call.params["source"], source);
        assert!(call.params["params"]["audio"].is_null());
    }
    assert_eq!(calls[0].params["method"], "analyze");
    assert_eq!(calls[0].params["params"]["ids"], json!(["album:42"]));
    assert_eq!(calls[1].params["method"], "result");
    assert_eq!(calls[1].params["params"]["id"], "album:42");
}

#[tokio::test]
async fn catalog_mixed_batch_only_checks_phone_files_and_rejects_malformed_sources() {
    let (_dir, f, c) = fixture();
    let mut g = Genius::new(Role::Phone);
    g.start(c.clone()).await.unwrap();
    let source = "b".repeat(64);
    for invalid in [
        "server:bad:42".into(),
        format!("server:{source}:"),
        format!("server:{source}:phone-input:42"),
    ] {
        assert!(
            g.dispatch(
                req("analyze", json!({"ids":[invalid],"priority":"deck"})),
                &c
            )
            .await
            .is_err()
        );
    }
    assert!(f.calls.lock().unwrap().is_empty());
    f.replies
        .lock()
        .unwrap()
        .insert("server.has_songs".into(), Outcome::Ok(json!([false])));
    let track = format!("server:{source}:42");
    g.dispatch(
        req("analyze", json!({"ids":[track,"local"],"priority":"deck"})),
        &c,
    )
    .await
    .unwrap();
    assert_eq!(g.jobs[0].stage, "queued");
    assert_eq!(g.jobs[1].stage, "queued");
    assert!(g.phone_uploads.contains("local"));
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].params["ids"], json!(["local"]));
}

#[tokio::test]
async fn server_retries_completion_when_inbox_is_full() {
    let (_dir, fake, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    fake.replies.lock().unwrap().extend([
        (
            "library.song".into(),
            Outcome::error(ErrorCode::Timeout, "Fixture timeout"),
        ),
        (
            "genius.complete".into(),
            Outcome::error(ErrorCode::Busy, "Full"),
        ),
    ]);
    g.enqueue(vec!["one".into()], Priority::Normal).unwrap();
    g.schedule(&c);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "complete")
        {
            tokio::task::yield_now().await;
        }
        fake.replies
            .lock()
            .unwrap()
            .insert("genius.complete".into(), Outcome::Ok(json!(true)));
        g.task.take().unwrap().await.unwrap();
    })
    .await
    .unwrap();
    let calls = fake.calls.lock().unwrap();
    let attempts: Vec<_> = calls.iter().filter(|r| r.method == "complete").collect();
    assert!(attempts.len() >= 2);
    assert_eq!(
        attempts.first().unwrap().params,
        attempts.last().unwrap().params
    );
}

#[tokio::test]
async fn failed_decode_reports_same_reason_to_library_and_progress() {
    let (_dir, fake, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    g.enqueue(vec!["one".into()], Priority::Normal).unwrap();
    g.task = Some(tokio::spawn(async {}));
    let completion = json!({"serial":g.serial,"stage":"identified","code":"failed","error":"Cannot decode this track."});
    g.complete(&c, completion).await.unwrap_err();
    let event = fake.events.lock().unwrap().last().unwrap().data.clone();
    let apply = fake.calls.lock().unwrap().last().unwrap().params.clone();
    assert_eq!(apply["analysis_error_code"], "decode");
    assert_eq!(apply["analysis_error"], "Cannot decode this track.");
    assert_eq!(event["message"], apply["analysis_error"]);
    assert_eq!(event["analysis_error_code"], apply["analysis_error_code"]);
}
#[tokio::test]
async fn reconcile_failed_worker_preserves_reason_and_advances_queue() {
    let (_dir, fake, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    fake.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::error(ErrorCode::Timeout, "Fixture timeout"),
    );
    g.enqueue(vec!["one".into(), "two".into()], Priority::Normal)
        .unwrap();
    g.schedule(&c);
    let task = g.task.as_ref().unwrap();
    while !task.is_finished() {
        tokio::task::yield_now().await;
    }
    let completion = fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.method == "complete")
        .unwrap()
        .params
        .clone();
    assert_eq!(completion["code"], "timeout");
    assert!(!completion.to_string().contains("Fixture timeout"));
    let err = g.complete(&c, completion).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Timeout);
    assert_eq!(g.jobs[0].id, "two");
    let a = fake.events.lock().unwrap().last().unwrap().data.clone();
    assert_eq!(a["operation"], "quick");
    assert_eq!(a["analysis_error_code"], "timeout");
    assert_eq!(a["analysis_error"], a["message"]);
    assert_eq!(a["retryable"], true);
    assert_eq!(a["state"], "waiting");
    assert_eq!(
        fake.calls.lock().unwrap().last().unwrap().params["state"],
        "waiting"
    );
    g.stop().await;
}

#[tokio::test]
async fn cue_learning_summary_comes_from_library() {
    let (_tmp, fake, ctx) = fixture();
    let mut engine = Genius::new(Role::Server);
    engine.start(ctx.clone()).await.unwrap();
    let counts = json!({"examples":2,"accepted":1,"rejected":1,"imported":1,"by_app":{"mixxx":1}});
    fake.replies
        .lock()
        .unwrap()
        .insert("library.cue_learning".into(), Outcome::Ok(counts.clone()));
    let summary = engine
        .dispatch(req("learning.status", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(summary["cues"], counts);
    engine.stop().await;
}

struct PhoneStub {
    name: &'static str,
    file: PathBuf,
    release: Arc<tokio::sync::Notify>,
    pending: bool,
}
#[async_trait::async_trait]
impl Engine for PhoneStub {
    fn manifest(&self) -> Manifest {
        let mut m = Stub(self.name).manifest();
        for name in ["has_songs", "genius_request"] {
            m.methods.push(MethodSpec {
                allowed: vec![OriginKind::Engine],
                ..MethodSpec::local(name)
            });
        }
        m
    }
    async fn start(&mut self, _: Ctx) -> Result<()> {
        Ok(())
    }
    async fn stop(&mut self) {}
    async fn handle(&mut self, r: Request, _: &Ctx) -> Outcome {
        let p = r.params;
        Outcome::Ok(match r.method.as_str() {
            "song" => json!({"path":self.file,"title":p["id"]}),
            "apply_analysis" => json!({"state":p["state"]}),
            "has_songs" => json!([false, false, true]),
            "genius_request" => match p["method"].as_str().unwrap() {
                "upload" if p["params"]["offset"].is_null() => json!({"offset":0}),
                "upload" => {
                    self.release.notified().await;
                    json!({"offset":3})
                }
                "analyze" if p["params"]["ids"][0] == "bad" => {
                    return Outcome::error(ErrorCode::Failed, "Fixture refused this input.");
                }
                "analyze" => {
                    self.pending = true;
                    json!({"queued":1})
                }
                "result" if self.pending => {
                    self.pending = false;
                    json!({"pending":true,"stage":"running"})
                }
                "result" => json!({"bpm":{"value":128,"source":"deep","confidence":1.0}}),
                _ => panic!("unexpected server operation"),
            },
            _ => panic!("unexpected phone operation"),
        })
    }
}
#[tokio::test]
async fn phone_queue_tracks_only_active_upload_and_advances_after_failure() {
    let dir = tempfile::tempdir().unwrap();
    let core = amp_core::Core::new(dir.path().into()).unwrap();
    let release = Arc::new(tokio::sync::Notify::new());
    for name in ["server", "library"] {
        let file = dir.path().join("synthetic");
        fs::write(&file, b"abc").unwrap();
        let release = release.clone();
        core.install(move || PhoneStub {
            name,
            file: file.clone(),
            release: release.clone(),
            pending: false,
        })
        .await
        .unwrap();
    }
    core.install(|| Genius::new(Role::Phone)).await.unwrap();
    let mut events = core.subscribe();
    let list = async || {
        let reply = core.request(req("queue", json!({})), Origin::LocalUi).await;
        let Outcome::Ok(v) = reply.outcome else {
            panic!("queue failed")
        };
        v
    };
    let submitted = core
        .request(
            req(
                "analyze",
                json!({"ids":["bad","good","known"],"priority":"normal"}),
            ),
            Origin::LocalUi,
        )
        .await;
    assert_eq!(submitted.outcome, Outcome::Ok(json!({"queued":3})));
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let mut failed = false;
        let mut running = vec![];
        let mut uploads = vec![];
        loop {
            let event = events.recv().await.unwrap();
            if event.topic != "genius.progress" {
                continue;
            }
            let e = event.data;
            if e["stage"] == "uploading" && e["bytes_sent"] == 0 {
                let jobs = list().await;
                assert_eq!(jobs[0]["stage"], "uploading");
                assert_eq!(jobs[0]["id"], e["id"]);
                assert_eq!(jobs[0]["bytes_total"], 3);
                assert!(
                    jobs.as_array().unwrap()[1..]
                        .iter()
                        .all(|j| j["stage"] == "queued")
                );
                uploads.push(e["id"].clone());
                release.notify_one();
            }
            if e["stage"] == "failed" {
                assert_eq!(e["id"], "bad");
                assert_eq!(e["code"], "failed");
                assert_eq!(e["message"], "Fixture refused this input.");
                failed = true;
            }
            if e["stage"] == "running" {
                let jobs = list().await;
                assert_eq!(jobs[0]["stage"], "running");
                assert!(jobs[0].get("bytes_sent").is_none());
                running.push(e["id"].clone());
            }
            if e["stage"] == "done" && e["done"] == 3 {
                break;
            }
        }
        assert!(failed);
        assert_eq!(uploads, json!(["bad", "good"]).as_array().unwrap().clone());
        assert_eq!(
            running,
            json!(["good", "known"]).as_array().unwrap().clone()
        );
        assert_eq!(list().await, json!([]));
    })
    .await
    .unwrap();
    core.stop().await;
}

#[tokio::test]
async fn a_new_song_replaces_only_that_phones_unfinished_input() {
    use sha2::{Digest, Sha256};
    let (_dir, _f, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    let upload =
        |name: &str| json!({"audio":{"size":3,"sha256":format!("{:x}",Sha256::digest(name))}});
    let mut first = upload("abc");
    let second = upload("xyz");
    for sender in ["phone", "other"] {
        g.input(&c, sender, "upload", &first).unwrap();
    }
    first["offset"] = json!(0);
    first["data"] = json!("YWJj");
    g.input(&c, "phone", "upload", &first).unwrap();
    g.input(&c, "phone", "upload", &second).unwrap();
    assert_eq!(g.inputs.len(), 2);
    assert!(g.input(&c, "phone", "upload", &first).is_err());
    g.input(&c, "other", "upload", &first).unwrap();
    first["priority"] = json!("normal");
    g.input(&c, "other", "analyze", &first).unwrap();
    assert_eq!(
        g.input(&c, "other", "upload", &second).unwrap_err().code,
        ErrorCode::Busy
    );
    g.stop().await;
}

#[tokio::test]
async fn sonic_goes_to_the_database_and_library_then_survives_deep_analysis() {
    let (_dir, core, c) = fixture();
    let mut genius = Genius::new(Role::Server);
    genius.start(c.clone()).await.unwrap();
    let descriptor = [0.25; 12];
    genius
        .merge(&c, "track", "quick", json!({"sonic":descriptor}))
        .await
        .unwrap();
    genius
        .merge(&c, "track", "deep", json!({"bpm":120}))
        .await
        .unwrap();
    let saved = genius.db().unwrap().read("track").unwrap();
    assert_eq!(saved["sonic"]["source"], "quick");
    assert_eq!(saved["sonic"]["value"], json!(descriptor));
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "apply_analysis"
                && r.params["fields"]["sonic"]["value"] == json!(descriptor))
    );
}

#[tokio::test]
async fn editor_preserves_original_across_retries_and_repeated_edits() {
    let (_dir, _core, c) = fixture();
    let mut g = Genius::new(Role::Server);
    g.start(c.clone()).await.unwrap();
    g.merge(&c, "track", "deep", json!({"bpm":120}))
        .await
        .unwrap();
    for bpm in [125, 130] {
        g.dispatch(
            req("edit_analysis", json!({"id":"track","changes":{"bpm":bpm}})),
            &c,
        )
        .await
        .unwrap();
    }
    g.merge(&c, "track", "deep", json!({"bpm":115}))
        .await
        .unwrap();
    assert_eq!(g.db().unwrap().read("track").unwrap()["bpm"]["value"], 130);
    let fields = g
        .dispatch(
            req("edit_analysis", json!({"id":"track","restore":true})),
            &c,
        )
        .await
        .unwrap();
    assert_eq!(fields["bpm"]["value"], 120);
    assert!(
        g.dispatch(
            req(
                "edit_analysis",
                json!({"id":"track","changes":{"energy":100}})
            ),
            &c
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn center_reorders_and_pauses_without_losing_jobs() {
    let (_dir, _core, c) = fixture();
    let mut g = Genius::new(Role::Desktop);
    g.start(c.clone()).await.unwrap();
    g.enqueue(vec!["a".into(), "b".into()], Priority::Normal)
        .unwrap();
    for (action, id) in [("pause", ""), ("next", "b")] {
        g.dispatch(req("analysis_center", json!({"action":action,"id":id})), &c)
            .await
            .unwrap();
    }
    g.schedule(&c);
    assert!(g.task.is_none());
    assert_eq!(g.jobs[0].id, "b");
    g.dispatch(
        req("analysis_center", json!({"action":"remove","id":"b"})),
        &c,
    )
    .await
    .unwrap();
    g.dispatch(req("analysis_center", json!({"action":"resume"})), &c)
        .await
        .unwrap();
    assert!(!g.paused);
    assert_eq!(g.jobs.len(), 1);
    assert_eq!(g.jobs[0].id, "a");
}
