//! End-to-end JSONL and Core routing with synthetic engines and in-memory pipes.
use super::*;

struct Fixture(&'static str);
#[async_trait::async_trait]
impl Engine for Fixture {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: self.0.parse().unwrap(),
            version: "1.0.0".into(),
            module: None,
            methods: if self.0 == "bookshelf" {
                vec![
                    MethodSpec::local("probe"),
                    MethodSpec::local("list"),
                    MethodSpec::local("server_list"),
                ]
            } else if self.0 == "discord" {
                vec![
                    MethodSpec::local("connect"),
                    MethodSpec::local("disconnect"),
                    MethodSpec::local("gateway_status"),
                ]
            } else {
                vec![podcast_cues::spec()]
            },
            topics: vec![],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, request: Request, ctx: &Ctx) -> Outcome {
        if self.0 == "discord" {
            if request.method != "gateway_status" {
                ctx.settings()
                    .set(json!({"active":request.method=="connect"}))
                    .unwrap();
            }
            return Outcome::Ok(ctx.settings().get()["active"].clone());
        }
        if self.0 == "bookshelf" && matches!(request.method.as_str(), "list" | "server_list") {
            assert!(request.params.get(shelf_pages::ENABLE).is_none());
            let books = vec![json!({"title":"Bookshelf 📚".repeat(16)}); 5000];
            return Outcome::Ok(if request.method == "list" {
                json!(books)
            } else {
                json!({"books":books})
            });
        }
        if self.0 == "bookshelf" {
            ctx.ask("podcasts", podcast_cues::METHOD, request.params)
                .await
        } else {
            assert!(podcast_cues::sender(&request.origin));
            Outcome::Ok(Value::Null)
        }
    }
    async fn stop(&mut self) {}
}
fn frame(id: u64, engine: &str, method: &str, params: Value) -> Envelope {
    Envelope::Request(Request {
        id,
        engine: engine.parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    })
}
fn grants(seq: u64, on: bool) -> Envelope {
    let names = if on {
        vec![podcast_cues::PERMISSION]
    } else {
        vec![]
    };
    Envelope::Announcement(Announcement {
        engine: "addons".parse().unwrap(),
        topic: "addons.grants".into(),
        seq,
        data: json!({"grants":names}),
    })
}
type Pipe = tokio::io::DuplexStream;
type Input = Reader<BufReader<tokio::io::ReadHalf<Pipe>>>;
async fn response(input: &mut Input, expected_id: u64) -> Outcome {
    let Envelope::Reply(reply) = input.receive().await.unwrap() else {
        panic!("unexpected outbound request")
    };
    assert_eq!(reply.id, expected_id);
    reply.outcome
}

#[tokio::test]
async fn remote_control_crosses_only_private_route_and_respects_host_grants() {
    tokio::time::timeout(std::time::Duration::from_secs(12), remote_round_trip())
        .await
        .unwrap();
}

async fn remote_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, child) = tokio::io::duplex(16384);
    let (read, write) = tokio::io::split(child);
    let job = tokio::spawn(exchange(
        "remote",
        vec![|| Box::new(amp_remote::Remote::default()), || {
            Box::new(Fixture("discord"))
        }],
        tmp.path().join("remote"),
        serde_json::from_str(include_str!("../../../addons/remote/addon.json")).unwrap(),
        read,
        write,
    ));
    let (read, mut output) = tokio::io::split(host);
    let mut input = Reader::new(BufReader::new(read));
    send(
        &mut output,
        &frame(
            1,
            "remote",
            "hello",
            json!({"api":1,"grants":["player.read","player.control","playlists.read"]}),
        ),
    )
    .await
    .unwrap();
    assert!(matches!(response(&mut input, 1).await, Outcome::Ok(_)));
    send(
        &mut output,
        &frame(15, "remote", "discord.connect", json!({"guild":"45"})),
    )
    .await
    .unwrap();
    assert!(matches!(response(&mut input,15).await,Outcome::Error(e) if e.code==ErrorCode::Denied));
    for (seq, names) in [
        (1, vec!["discord", "net.internet"]),
        (2, vec!["discord"]),
        (3, vec!["discord", "net.internet"]),
        (4, vec!["net.internet"]),
    ] {
        send(
            &mut output,
            &Envelope::Announcement(Announcement {
                engine: "addons".parse().unwrap(),
                topic: "addons.grants".into(),
                seq,
                data: json!({"grants":names}),
            }),
        )
        .await
        .unwrap();
        let method = if seq % 2 == 1 {
            "discord.connect"
        } else {
            "discord.gateway_status"
        };
        send(
            &mut output,
            &frame(seq + 20, "remote", method, json!({"guild":"45"})),
        )
        .await
        .unwrap();
        assert_eq!(
            response(&mut input, seq + 20).await,
            Outcome::Ok(json!(seq % 2 == 1))
        );
    }
    let command = |engine: &str, method: &str| json!({"controller":true,"ip":"127.0.0.1","command":{"engine":engine,"method":method,"params":{"id":"mix"}}});
    for (id, method, p) in [
        (2, "apply_control", command("player", "pause")),
        (3, "internal.apply_control", command("core", "settings.set")),
    ] {
        send(&mut output, &frame(id, "remote", method, p))
            .await
            .unwrap();
        assert!(
            matches!(response(&mut input,id).await, Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
    }
    async fn answer(
        input: &mut Input,
        output: &mut tokio::io::WriteHalf<Pipe>,
        target: &str,
        method: &str,
        outcome: Outcome,
    ) {
        let Envelope::Request(r) = input.receive().await.unwrap() else {
            panic!("expected host call to {target}.{method}")
        };
        assert_eq!(r.engine.as_str(), target);
        assert_eq!(r.method, method);
        send(output, &Envelope::Reply(Reply { id: r.id, outcome }))
            .await
            .unwrap();
    }
    send(
        &mut output,
        &frame(
            4,
            "remote",
            "internal.apply_control",
            command("player", "state"),
        ),
    )
    .await
    .unwrap();
    answer(
        &mut input,
        &mut output,
        "player",
        "state",
        Outcome::Ok(json!({"state":"playing"})),
    )
    .await;
    assert_eq!(
        response(&mut input, 4).await,
        Outcome::Ok(json!({"state":"playing"}))
    );
    send(
        &mut output,
        &frame(
            5,
            "remote",
            "internal.apply_control",
            command("playlists", "play"),
        ),
    )
    .await
    .unwrap();
    answer(
        &mut input,
        &mut output,
        "playlists",
        "get",
        Outcome::Ok(json!({"song_ids":["one"]})),
    )
    .await;
    answer(
        &mut input,
        &mut output,
        "player",
        "set_queue",
        Outcome::error(ErrorCode::Denied, "Playback permission revoked."),
    )
    .await;
    assert!(matches!(response(&mut input,5).await,Outcome::Error(e) if e.code==ErrorCode::Denied));
    send(&mut output, &frame(u64::MAX, "remote", "stop", Value::Null))
        .await
        .unwrap();
    job.await.unwrap().unwrap();
}

#[tokio::test]
async fn podcast_standalones_enforce_grants_before_sending_and_require_private_dispatch() {
    tokio::time::timeout(std::time::Duration::from_secs(10), round_trip())
        .await
        .unwrap();
}
async fn round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let mut peers = vec![];
    for (name, manifest) in [
        (
            "bookshelf",
            include_str!("../../../addons/bookshelf/addon.json"),
        ),
        (
            "podcasts",
            include_str!("../../../addons/podcasts/addon.json"),
        ),
    ] {
        let (host, child) = tokio::io::duplex(8192);
        let (read, write) = tokio::io::split(child);
        let job = tokio::spawn(exchange(
            name,
            vec![if name == "bookshelf" {
                || Box::new(Fixture("bookshelf"))
            } else {
                || Box::new(Fixture("podcasts"))
            }],
            tmp.path().join(name),
            serde_json::from_str(manifest).unwrap(),
            read,
            write,
        ));
        let (read, mut write) = tokio::io::split(host);
        let mut input = Reader::new(BufReader::new(read));
        send(
            &mut write,
            &frame(
                1,
                name,
                "hello",
                json!({"api":1,"grants":["player.control"]}),
            ),
        )
        .await
        .unwrap();
        assert!(matches!(response(&mut input, 1).await, Outcome::Ok(_)));
        peers.push((name, input, write, job));
        // Bookshelf can start and answer normally before Podcasts is installed.
        if name == "bookshelf" {
            let (_, input, output, _) = peers.last_mut().unwrap();
            send(
                output,
                &frame(2, name, "probe", json!({"text":"must stay local"})),
            )
            .await
            .unwrap();
            assert!(
                matches!(response(input,2).await,Outcome::Error(e) if e.code==ErrorCode::Denied)
            );
        }
    }
    let [(_, s_in, s_out, _), (_, p_in, p_out, _)] = peers.as_mut_slice() else {
        unreachable!()
    };
    send(
        p_out,
        &frame(3, "podcasts", podcast_cues::METHOD, json!({})),
    )
    .await
    .unwrap();
    assert!(matches!(response(p_in,3).await,Outcome::Error(e) if e.code==ErrorCode::Denied));
    send(s_out, &grants(1, true)).await.unwrap();
    let params = json!({"episode":"a".repeat(64),"sha256":"b".repeat(64),"cues":[{"start":0,"text":"fixture"}]});
    send(s_out, &frame(4, "bookshelf", "probe", params.clone()))
        .await
        .unwrap();
    let Envelope::Request(req) = s_in.receive().await.unwrap() else {
        panic!("missing handoff")
    };
    assert_eq!(req.engine.as_str(), "podcasts");
    assert_eq!(req.method, podcast_cues::METHOD);
    assert_eq!(req.params, params);
    // Simulate the host's private rewrite after the authorization checked in bridge tests.
    send(
        p_out,
        &frame(5, "podcasts", "internal.transcript_ready", req.params),
    )
    .await
    .unwrap();
    let outcome = response(p_in, 5).await;
    send(
        s_out,
        &Envelope::Reply(Reply {
            id: req.id,
            outcome,
        }),
    )
    .await
    .unwrap();
    assert_eq!(response(s_in, 4).await, Outcome::Ok(Value::Null));
    send(s_out, &grants(2, false)).await.unwrap();
    send(s_out, &frame(6, "bookshelf", "probe", params))
        .await
        .unwrap();
    assert!(matches!(response(s_in,6).await,Outcome::Error(e) if e.code==ErrorCode::Denied));
    for (name, _, mut output, job) in peers {
        send(&mut output, &frame(u64::MAX, name, "stop", Value::Null))
            .await
            .unwrap();
        job.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn large_shelves_cross_the_pipe_without_restarting() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, child) = tokio::io::duplex(16384);
    let (read, write) = tokio::io::split(child);
    let job = tokio::spawn(exchange(
        "bookshelf",
        vec![|| Box::new(Fixture("bookshelf"))],
        tmp.path().join("shelf"),
        json!({"id":"bookshelf"}),
        read,
        write,
    ));
    let (read, mut output) = tokio::io::split(host);
    let mut input = Reader::new(BufReader::new(read));
    send(
        &mut output,
        &frame(1, "bookshelf", "hello", json!({"api":1})),
    )
    .await
    .unwrap();
    assert!(matches!(response(&mut input, 1).await, Outcome::Ok(_)));
    for (id, method) in [(2, "list"), (3, "server_list")] {
        let Envelope::Request(req) = frame(id, "bookshelf", method, json!({"_shelf_pages":true}))
        else {
            unreachable!()
        };
        let mut next = req.clone();
        let mut pages = shelf_pages::Reader::default();
        let mut count = 0;
        loop {
            send(&mut output, &Envelope::Request(next)).await.unwrap();
            let Envelope::Reply(reply) = input.receive().await.unwrap() else {
                panic!("unexpected response")
            };
            count += 1;
            match pages.accept(&req, reply).unwrap() {
                shelf_pages::Step::Next(n) => next = n,
                shelf_pages::Step::Done(Outcome::Ok(data)) => {
                    let rows = if method == "list" {
                        &data
                    } else {
                        &data["books"]
                    };
                    assert_eq!(rows.as_array().unwrap().len(), 5000);
                    assert!(count > 1);
                    break;
                }
                _ => panic!("shelf request failed"),
            }
        }
    }
    send(
        &mut output,
        &frame(u64::MAX, "bookshelf", "stop", json!({})),
    )
    .await
    .unwrap();
    job.await.unwrap().unwrap();
}
