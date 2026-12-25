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
        "downloader" => &["downloader.providers", "downloader.queue"],
        _ => &[],
    }
}
fn timeout_ms(id: &str, method: &str) -> u64 {
    if id == "bookshelf" && method == "organize_transfer" {
        540000
    } else if id == "downloader" && matches!(method, "inspect_source" | "add_source") {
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
                let mut spec = MethodSpec::local(&export.name);
                spec.timeout_ms = timeout_ms(p.id.as_str(), &export.name);
                if !export.callers.is_empty() {
                    spec.allowed.push(OriginKind::Engine);
                    if p.id.as_str() == "bookshelf"
                        && matches!(
                            export.name.as_str(),
                            "share" | "read_track" | "organize_sources" | "organize_transfer"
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
    async fn handle(&mut self, req: Request, _: &Ctx) -> Outcome {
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
        let (reply, wait) = oneshot::channel();
        if self.calls.send((req, reply)).await.is_err() {
            return unavailable();
        }
        wait.await.unwrap_or_else(|_| unavailable())
    }
    async fn stop(&mut self) {
        if let Some(signal) = self.shutdown.take() {
            let _ = signal.send(());
            let _ = (&mut self.done).await;
        }
    }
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
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _=stop=>{let _=process.stop().await;}
            _=serve(&core,&id,&mut process,rx,changes)=>{core.addon_unavailable(&id);}
        }
        let _ = done.send(());
    });
    Ok(updates)
}

async fn serve(
    core: &Core,
    id: &EngineId,
    process: &mut Process,
    mut calls: mpsc::Receiver<Call>,
    mut changes: watch::Receiver<BTreeSet<String>>,
) -> std::io::Result<()> {
    let mut listening = true;
    let mut sequence = 0;
    let mut serial = 0u64;
    let mut pending: Option<oneshot::Sender<Outcome>> = None;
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
                serial+=1;
                req.id=serial;
                deadline.as_mut().reset(tokio::time::Instant::now()+Duration::from_millis(timeout_ms(id.as_str(),&req.method)));
                pending=Some(reply);
                send(&mut process.input,&Envelope::Request(req)).await?;
            }
            _=&mut deadline,if pending.is_some()=>{
                if let Some(reply)=pending.take(){
                    let _=reply.send(Outcome::error(ErrorCode::Timeout,"Request timed out."));
                }
            }
            frame=process.output.receive()=>match frame? {
                Envelope::Reply(reply) if reply.id==serial && serial!=0=>{
                    if let Some(target)=pending.take(){let _=target.send(reply.outcome);}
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
