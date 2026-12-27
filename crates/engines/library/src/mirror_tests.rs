use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

// The transport only translates the server's catalog envelopes. Both ends
// execute the real Library calls, including authorization and persistence.
struct MirrorPeer {
    server: tokio::sync::Mutex<LibraryEngine>,
    ctx: Ctx,
    rows: AtomicUsize,
    fetches: AtomicUsize,
    offline: std::sync::atomic::AtomicBool,
    denied: std::sync::atomic::AtomicBool,
    published: tokio::sync::mpsc::UnboundedSender<Value>,
}
#[async_trait]
impl Backend for MirrorPeer {
    fn get(&self, _: &EngineId) -> Value {
        json!({})
    }
    fn set(&self, _: &EngineId, _: Value) -> Result<(), ApiError> {
        Ok(())
    }
    fn announce(&self, _: &EngineId, _: &str, _: Value) {}
    async fn ask(&self, _: &EngineId, _: EngineId, method: &str, p: Value) -> Outcome {
        match method {
            "catalog_source" => Outcome::Ok(json!("a".repeat(64))),
            "publish_catalog" => {
                self.published.send(p).unwrap();
                Outcome::Ok(Value::Null)
            }
            "fetch_catalog" => {
                self.fetches.fetch_add(1, Ordering::Relaxed);
                if self.denied.load(Ordering::Relaxed) {
                    return Outcome::error(ErrorCode::Denied, "Revoked");
                }
                if self.offline.load(Ordering::Relaxed) {
                    return Outcome::error(ErrorCode::Timeout, "Disconnected");
                }
                let request = Request {
                    id: 1,
                    engine: "library".parse().unwrap(),
                    method: "share_catalog".into(),
                    params: json!({"offset":p["catalog_offset"],"revision":p["catalog_revision"],"digest":p["catalog_digest"]}),
                    origin: Origin::Engine {
                        engine: "server".parse().unwrap(),
                    },
                };
                let result = self.server.lock().await.handle(request, &self.ctx).await;
                if let Outcome::Ok(page) = &result {
                    self.rows
                        .fetch_add(page["songs"].as_array().unwrap().len(), Ordering::Relaxed);
                }
                result
            }
            _ => panic!("unexpected request {method}"),
        }
    }
}

#[tokio::test]
async fn catalog_mirror_restart_delta_revocation() {
    exercise(205).await;
}

#[tokio::test]
#[ignore = "release gate, creates 50,000 physical WAVs in a temporary profile"]
async fn mirror_50k() {
    exercise(50_000).await;
}

async fn exercise(n: usize) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("generated");
    let client = temp.path().join("client");
    fs::create_dir(&root).unwrap();
    let mut server = LibraryEngine::default();
    let mut wave = tone(220.);
    for i in 0..n {
        if i % 1000 == 0 {
            fs::create_dir(root.join(format!("{}", i / 1000))).unwrap();
        }
        let title = if i + 1 == n {
            "Indigo zither".to_owned()
        } else {
            format!("Ambient track {i:05}")
        };
        let relative = PathBuf::from(format!("{}/{title}.wav", i / 1000));
        let path = root.join(&relative);
        wave[44..48].copy_from_slice(&(i as u32).to_le_bytes());
        fs::write(&path, &wave).unwrap();
        server.index.insert(
            data::Track {
                path,
                title,
                preparation: Default::default(),
            },
            Location {
                art: None,
                folder: root.clone(),
                root: root.clone(),
                relative,
                id: i.to_string(),
                size: wave.len() as u64,
                modified: None,
            },
        );
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let peer = Arc::new(MirrorPeer {
        server: tokio::sync::Mutex::new(server),
        ctx: Arc::new(FakeCore::default())
            .ctx("library".parse().unwrap(), temp.path().join("server")),
        rows: 0.into(),
        fetches: 0.into(),
        offline: false.into(),
        denied: false.into(),
        published: tx,
    });
    let ctx = Ctx::new("library".parse().unwrap(), client.clone(), peer.clone());
    let source = "a".repeat(64);
    let path = client.join(format!("catalog-{source}.json"));
    let scope = "authorized";
    let (_, summary) = catalog::sync_from(&ctx, source.clone(), None, scope)
        .await
        .unwrap();
    assert_eq!(summary["total"], n);
    assert_eq!(peer.rows.swap(0, Ordering::Relaxed), n);
    assert!(catalog::resume(&path, "other").is_none());

    peer.offline.store(true, Ordering::Relaxed);
    let mut phone = LibraryEngine::default();
    phone
        .attach(&ctx, json!({"name":"Server","scope":scope,"resume":true}))
        .unwrap();
    let publish = |params| Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: "publish_catalog".into(),
        params,
        origin: Origin::Engine {
            engine: "library".parse().unwrap(),
        },
    };
    let params = tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv())
        .await
        .unwrap()
        .unwrap();
    phone.run(publish(params), &ctx).await.unwrap();
    phone.refresh.take().unwrap().abort();
    assert_eq!(phone.stats()["songs"], n);
    assert!(phone.offline.saved.is_empty());
    let calls = peer.fetches.load(Ordering::Relaxed);
    for (query, expected) in [
        ("zither", 1),
        ("Ambient", n - 1),
        ("nonexistent", 0),
        ("", n),
    ] {
        let start = Instant::now();
        let reply = call(
            &mut phone,
            &ctx,
            "songs",
            json!({"device":"Server","query":query,"offset":0,"limit":100}),
        )
        .await;
        let elapsed = start.elapsed();
        assert_eq!(reply["total"], expected);
        eprintln!("mirror {n} {query:?} took {elapsed:?}");
        if n == 50_000 {
            assert!(
                elapsed < std::time::Duration::from_millis(200),
                "search took {elapsed:?}"
            );
        }
    }
    assert_eq!(peer.fetches.load(Ordering::Relaxed), calls);
    peer.offline.store(false, Ordering::Relaxed);
    {
        let mut server = peer.server.lock().await;
        server.index.library.tracks[0].title = "Revised".into();
        server.shared_order.as_mut().unwrap().changes.record(0);
    }
    let id = format!("server:{source}:0");
    phone
        .run(publish(json!({"active":[id]})), &ctx)
        .await
        .unwrap();
    let (_, result) = phone.sync_now(&ctx).await.unwrap();
    assert_eq!(peer.rows.swap(0, Ordering::Relaxed), 1);
    assert_eq!(
        phone.paired.song(&id).unwrap()["title"],
        "Ambient track 00000"
    );
    phone
        .run(publish(json!({"active":[]})), &ctx)
        .await
        .unwrap();
    assert_eq!(phone.paired.song(&id).unwrap()["title"], "Revised");
    assert_eq!(catalog::resume(&path, scope).unwrap().1, result["revision"]);
    let again = paired::Paired::load(client, source, "Server".into()).unwrap();
    assert_eq!(again.song(&id).unwrap()["title"], "Revised");
    phone.sync_now(&ctx).await.unwrap();
    assert_eq!(peer.rows.load(Ordering::Relaxed), 0);
    peer.denied.store(true, Ordering::Relaxed);
    assert_eq!(
        phone.sync_now(&ctx).await.unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(phone.stats()["songs"], 0);
    assert!(catalog::resume(&path, scope).is_none());
}
