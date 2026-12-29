use crate::{
    package::{Package, parse_community},
    process::Process,
};
use tokio::process::ChildStdin;

async fn send(pipe: &mut ChildStdin, frame: &Envelope) -> std::io::Result<()> {
    tokio::time::timeout(Duration::from_secs(5), amp_addon_runtime::send(pipe, frame))
        .await
        .map_err(|_| std::io::ErrorKind::TimedOut)?
}
use amp_core::{AddonAccess, Core};
use amp_engine_sdk::*;
use serde_json::Value;
use std::{collections::BTreeSet, path::Path, time::Duration};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

type Call = (Request, oneshot::Sender<Outcome>);

const BOOK_TOPICS: [&str; 6] = [
    "bookshelf.folders",
    "bookshelf.scan",
    "bookshelf.changed",
    "bookshelf.progress",
    "bookshelf.job",
    "bookshelf.download",
];
fn official_topics(id: &str) -> &'static [&'static str] {
    match id {
        "bookshelf" => &BOOK_TOPICS,
        "lab" => &["lab.job", "lab.stems"],
        "downloader" => &[
            "downloader.providers",
            "downloader.queue",
            "downloader.import_progress",
        ],
        _ => &[],
    }
}
fn timeout_ms(id: &str, method: &str) -> u64 {
    if id == "dj" && method == "load_stems" {
        120000
    } else if id == "lab" && matches!(method, "make_audiobook" | "tts_preview") {
        360000
    } else if id == "remote" && matches!(method, "apply_control" | "internal.apply_control") {
        123000
    } else if id == "bookshelf" && matches!(method, "server_list" | "download" | "download_series")
    {
        // Match the native Bookshelf budget for paged requests to a paired server.
        120000
    } else if id == "bookshelf" && matches!(method, "list" | "issues" | "share") {
        20_000
    } else if id == "bookshelf" && method == "add_made" {
        made_books::TIMEOUT_MS
    } else if id == "bookshelf" && method == "organize_transfer" {
        540000
    } else if id == "downloader" && matches!(method, "resolve" | "import_playlist") {
        60000
    } else if id == "downloader"
        && matches!(method, "inspect_source" | "add_source" | "upload_source")
    {
        30000
    } else {
        5000
    }
}
struct Proxy {
    package: Package,
    calls: mpsc::Sender<Call>,
    shutdown: Option<oneshot::Sender<()>>,
    done: oneshot::Receiver<()>,
}

fn unavailable() -> Outcome {
    Outcome::error(ErrorCode::Failed, "This add-on is unavailable. Try again.")
}

#[async_trait::async_trait]
impl Engine for Proxy {
    fn manifest(&self) -> Manifest {
        let p = &self.package;
        let methods = p
            .exports
            .iter()
            .map(|export| {
                if p.id.as_str() == "bookshelf" && made_books::method(&export.name) {
                    return made_books::spec(&export.name);
                }
                if p.id.as_str() == "podcasts" && export.name == podcast_cues::METHOD {
                    return podcast_cues::spec();
                }
                let mut spec = MethodSpec::local(&export.name);
                spec.timeout_ms = timeout_ms(p.id.as_str(), &export.name);
                if (p.id.as_str() == "remote" && export.name == "apply_control")
                    || (p.id.as_str() == "downloader"
                        && matches!(export.name.as_str(), "export_sources" | "sync_sources"))
                {
                    spec.allowed = vec![OriginKind::Engine];
                    return spec;
                }
                if p.id.as_str() == "lab" && export.name == "song_lyrics" {
                    spec.allowed = vec![OriginKind::Engine];
                    return spec;
                }
                if !export.callers.is_empty() {
                    spec.allowed.push(OriginKind::Engine);
                    if p.id.as_str() == "bookshelf"
                        && matches!(
                            export.name.as_str(),
                            "share"
                                | "read_track"
                                | "advisory_candidates"
                                | "organize_sources"
                                | "organize_transfer"
                                | "sync_catalog"
                                | "invalidate_catalog"
                        )
                    {
                        spec.allowed = vec![OriginKind::Engine];
                    }
                }
                spec
            })
            .collect();
        Manifest {
            id: p.id.clone(),
            module: Some(p.id.clone()),
            version: p.version.clone(),
            methods,
            topics: official_topics(p.id.as_str())
                .iter()
                .copied()
                .map(String::from)
                .collect(),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, mut req: Request, _: &Ctx) -> Outcome {
        if self.package.id.as_str() == "bookshelf"
            && made_books::method(&req.method)
            && (!made_books::sender(&req.origin)
                || !self.package.exports.iter().any(|e| {
                    e.name == req.method && e.callers.iter().any(|caller| caller.as_str() == "lab")
                }))
        {
            return Outcome::error(ErrorCode::Denied, "Only Lab can register an audiobook.");
        }
        if self.package.id.as_str() == "podcasts"
            && req.method == podcast_cues::METHOD
            && (!podcast_cues::sender(&req.origin)
                || !self.package.exports.iter().any(|e| {
                    e.name == req.method
                        && e.callers
                            .iter()
                            .any(|caller| caller.as_str() == "bookshelf")
                }))
        {
            return Outcome::error(ErrorCode::Denied, "Only Bookshelf can share a transcript.");
        }
        if let Origin::Engine { engine } = &req.origin
            && !self
                .package
                .exports
                .iter()
                .any(|e| e.name == req.method && e.callers.contains(engine))
        {
            return Outcome::error(
                ErrorCode::Denied,
                "This engine cannot call that add-on method.",
            );
        }
        if self.package.id.as_str() == "downloader"
            && matches!(req.method.as_str(), "export_sources" | "sync_sources")
        {
            if !matches!(&req.origin, Origin::Engine {engine} if engine.as_str() == "server") {
                return Outcome::error(ErrorCode::Denied, "Only Server can sync sources.");
            }
            req.method = format!("internal.{}", req.method);
        }
        if self.package.id.as_str() == "lab" && req.method == "song_lyrics" {
            if !matches!(&req.origin, Origin::Engine {engine} if engine.as_str() == "deep") {
                return Outcome::error(
                    ErrorCode::Denied,
                    "Only Deep can request lyric recognition.",
                );
            }
            req.method = "internal.song_lyrics".into();
        }
        if self.package.id.as_str() == "bookshelf" && req.method == "advisory_candidates" {
            if !matches!(&req.origin, Origin::Engine {engine} if engine.as_str() == "server") {
                return Outcome::error(ErrorCode::Denied, "Only Server can request book ratings.");
            }
            req.method = "internal.advisory_candidates".into();
        }
        if self.package.id.as_str() == "remote" && req.method == "apply_control" {
            if !matches!(&req.origin, Origin::Engine {engine} if engine.as_str() == "server") {
                return Outcome::error(
                    ErrorCode::Denied,
                    "Only Server can forward remote controls.",
                );
            }
            req.method = "internal.apply_control".into();
        }
        if self.package.id.as_str() == "podcasts" && req.method == podcast_cues::METHOD {
            // Older proxies dispatch exports as LocalUi. Never elevate that route.
            req.method = "internal.transcript_ready".into();
        }
        if self.package.id.as_str() == "bookshelf" && made_books::method(&req.method) {
            req.method = format!("internal.{}", req.method);
        }
        if self.package.id.as_str() == "downloader"
            && matches!(
                req.method.as_str(),
                "upload_source" | "inspect_source" | "add_source"
            )
        {
            match &req.origin {
                Origin::LocalUi => {
                    if let Some(p) = req.params.as_object_mut() {
                        p.remove("_device");
                    }
                }
                Origin::Engine { engine }
                    if engine.as_str() == "server"
                        && req.params["_device"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty()) => {}
                _ => return Outcome::error(ErrorCode::Denied, "Server admin access required."),
            }
            if req.method == "upload_source" {
                return self.upload(req).await;
            }
        }
        self.dispatch(req).await
    }
    async fn stop(&mut self) {
        if let Some(signal) = self.shutdown.take() {
            let _ = signal.send(());
            let _ = (&mut self.done).await;
        }
    }
}

impl Proxy {
    async fn dispatch(&self, req: Request) -> Outcome {
        let (reply, wait) = oneshot::channel();
        if self.calls.send((req, reply)).await.is_err() {
            return unavailable();
        }
        wait.await.unwrap_or_else(|_| unavailable())
    }

    // A 1 MiB browser chunk expands past the JSON Lines frame limit in base64.
    async fn upload(&self, mut req: Request) -> Outcome {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let bad = || Outcome::error(ErrorCode::BadParams, "Invalid source upload chunk.");
        let Some(data) = req.params["data"].as_str() else {
            return bad();
        };
        const CUT: usize = 512 * 1024;
        if data.len() <= CUT {
            return self.dispatch(req).await;
        }
        if data.len() > 1_398_104 {
            return bad();
        }
        let Ok(bytes) = STANDARD.decode(data) else {
            return bad();
        };
        let (Some(offset), Some(size), Some(done)) = (
            req.params["offset"].as_u64(),
            req.params["size"].as_u64(),
            req.params["done"].as_bool(),
        ) else {
            return bad();
        };
        let Some(end) = offset.checked_add(bytes.len() as u64) else {
            return bad();
        };
        if bytes.len() > 1024 * 1024 || end > size || done != (end == size) {
            return bad();
        }
        let (a, b) = data.split_at(CUT);
        let mut first = req.clone();
        first.params["data"] = a.into();
        first.params["done"] = false.into();
        req.params["data"] = b.into();
        req.params["offset"] = (offset + (CUT / 4 * 3) as u64).into();
        match self.dispatch(first).await {
            Outcome::Ok(reply) if reply["upload"].is_string() => {
                req.params["upload"] = reply["upload"].clone()
            }
            Outcome::Ok(_) => return unavailable(),
            error => return error,
        }
        self.dispatch(req).await
    }
}

#[tokio::test]
async fn browser_chunk_fits_process_frames() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (calls, mut rx) = mpsc::channel(2);
    let proxy = Proxy {
        package: serde_json::from_str(include_str!("../../../../addons/downloader/addon.json"))
            .unwrap(),
        calls,
        shutdown: None,
        done: oneshot::channel().1,
    };
    let req = Request {
        id: 1,
        engine: "downloader".parse().unwrap(),
        method: "upload_source".into(),
        origin: Origin::LocalUi,
        params: serde_json::json!({"name":"fixture.zip","size":1048576,"offset":0,"done":true,"data":STANDARD.encode(vec![7;1048576])}),
    };
    let peer = async {
        let mut total = 0;
        for done in [false, true] {
            let (r, tx) = rx.recv().await.unwrap();
            assert!(serde_json::to_vec(&r).unwrap().len() < amp_addon_runtime::MAX_MESSAGE);
            assert!(r.params.get("_device").is_none());
            assert_eq!(r.params["done"], done);
            assert_eq!(r.params["offset"], total);
            if done {
                assert_eq!(r.params["upload"], "fixture");
            }
            total += STANDARD
                .decode(r.params["data"].as_str().unwrap())
                .unwrap()
                .len();
            tx.send(Outcome::Ok(serde_json::json!({"upload":"fixture"})))
                .unwrap();
        }
        assert_eq!(total, 1048576);
    };

    let (answer, ()) = tokio::join!(proxy.upload(req), peer);
    assert!(matches!(answer, Outcome::Ok(_)));
}

/// Only invoke after explicit enable of an installed, verified community package.
pub async fn connect(
    core: &Core,
    install: &Path,
    data: &Path,
    approved: &Value,
    grants: BTreeSet<String>,
) -> Result<watch::Sender<BTreeSet<String>>, &'static str> {
    let package = parse_community(&serde_json::to_vec(approved).map_err(|_| "Invalid manifest")?)?;
    connect_package(core, install, data, approved, grants, package).await
}

pub(crate) async fn connect_package(
    core: &Core,
    install: &Path,
    data: &Path,
    approved: &Value,
    grants: BTreeSet<String>,
    package: Package,
) -> Result<watch::Sender<BTreeSet<String>>, &'static str> {
    let uses = package
        .uses
        .iter()
        .map(|(id, range)| {
            Ok((
                id.clone(),
                range.parse().map_err(|_| "Invalid version range")?,
            ))
        })
        .collect::<Result<_, &str>>()?;
    let requested = package.permissions.iter().map(|p| p.name.clone()).collect();
    let id = package.id.clone();
    let mut process = Process::launch(
        install,
        data,
        approved,
        &grants,
        Some(core.clone()),
        (!id.is_community()).then(|| id.clone()),
    )
    .await?;
    let (updates, changes) = watch::channel(grants.clone());
    let (tx, rx) = mpsc::channel(1);
    let (shutdown, stop) = oneshot::channel();
    let (done, finished) = oneshot::channel();
    let proxy = Proxy {
        package,
        calls: tx,
        shutdown: Some(shutdown),
        done: finished,
    };
    core.install_addon(
        Box::new(proxy),
        AddonAccess {
            uses,
            requested,
            grants,
        },
    )
    .await
    .map_err(|_| "Cannot register the add-on")?;
    let core = core.clone();
    let (install, data, approved) = (install.to_owned(), data.to_owned(), approved.clone());
    tokio::spawn(async move {
        let (mut rx, mut changes, mut stop) = (rx, changes, stop);
        // An add-on that crashes or breaks its pipe used to stay "unavailable" until the app
        // restarted (#341: Bookshelf on the server). Restart it with a back-off instead; give
        // up after RESTARTS quick failures in a row.
        let mut quick_failures = 0u32;
        loop {
            let started = tokio::time::Instant::now();
            let stopped = tokio::select! {
                biased;
                _=&mut stop=>true,
                _=serve(&core,&id,&mut process,&mut rx,&mut changes)=>false,
            };
            let _ = process.stop().await;
            if stopped || rx.is_closed() {
                break;
            }
            quick_failures = if started.elapsed() > Duration::from_secs(60) {
                1
            } else {
                quick_failures + 1
            };
            if quick_failures > RESTARTS {
                core.addon_unavailable(&id);
                break;
            }
            let wait = Duration::from_millis(500 * 2u64.pow(quick_failures.min(5)));
            let relaunched = tokio::select! {
                biased;
                _=&mut stop=>break,
                _=tokio::time::sleep(wait)=>{
                    let grants = changes.borrow().clone();
                    Process::launch(&install, &data, &approved, &grants, Some(core.clone()), (!id.is_community()).then(|| id.clone())).await
                }
            };
            match relaunched {
                Ok(next) => process = next,
                Err(_) => {
                    core.addon_unavailable(&id);
                    break;
                }
            }
        }
        let _ = done.send(());
    });
    Ok(updates)
}

/// Quick failures in a row before an add-on is left unavailable.
const RESTARTS: u32 = 5;

// The standalone server only has its local shelf. Asking the add-on for a
// second one would call back into Server while it may be waiting for share.
fn local_shelf_reply(core: &Core, id: &str, method: &str, params: &Value) -> Option<Outcome> {
    (core.is_server_profile()
        && id == "bookshelf"
        && method == "server_list"
        && params["as_profile"].is_null())
    .then_some(Outcome::Ok(Value::Null))
}

async fn serve(
    core: &Core,
    id: &EngineId,
    process: &mut Process,
    calls: &mut mpsc::Receiver<Call>,
    changes: &mut watch::Receiver<BTreeSet<String>>,
) -> std::io::Result<()> {
    let mut listening = true;
    let mut sequence = 0;
    let mut serial = 0u64;
    let mut pending: Option<oneshot::Sender<Outcome>> = None;
    let mut shelf: Option<(Request, shelf_pages::Reader)> = None;
    let mut incoming = tokio::task::JoinSet::new();
    let mut events = core.subscribe();
    let mut topics = BTreeSet::new();
    let deadline = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            change=changes.changed(),if listening=>{
                if change.is_err(){listening=false;continue;}
                sequence+=1;
                let data=serde_json::json!({"grants":*changes.borrow_and_update()});
                let event=Announcement{engine:"addons".parse().unwrap(),topic:"addons.grants".into(),seq:sequence,data};
                send(&mut process.input,&Envelope::Announcement(event)).await?;
            }
            call=calls.recv(),if pending.is_none()=>{
                let Some((mut req,reply))=call else{break};
                if let Some(result) = local_shelf_reply(core, id.as_str(), &req.method, &req.params) {
                    let _ = reply.send(result);
                    continue;
                }
                serial+=1;
                req.id=serial;
                if id.as_str()=="bookshelf" && shelf_pages::supported(&req) && req.params.is_object(){
                    req.params[shelf_pages::ENABLE]=serde_json::json!(true);
                    shelf=Some((req.clone(),shelf_pages::Reader::default()));
                }
                deadline.as_mut().reset(tokio::time::Instant::now()+Duration::from_millis(timeout_ms(id.as_str(),&req.method)));
                pending=Some(reply);
                send(&mut process.input,&Envelope::Request(req)).await?;
            }
            _=&mut deadline,if pending.is_some()=>{
                shelf=None;
                if let Some(reply)=pending.take(){
                    let _=reply.send(Outcome::error(ErrorCode::Timeout,"Request timed out."));
                }
            }
            frame=process.output.receive()=>match frame? {
                Envelope::Reply(reply) if reply.id==serial && serial!=0=>{
                    let outcome=if let Some((request,reader))=shelf.as_mut(){
                        match reader.accept(request,reply){
                            Some(shelf_pages::Step::Next(next))=>{
                                send(&mut process.input,&Envelope::Request(next)).await?;
                                continue;
                            }
                            Some(shelf_pages::Step::Done(result))=>result,
                            None=>Outcome::error(ErrorCode::Failed,"Bookshelf sent an invalid page. Refresh the shelf."),
                        }
                    }else{reply.outcome};
                    shelf=None;
                    if let Some(target)=pending.take(){let _=target.send(outcome);}
                }
                Envelope::Reply(reply) if reply.id<serial && reply.id!=0=>continue,
                Envelope::Announcement(a) if &a.engine==id && official_topics(id.as_str()).contains(&a.topic.as_str())=>{
                    core.announce(id,&a.topic,a.data);
                }
                Envelope::Request(req)=>{
                    if incoming.len()>=32 {
                        let reply=Reply{id:req.id,outcome:Outcome::error(ErrorCode::Busy,"Too many pending requests.")};
                        send(&mut process.input,&Envelope::Reply(reply)).await?;
                    }else{
                        let router=core.clone();
                        let origin=Origin::Addon{id:id.clone()};
                        incoming.spawn(async move{router.request(req,origin).await});
                    }
                }
                Envelope::Subscribe{topics:patterns}=>{
                    topics.extend(patterns);
                    if topics.len()>256 || topics.iter().any(|p|p.len()>256){break;}
                }
                Envelope::Unsubscribe{topics:patterns}=>for pattern in patterns {topics.remove(&pattern);},
                _=>break,
            },
            result=incoming.join_next(),if !incoming.is_empty()=>{
                let Some(Ok(reply))=result else{break};
                send(&mut process.input,&Envelope::Reply(reply)).await?;
            }
            event=events.recv(),if !topics.is_empty()=>{
                let event=match event{
                    Ok(event)=>event,
                    Err(broadcast::error::RecvError::Lagged(_))=>continue,
                    Err(_)=>break,
                };
                if (topics.contains(&event.topic)||topics.contains(&format!("{}.*",event.engine)))&& core.addon_event_allowed(id,&event){
                    send(&mut process.input,&Envelope::Announcement(event)).await?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn only_server_hosts_skip_the_redundant_remote_shelf() {
    let dir = tempfile::tempdir().unwrap();
    let server = Core::with_host(dir.path().into(), Edition::Server, true).unwrap();
    let client = Core::with_host(dir.path().into(), Edition::Server, false).unwrap();
    let get = |c: &Core, id, m| local_shelf_reply(c, id, m, &Value::Null);
    assert!(matches!(
        get(&server, "bookshelf", "server_list"),
        Some(Outcome::Ok(Value::Null))
    ));
    assert!(get(&client, "bookshelf", "server_list").is_none());
    assert!(get(&server, "bookshelf", "list").is_none());
    assert!(get(&server, "bookshelf", "share").is_none());
    assert!(get(&server, "other", "server_list").is_none());
    assert!(
        local_shelf_reply(
            &server,
            "bookshelf",
            "server_list",
            &serde_json::json!({"as_profile":"other"})
        )
        .is_none()
    );
}

#[test]
fn bookshelf_paired_requests_have_the_native_deadline() {
    for method in ["server_list", "download", "download_series"] {
        assert_eq!(timeout_ms("bookshelf", method), 120000);
        assert_eq!(timeout_ms("community.example.reader", method), 5000);
    }
    for method in ["list", "issues", "share"] {
        assert_eq!(timeout_ms("bookshelf", method), 20_000);
    }
    assert_eq!(timeout_ms("bookshelf", "settings"), 5000);
}

#[tokio::test]
async fn podcast_handoff_requires_both_identity_and_live_grant() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(dir.path().to_owned()).unwrap();
    let target = "podcasts".parse::<EngineId>().unwrap();
    let shelf = "bookshelf".parse::<EngineId>().unwrap();
    let other = "community.fixture.reader".parse::<EngineId>().unwrap();
    let grant = podcast_cues::PERMISSION;
    let (tx, mut rx) = mpsc::channel(2);
    for id in [&target, &shelf, &other] {
        let mut package: Package = serde_json::from_str(if id == &target {
            include_str!("../../../../addons/podcasts/addon.json")
        } else {
            include_str!("../../../../addons/bookshelf/addon.json")
        })
        .unwrap();
        package.id = id.clone();
        let proxy = Proxy {
            package,
            calls: tx.clone(),
            shutdown: None,
            done: oneshot::channel().1,
        };
        let access = AddonAccess {
            uses: [(target.clone(), "*".parse().unwrap())]
                .into_iter()
                .collect(),
            requested: [grant.to_owned()].into_iter().collect(),
            grants: Default::default(),
        };
        core.install_addon(Box::new(proxy), access).await.unwrap();
    }
    let call = |origin| {
        core.request(
            Request {
                id: 1,
                origin: Origin::LocalUi,
                engine: target.clone(),
                method: podcast_cues::METHOD.to_owned(),
                params: Value::Null,
            },
            origin,
        )
    };
    let from = |id: &EngineId| Origin::Addon { id: id.clone() };
    core.grant(&other, grant, true).unwrap();
    for origin in [Origin::LocalUi, from(&other), from(&shelf)] {
        assert!(
            matches!(call(origin).await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
    }
    assert!(rx.try_recv().is_err());
    core.grant(&shelf, grant, true).unwrap();
    let reply = async {
        let (r, tx) = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.method, "internal.transcript_ready");
        tx.send(Outcome::Ok(Value::Null)).unwrap();
    };
    let (result, _) = tokio::join!(call(from(&shelf)), reply);
    assert!(matches!(result.outcome, Outcome::Ok(_)));
    core.grant(&shelf, grant, false).unwrap();
    assert!(
        matches!(call(from(&shelf)).await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
    );
    core.grant(&shelf, grant, true).unwrap();
    core.remove(&target).await.unwrap();
    assert!(
        matches!(call(from(&shelf)).await.outcome,Outcome::Error(e) if e.code==ErrorCode::NotInstalled)
    );
    core.remove(&shelf).await.unwrap();
    assert!(
        matches!(call(from(&shelf)).await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
    );
    assert!(rx.try_recv().is_err());
    core.stop().await;
}

#[tokio::test]
async fn lyric_worker_allows_only_deep_through_packaged_lab() {
    let tmp = tempfile::tempdir().unwrap();
    let core = Core::new(tmp.path().to_owned()).unwrap();
    let (tx, mut rx) = mpsc::channel(1);
    let package: Package =
        serde_json::from_str(include_str!("../../../../addons/lab/addon.json")).unwrap();
    let access = AddonAccess {
        uses: package
            .uses
            .iter()
            .map(|(id, r)| (id.clone(), r.parse().unwrap()))
            .collect(),
        requested: package.permissions.iter().map(|r| r.name.clone()).collect(),
        grants: Default::default(),
    };
    core.install_addon(
        Box::new(Proxy {
            package,
            calls: tx,
            shutdown: None,
            done: oneshot::channel().1,
        }),
        access,
    )
    .await
    .unwrap();
    let call = |origin| {
        core.request(
            Request {
                id: 1,
                engine: "lab".parse().unwrap(),
                method: "song_lyrics".into(),
                params: serde_json::json!({"id":"s","path":"song.mp3"}),
                origin: Origin::LocalUi,
            },
            origin,
        )
    };
    for sender in [
        Origin::LocalUi,
        Origin::Engine {
            engine: "library".parse().unwrap(),
        },
    ] {
        assert!(
            matches!(call(sender).await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
    }
    let reply = async {
        let (r, tx) = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.method, "internal.song_lyrics");
        tx.send(Outcome::Ok(Value::Null)).unwrap();
    };
    let (r, _) = tokio::join!(
        call(Origin::Engine {
            engine: "deep".parse().unwrap()
        }),
        reply
    );
    assert_eq!(r.outcome, Outcome::Ok(Value::Null));
    core.stop().await;
}

#[tokio::test]
async fn made_books_use_only_official_lab_with_an_active_grant() {
    let tmp = tempfile::tempdir().unwrap();
    let core = Core::new(tmp.path().to_owned()).unwrap();
    let lab = EngineId::new("lab").unwrap();
    let shelf = EngineId::new("bookshelf").unwrap();
    let (tx, mut rx) = mpsc::channel(1);
    for raw in [
        include_str!("../../../../addons/lab/addon.json"),
        include_str!("../../../../addons/bookshelf/addon.json"),
    ] {
        let package: Package = serde_json::from_str(raw).unwrap();
        let access = AddonAccess {
            uses: package
                .uses
                .iter()
                .map(|(id, r)| (id.clone(), r.parse().unwrap()))
                .collect(),
            requested: package.permissions.iter().map(|r| r.name.clone()).collect(),
            grants: Default::default(),
        };
        core.install_addon(
            Box::new(Proxy {
                package,
                calls: tx.clone(),
                shutdown: None,
                done: oneshot::channel().1,
            }),
            access,
        )
        .await
        .unwrap();
    }
    for method in ["made_folder", "add_made"] {
        let call = |origin| {
            core.request(
                Request {
                    id: 1,
                    engine: shelf.clone(),
                    method: method.into(),
                    params: Value::Null,
                    origin: Origin::LocalUi,
                },
                origin,
            )
        };
        let sender = Origin::Addon { id: lab.clone() };
        for origin in [
            Origin::LocalUi,
            sender.clone(),
            Origin::Engine {
                engine: "library".parse().unwrap(),
            },
        ] {
            assert!(
                matches!(call(origin).await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
            );
        }
        core.grant(&lab, made_books::PERMISSION, true).unwrap();
        let reply = async {
            let (r, tx) = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(r.method, format!("internal.{method}"));
            tx.send(Outcome::Ok(Value::Null)).unwrap();
        };
        let (r, _) = tokio::join!(call(sender), reply);
        assert_eq!(r.outcome, Outcome::Ok(Value::Null));
        core.grant(&lab, made_books::PERMISSION, false).unwrap();
    }
    core.stop().await;
}

#[cfg(test)]
#[tokio::test]
async fn only_server_can_forward_official_remote_controls() {
    let tmp = tempfile::tempdir().unwrap();
    let core = Core::new(tmp.path().to_owned()).unwrap();
    let (calls, mut rx) = mpsc::channel(1);
    let package: Package =
        serde_json::from_str(include_str!("../../../../addons/remote/addon.json")).unwrap();
    core.install_addon(
        Box::new(Proxy {
            package,
            calls,
            shutdown: None,
            done: oneshot::channel().1,
        }),
        AddonAccess {
            uses: Default::default(),
            requested: Default::default(),
            grants: Default::default(),
        },
    )
    .await
    .unwrap();
    let params = serde_json::json!({"controller":true,"ip":"127.0.0.1","command":{"engine":"player","method":"pause","params":{}}});
    let call = |origin, method: &str| {
        core.request(
            Request {
                id: 1,
                engine: "remote".parse().unwrap(),
                method: method.into(),
                params: params.clone(),
                origin: Origin::LocalUi,
            },
            origin,
        )
    };
    for origin in [
        Origin::LocalUi,
        Origin::Engine {
            engine: "library".parse().unwrap(),
        },
        Origin::Guest {
            session: "fixture".into(),
        },
    ] {
        assert!(
            matches!(call(origin,"apply_control").await.outcome,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
    }
    assert!(matches!(
        call(Origin::LocalUi, "internal.apply_control")
            .await
            .outcome,
        Outcome::Error(_)
    ));
    let reply = async {
        let (r, tx) = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.method, "internal.apply_control");
        assert_eq!(r.params, params);
        tx.send(Outcome::Ok(Value::Null)).unwrap();
    };
    let (r, _) = tokio::join!(
        call(
            Origin::Engine {
                engine: "server".parse().unwrap()
            },
            "apply_control"
        ),
        reply
    );
    assert_eq!(r.outcome, Outcome::Ok(Value::Null));
    core.stop().await;
}

#[cfg(all(test, windows))]
#[path = "made_test.rs"]
mod made_test;
