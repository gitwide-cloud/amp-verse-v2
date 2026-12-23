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
    async fn handle(&mut self, r: Request, _: &Ctx) -> Outcome {
        let (tx, rx) = oneshot::channel();
        if self.calls.send((r, tx)).await.is_ok()
            && let Ok(o) = rx.await
        {
            return o;
        }
        Outcome::error(ErrorCode::Failed, "The host disconnected.")
    }
    async fn stop(&mut self) {}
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
    let id = env::var("AMP_ADDON_ID").map_err(|_| invalid())?;
    let dir = PathBuf::from(env::var_os("AMP_ADDON_DATA").ok_or_else(invalid)?);
    let manifest: Value = serde_json::from_slice(&std::fs::read("addon.json")?)?;
    let mut input = Reader::new(BufReader::new(tokio::io::stdin()));
    let mut output = tokio::io::stdout();
    let Envelope::Request(hello) = input.receive().await? else {
        return Err(invalid());
    };
    if hello.method != "hello"
        || hello.params["api"] != 1
        || hello.engine.as_str() != id
        || manifest["id"] != id
        || !dir.is_absolute()
    {
        return Err(invalid());
    }
    let (core, mut calls_rx) = start(dir, &manifest, engines).await?;
    let mut pending = std::collections::BTreeMap::<u64, oneshot::Sender<Outcome>>::new();
    let mut serial = 0;
    let mut tasks = tokio::task::JoinSet::new();
    send(
        &mut output,
        &Envelope::Reply(Reply {
            id: hello.id,
            outcome: Outcome::Ok(json!({"manifest":manifest})),
        }),
    )
    .await?;
    loop {
        tokio::select! {
        frame=input.receive()=>match frame? {
        Envelope::Request(r) if r.method=="stop" && r.id==u64::MAX =>break,
        Envelope::Request(mut r) if r.engine.as_str()==id && tasks.len()<16=>{
           let (target,method)=if let Some(m)=r.method.strip_prefix("ai."){("dj.ai",m)}else if let Some(m)=r.method.strip_prefix("discord."){("discord",m)}else{(name,r.method.as_str())};
           r.engine=target.parse().map_err(|_|invalid())?;
           r.method=method.to_owned();
           let router=core.clone();
           tasks.spawn(async move{router.request(r,Origin::LocalUi).await});
        }
        Envelope::Reply(reply)=>{if let Some(wait)=pending.remove(&reply.id){let _=wait.send(reply.outcome);}}
        Envelope::Announcement(_)=>{}
        _=>return Err(invalid()),
        },
        Some((mut req,tx))=calls_rx.recv()=>{
           pending.retain(|_,p|!p.is_closed());
           serial+=1;
           req.id=serial;
           pending.insert(serial,tx);
           send(&mut output,&Envelope::Request(req)).await?;
        }
        Some(result)=tasks.join_next()=>send(&mut output,&Envelope::Reply(result.map_err(|_|invalid())?)).await?,
        }
    }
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
        ("genius", "result"),
        ("library", "song songs stats artwork"),
        (
            "player",
            "play pause stop next previous seek queue set_queue enqueue",
        ),
        ("playlists", "list get play"),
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
mod tests {
    use super::*;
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
}
