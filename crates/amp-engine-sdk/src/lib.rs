pub mod app_updates;
pub mod lan;
pub mod made_books;
pub mod podcast_cues;
#[cfg(any(test, target_os = "android"))]
pub mod shelf_pages;
pub use amp_api::*;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[async_trait]
pub trait Engine: Send + 'static {
    fn manifest(&self) -> Manifest;
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError>;
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome;
    /// Stateless reads may opt in to bounded concurrency under Core supervision.
    fn read_task(
        &self,
        _req: &Request,
        _ctx: &Ctx,
    ) -> Option<std::pin::Pin<Box<dyn std::future::Future<Output = Outcome> + Send>>> {
        None
    }
    async fn stop(&mut self);
}

#[async_trait]
pub trait Backend: Send + Sync {
    fn announce(&self, id: &EngineId, topic: &str, data: Value);
    async fn ask(&self, from: &EngineId, engine: EngineId, method: &str, params: Value) -> Outcome;
    async fn companion(&self, _from: &EngineId, _request: Request) -> Outcome {
        Outcome::error(ErrorCode::Denied, "Companion routing is unavailable.")
    }
    async fn paired(&self, _from: &EngineId, _device: String, _request: Request) -> Outcome {
        Outcome::error(ErrorCode::Denied, "Paired routing is unavailable.")
    }
    /// Server only: run a request with the host's own UI rights, for an unlocked server
    /// admin using the native remote view. Core refuses every other caller.
    async fn local_admin(&self, _from: &EngineId, _request: Request) -> Outcome {
        Outcome::error(ErrorCode::Denied, "Admin routing is unavailable.")
    }
    fn get(&self, id: &EngineId) -> Value;
    fn set(&self, id: &EngineId, value: Value) -> Result<(), ApiError>;
}

#[derive(Clone)]
pub struct Ctx {
    id: EngineId,
    dir: PathBuf,
    backend: Arc<dyn Backend>,
}
impl Ctx {
    pub fn new(id: EngineId, dir: PathBuf, backend: Arc<dyn Backend>) -> Self {
        Self { id, dir, backend }
    }
    pub fn announce(&self, topic: &str, data: impl Serialize) {
        if let Ok(value) = serde_json::to_value(data) {
            self.backend.announce(&self.id, topic, value)
        }
    }
    pub async fn ask(&self, engine: &str, method: &str, params: impl Serialize) -> Outcome {
        let Ok(id) = EngineId::new(engine) else {
            return Outcome::error(ErrorCode::BadParams, "Invalid engine ID.");
        };
        let Ok(value) = serde_json::to_value(params) else {
            return Outcome::error(ErrorCode::BadParams, "Invalid parameters.");
        };
        self.backend.ask(&self.id, id, method, value).await
    }
    pub async fn companion(&self, request: Request) -> Outcome {
        self.backend.companion(&self.id, request).await
    }
    pub async fn paired(&self, device: String, request: Request) -> Outcome {
        self.backend.paired(&self.id, device, request).await
    }
    pub async fn local_admin(&self, request: Request) -> Outcome {
        self.backend.local_admin(&self.id, request).await
    }
    pub fn settings(&self) -> EngineSettings {
        EngineSettings(self.clone())
    }
    pub fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }
}
pub struct EngineSettings(Ctx);
impl EngineSettings {
    pub fn get(&self) -> Value {
        self.0.backend.get(&self.0.id)
    }
    pub fn set(&self, value: Value) -> Result<(), ApiError> {
        self.0.backend.set(&self.0.id, value)
    }
}

#[derive(Default)]
pub struct FakeCore {
    pub events: Mutex<Vec<Announcement>>,
    pub calls: Mutex<Vec<Request>>,
    pub replies: Mutex<HashMap<String, Outcome>>,
    settings: Mutex<HashMap<EngineId, Value>>,
}
impl FakeCore {
    pub fn ctx(self: &Arc<Self>, id: EngineId, dir: PathBuf) -> Ctx {
        Ctx::new(id, dir, self.clone())
    }
}
#[async_trait]
impl Backend for FakeCore {
    fn announce(&self, id: &EngineId, topic: &str, data: Value) {
        let mut events = self.events.lock().unwrap();
        let seq = events
            .iter()
            .rev()
            .find(|a| &a.engine == id)
            .map_or(1, |a| a.seq + 1);
        events.push(Announcement {
            engine: id.clone(),
            topic: topic.into(),
            seq,
            data,
        });
    }
    async fn ask(&self, from: &EngineId, engine: EngineId, method: &str, params: Value) -> Outcome {
        let key = format!("{engine}.{method}");
        let mut calls = self.calls.lock().unwrap();
        let id = calls.len() as u64 + 1;
        calls.push(Request {
            id,
            engine,
            method: method.into(),
            params,
            origin: Origin::Engine {
                engine: from.clone(),
            },
        });
        self.replies
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .unwrap_or_else(|| Outcome::error(ErrorCode::NotInstalled, "No fake reply configured."))
    }
    fn get(&self, id: &EngineId) -> Value {
        self.settings
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}))
    }
    fn set(&self, id: &EngineId, value: Value) -> Result<(), ApiError> {
        self.settings.lock().unwrap().insert(id.clone(), value);
        Ok(())
    }
}

#[test]
fn settings_are_scoped() {
    let core = Arc::new(FakeCore::default());
    let a = core.ctx("a".parse().unwrap(), PathBuf::new());
    let b = core.ctx("b".parse().unwrap(), PathBuf::new());
    a.settings()
        .set(serde_json::json!({"enabled":true}))
        .unwrap();
    assert_ne!(a.settings().get(), b.settings().get());
}
