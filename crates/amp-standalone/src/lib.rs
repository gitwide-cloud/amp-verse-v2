#[cfg(any(target_os = "android", test))]
fn android_origin(id: &str, req: &mut Request) -> Origin {
    if id == "downloader" && req.method == "internal.sync_sources" {
        req.method = "sync_sources".into();
        Origin::Engine {
            engine: "server".parse().unwrap(),
        }
    } else {
        Origin::LocalUi
    }
}

#[test]
fn android_source_sync_preserves_only_the_private_host_route() {
    for (id, method, allowed) in [
        ("downloader", "internal.sync_sources", true),
        ("downloader", "sync_sources", false),
        ("downloader", "internal.export_sources", false),
        ("dj", "internal.sync_sources", false),
    ] {
        let msg = Envelope::Request(Request {
            id: 1,
            engine: id.parse().unwrap(),
            method: method.into(),
            params: json!({}),
            origin: Origin::Engine {
                engine: "server".parse().unwrap(),
            },
        });
        let Envelope::Request(mut req) =
            serde_json::from_value(serde_json::to_value(msg).unwrap()).unwrap()
        else {
            panic!()
        };
        assert!(matches!(req.origin, Origin::LocalUi));
        let origin = android_origin(id, &mut req);
        assert_eq!(
            matches!(origin, Origin::Engine { engine } if engine.as_str()=="server"),
            allowed
        );
        if allowed {
            assert_eq!(req.method, "sync_sources");
        }
    }
}

pub type Factory = fn() -> Box<dyn Engine>;
#[cfg(target_os = "android")]
pub mod android;
use amp_addon_runtime::{Reader, send};
use amp_core::Core;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use std::{env, io, path::PathBuf};
use tokio::{
    io::BufReader,
    sync::{mpsc, oneshot},
};

type Call = (Request, oneshot::Sender<Outcome>);

// The parent stamps the real add-on identity and enforces its grants.
struct Parent {
    id: EngineId,
    methods: Vec<String>,
    calls: mpsc::Sender<Call>,
}
#[async_trait::async_trait]
impl Engine for Parent {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: self.id.clone(),
            version: "2.0.0".into(),
            module: None,
            methods: self
                .methods
                .iter()
                .map(|m| {
                    let mut s = MethodSpec::local(m);
                    s.allowed = vec![OriginKind::Engine];
                    if matches!(
                        (self.id.as_str(), m.as_str()),
                        ("player", "play" | "next" | "previous" | "set_queue")
                            | ("playlists", "play" | "list" | "get")
                    ) {
                        s.timeout_ms = 120000;
                    }
                    if self.id.as_str() == "player" && m == "dj_audio" {
                        s.timeout_ms = 15_000;
                    }
                    if self.id.as_str() == "server" && m == "bookshelf" {
                        // A catalog page may wait for a queued share call on the host.
                        s.timeout_ms = 30_000;
                    }
                    if self.id.as_str() == "playlists"
                        && matches!(m.as_str(), "preview_source" | "import_source")
                    {
                        s.timeout_ms = 60_000;
                    }
                    if self.id.as_str() == "bookshelf" && m == "add_made" {
                        s.timeout_ms = made_books::TIMEOUT_MS;
                    }
                    s
                })
                .collect(),
            topics: vec![],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, mut r: Request, _: &Ctx) -> Outcome {
        // A standalone controller must obtain both playlist read and playback
        // grants. Never give playlist reads an implicit playback capability.
        if self.id.as_str() == "playlists"
            && r.method == "play"
            && matches!(&r.origin,Origin::Engine{engine} if matches!(engine.as_str(),"remote"|"discord"))
        {
            r.method = "get".into();
            r.params = json!({"id":r.params["id"]});
            let details = match self.forward(r.clone()).await {
                Outcome::Ok(value) => value,
                other => return other,
            };
            let ids = &details["song_ids"];
            if ids.as_array().is_none_or(Vec::is_empty) {
                return Outcome::error(
                    ErrorCode::NotFound,
                    "This playlist has no available songs.",
                );
            }
            // Parent is a dynamic transport adapter, not a trusted local engine.
            // Route both operations through host Core with the same add-on identity.
            r.engine = "player".parse().expect("static engine id");
            r.method = "set_queue".into();
            r.params = json!({"ids":ids,"start":0});
            if let Outcome::Error(e) = self.forward(r.clone()).await {
                return Outcome::Error(e);
            }
            r.method = "play".into();
            r.params = json!({"queue_index":0});
            return match self.forward(r).await {
                Outcome::Ok(_) => Outcome::Ok(json!({"song_ids":ids})),
                other => other,
            };
        }
        self.forward(r).await
    }
    async fn stop(&mut self) {}
}
impl Parent {
    async fn forward(&self, r: Request) -> Outcome {
        let (tx, rx) = oneshot::channel();
        if self.calls.send((r, tx)).await.is_ok()
            && let Ok(o) = rx.await
        {
            return o;
        }
        Outcome::error(ErrorCode::Failed, "The host disconnected.")
    }
}
fn invalid() -> io::Error {
    io::Error::other("Invalid add-on session")
}
pub fn run(name: &str, engines: Vec<Factory>) -> io::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(session(name, engines))
}
async fn session(name: &str, engines: Vec<Factory>) -> io::Result<()> {
    eprintln!("Starting add-on");
    let id = env::var("AMP_ADDON_ID").map_err(|_| invalid())?;
    let dir = PathBuf::from(env::var_os("AMP_ADDON_DATA").ok_or_else(invalid)?);
    let manifest: Value = serde_json::from_slice(&std::fs::read("addon.json")?)?;
    if manifest["id"] != id {
        return Err(invalid());
    }
    exchange(
        name,
        engines,
        dir,
        manifest,
        tokio::io::stdin(),
        tokio::io::stdout(),
    )
    .await
}

fn discord_granted(params: &Value) -> bool {
    params["grants"].as_array().is_some_and(|grants| {
        grants.iter().any(|g| g == "discord") && grants.iter().any(|g| g == "net.internet")
    })
}
fn transcript_granted(params: &Value) -> bool {
    params["grants"]
        .as_array()
        .is_some_and(|grants| grants.iter().any(|g| g == podcast_cues::PERMISSION))
}

fn shelf_frame(id: u64, bytes: Option<Vec<u8>>) -> Envelope {
    bytes
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_else(|| {
            Envelope::Reply(Reply {
                id,
                outcome: Outcome::error(
                    ErrorCode::Failed,
                    "Bookshelf could not send this page. Refresh the shelf.",
                ),
            })
        })
}

async fn exchange(
    name: &str,
    engines: Vec<Factory>,
    dir: PathBuf,
    manifest: Value,
    input: impl tokio::io::AsyncRead + Unpin,
    mut output: impl tokio::io::AsyncWrite + Unpin,
) -> io::Result<()> {
    let id = manifest["id"].as_str().ok_or_else(invalid)?.to_owned();
    let mut input = Reader::new(BufReader::new(input));
    let Envelope::Request(hello) = input.receive().await? else {
        return Err(invalid());
    };
    if hello.method != "hello"
        || hello.params["api"] != 1
        || hello.engine.as_str() != id
        || !dir.is_absolute()
    {
        return Err(invalid());
    }
    let mut can_send_transcript = transcript_granted(&hello.params);
    let mut can_connect_discord = discord_granted(&hello.params);
    let (core, mut calls_rx) = start(dir, &manifest, engines).await?;
    let mut events = core.subscribe();
    let mut pending = std::collections::BTreeMap::<u64, oneshot::Sender<Outcome>>::new();
    let mut serial = 0;
    let mut tasks = tokio::task::JoinSet::new();
    let mut shelf = shelf_pages::Pages::default();
    let mut shelf_id = None;
    send(
        &mut output,
        &Envelope::Reply(Reply {
            id: hello.id,
            outcome: Outcome::Ok(json!({"manifest":manifest})),
        }),
    )
    .await?;
    eprintln!("Ready");
    loop {
        tokio::select! {
        event=events.recv(), if matches!(id.as_str(),"bookshelf"|"downloader"|"lab")=>{
           if let Ok(a)=event && a.engine.as_str()==id{
              send(&mut output,&Envelope::Announcement(a)).await?;
           }
        }
        frame=input.receive()=>match frame? {
        Envelope::Request(r) if r.method=="stop" && r.id==u64::MAX =>break,
        Envelope::Request(mut r) if r.engine.as_str()==id && tasks.len()<16=>{
           if id=="bookshelf" && r.method==shelf_pages::NEXT {
               let next = r.params["offset"].as_u64().and_then(|n|usize::try_from(n).ok()).and_then(|offset|shelf.page(r.id,offset));
               send(&mut output,&shelf_frame(r.id,next)).await?;
               continue;
           }
           let paged = shelf_pages::supported(&r) && r.params[shelf_pages::ENABLE]==true;
           if paged {
               shelf_id=Some(r.id);
               shelf=shelf_pages::Pages::default();
               if let Some(params)=r.params.as_object_mut(){params.remove(shelf_pages::ENABLE);}
           }
           let (target,method)=if let Some(m)=r.method.strip_prefix("ai."){("dj.ai",m)}else if let Some(m)=r.method.strip_prefix("discord."){("discord",m)}else{(name,r.method.as_str())};
           r.engine=target.parse().map_err(|_|invalid())?;
           r.method=method.to_owned();
           let router=core.clone();
           if target=="discord" && r.method=="connect" {
               // Serialize this decision with grant revocation on the same pipe.
               let reply=if can_connect_discord{
                   router.request(r,Origin::LocalUi).await
               }else{
                   Reply{id:r.id,outcome:Outcome::error(ErrorCode::Denied,"Allow Discord and internet access before connecting.")}
               };
               send(&mut output,&Envelope::Reply(reply)).await?;
               continue;
           }
           // The host checks explicit caller identities before mapping private
           // exports. Ordinary public method names never elevate a caller.
           let origin = if id=="podcasts" && r.method=="internal.transcript_ready" {
               r.method=podcast_cues::METHOD.into();
               Origin::Engine {engine:"bookshelf".parse().map_err(|_|invalid())?}
           } else if id=="lab" && r.method=="internal.song_lyrics" {
               r.method="song_lyrics".into();
               Origin::Engine{engine:"deep".parse().map_err(|_|invalid())?}
           } else if (id=="downloader" && matches!(r.method.as_str(),"internal.sync_sources"|"internal.export_sources"))
               || (id=="bookshelf" && r.method=="internal.advisory_candidates") {
               r.method=r.method["internal.".len()..].to_owned();
               Origin::Engine{engine:"server".parse().map_err(|_|invalid())?}
           } else if id=="remote" && r.method=="internal.apply_control" {
               r.method="apply_control".into();
               Origin::Engine{engine:"server".parse().map_err(|_|invalid())?}
           } else if id=="bookshelf" && let Some(method)=r.method.strip_prefix("internal.") && made_books::method(method) {
               r.method=method.to_owned();
               Origin::Engine{engine:"lab".parse().map_err(|_|invalid())?}
           } else {Origin::LocalUi};
           tasks.spawn(async move{(paged,router.request(r,origin).await)});
        }
        Envelope::Reply(reply)=>{if let Some(wait)=pending.remove(&reply.id){let _=wait.send(reply.outcome);}}
        Envelope::Announcement(event) if event.engine.as_str()=="addons" && event.topic=="addons.grants"=>{
            can_send_transcript=transcript_granted(&event.data);
            let new_grant=discord_granted(&event.data);
            if id=="remote" && can_connect_discord && !new_grant {
                let req=Request{id:0,engine:"discord".parse().map_err(|_|invalid())?,method:"disconnect".into(),origin:Origin::LocalUi,params:json!({})};
                if !matches!(core.request(req,Origin::LocalUi).await.outcome,Outcome::Ok(_)|Outcome::Error(ApiError{code:ErrorCode::NotInstalled,..})){
                    return Err(invalid());
                }
            }
            can_connect_discord=new_grant;
        }
        Envelope::Announcement(_)=>{}
        _=>return Err(invalid()),
        },
        Some((mut req,tx))=calls_rx.recv()=>{
           // Core independently checks the live grant. Also keep denied text out of the pipe.
           if req.engine.as_str()=="podcasts" && req.method==podcast_cues::METHOD
              && (id!="bookshelf" || !can_send_transcript) {
               let _=tx.send(Outcome::error(ErrorCode::Denied,"Podcast transcript sharing is off."));
               continue;
           }
           pending.retain(|_,p|!p.is_closed());
           serial+=1;
           req.id=serial;
           pending.insert(serial,tx);
           send(&mut output,&Envelope::Request(req)).await?;
        }
        Some(result)=tasks.join_next()=>{
            let (paged,reply)=result.map_err(|_|invalid())?;
            let frame=if paged {
                if shelf_id!=Some(reply.id){continue;}
                let token=reply.id;
                let data=serde_json::to_vec(&Envelope::Reply(reply)).map_err(|_|invalid())?;
                shelf_frame(token,shelf.start(token,data))
            }else{Envelope::Reply(reply)};
            send(&mut output,&frame).await?;
        },
        }
    }
    eprintln!("Stopping add-on");
    core.stop().await;
    Ok(())
}

async fn start(
    dir: PathBuf,
    manifest: &Value,
    engines: Vec<Factory>,
) -> io::Result<(Core, mpsc::Receiver<Call>)> {
    let core = Core::new(dir)?;
    let (calls, calls_rx) = mpsc::channel(32);
    for (engine, methods) in [
        ("server", "bookshelf podcast_state"),
        ("bookshelf", "made_folder add_made"),
        ("podcasts", podcast_cues::METHOD),
        ("lab", "filters"),
        ("genius", "result"),
        (
            "library",
            "song songs stats artwork stem_source register_stems",
        ),
        (
            "player",
            "play pause stop next previous seek queue set_queue enqueue state position settings set_volume dj_audio",
        ),
        ("playlists", "list get play preview_source import_source"),
    ] {
        if manifest["uses"].get(engine).is_some() {
            core.install_dyn(Box::new(Parent {
                id: engine.parse().map_err(|_| invalid())?,
                methods: methods.split_whitespace().map(str::to_string).collect(),
                calls: calls.clone(),
            }))
            .await
            .map_err(|_| invalid())?;
        }
    }
    for engine in engines {
        core.install_factory(engine).await.map_err(|_| invalid())?;
    }
    Ok((core, calls_rx))
}

#[cfg(test)]
mod podcast_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bookshelf_page_has_room_for_server_share() {
        let (calls, _) = mpsc::channel(1);
        let parent = Parent {
            id: "server".parse().unwrap(),
            methods: vec!["bookshelf".into(), "podcast_state".into()],
            calls,
        };
        let methods = parent.manifest().methods;
        assert_eq!(methods[0].timeout_ms, 30_000);
        assert_eq!(methods[1].timeout_ms, 5000);
    }

    #[tokio::test]
    async fn lab_routes_to_private_filters() {
        let tmp = tempfile::tempdir().unwrap();
        let (core, _) = start(
            tmp.path().into(),
            &json!({"uses":{}}),
            vec![|| Box::new(amp_lab::Filters), || {
                Box::new(amp_lab::Lab::default())
            }],
        )
        .await
        .unwrap();
        let call = |engine: &str, method: &str| {
            core.request(
                Request {
                    id: 1,
                    origin: Origin::LocalUi,
                    engine: engine.parse().unwrap(),
                    method: method.into(),
                    params: json!({}),
                },
                Origin::LocalUi,
            )
        };
        assert!(
            matches!(call("lab","filters").await.outcome,Outcome::Ok(v) if v.as_array().unwrap().contains(&json!("set_robot")))
        );
        assert!(
            matches!(call("lab.filters","list").await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
        core.stop().await;
    }

    #[tokio::test]
    async fn dj_discovers_optional_labs_through_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let (core, mut calls) = start(
            tmp.path().into(),
            &json!({"uses":{"library":"*","lab":"*"}}),
            vec![|| Box::new(amp_dj::Dj::with_filters("lab", amp_lab_dsp::deck_filters))],
        )
        .await
        .unwrap();
        for enabled in [false, true, false] {
            let reply = core.request(
                Request {
                    id: 1,
                    engine: "dj".parse().unwrap(),
                    method: "filters".into(),
                    params: json!({}),
                    origin: Origin::LocalUi,
                },
                Origin::LocalUi,
            );
            let parent = async {
                let (r, tx) = calls.recv().await.unwrap();
                assert_eq!(r.engine.as_str(), "lab");
                assert_eq!(r.method, "filters");
                tx.send(if enabled {
                    Outcome::Ok(json!(["set_robot"]))
                } else {
                    Outcome::error(ErrorCode::NotInstalled, "Labs is off.")
                })
                .unwrap();
            };
            let (reply, _) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(reply, parent)
            })
            .await
            .unwrap();
            let Outcome::Ok(v) = reply.outcome else {
                panic!("filters unavailable")
            };
            let list = v.as_array().unwrap();
            assert!(list.contains(&json!("set_echo")));
            assert_eq!(list.contains(&json!("set_robot")), enabled);
        }
        core.stop().await;
    }
}
