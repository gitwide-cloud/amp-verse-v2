use amp_engine_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the request parameters.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "The operation could not be completed.")
}
fn parse<T: serde::de::DeserializeOwned>(p: Value) -> Result<T, ApiError> {
    serde_json::from_value(p).map_err(|_| bad())
}
mod source;
pub use source::{SourcePath, SourceReview};
pub mod engine;
pub mod name_match;
pub mod plugin_queue;
pub mod provider;
pub mod transcode;
use std::path::PathBuf;
#[derive(Deserialize, TS)]
pub struct Search {
    pub provider: String,
    pub query: String,
}
#[derive(Deserialize, TS)]
pub struct Download {
    pub provider: String,
    pub item: String,
    pub format: Option<String>,
}
#[derive(Deserialize, TS)]
pub struct Cancel {
    pub job: u32,
}
#[derive(Serialize, TS)]
pub struct Job {
    pub job: u32,
    pub phase: String,
    pub title: String,
    pub detail: String,
    pub files: usize,
    pub done: usize,
    pub total: usize,
    pub failed: usize,
}
#[derive(Default)]
pub struct Downloader {
    providers: Option<PathBuf>,
    pending: Option<source::Snapshot>,
    queue: plugin_queue::Queue,
}
impl Downloader {
    pub fn trusted(dir: PathBuf) -> Self {
        Self {
            providers: Some(dir),
            ..Self::default()
        }
    }
    fn jobs(&self) -> Vec<Job> {
        self.queue.jobs()
    }
    async fn run(&mut self, m: &str, p: Value, ctx: &Ctx) -> Result<Value, ApiError> {
        if m == "queue" {
            return Ok(json!(self.jobs()));
        }
        if m == "cancel" {
            let id = parse::<Cancel>(p)?.job;
            if !self.jobs().iter().any(|j| j.job == id) {
                return Err(bad());
            }
            self.queue.cancel(id.into());
            return Ok(Value::Null);
        }
        if matches!(m, "inspect_source" | "add_source") {
            let path = parse::<SourcePath>(p)?.path;
            if m == "inspect_source" {
                self.pending = None;
                let snapshot = tokio::task::spawn_blocking(move || source::inspect(path))
                    .await
                    .map_err(|_| failed())?
                    .map_err(source::error)?;
                let review = json!(snapshot.review);
                self.pending = Some(snapshot);
                return Ok(review);
            }
            let snapshot = self
                .pending
                .take()
                .filter(|s| s.path == path)
                .ok_or_else(|| source::error("Check this source before adding it."))?;
            let dir = self.providers.clone().ok_or_else(failed)?;
            return tokio::task::spawn_blocking(move || snapshot.install(&dir))
                .await
                .map_err(|_| failed())?
                .map_err(source::error);
        }
        let Some(dir) = &self.providers else {
            if m == "providers" {
                return Ok(json!([]));
            }
            return Err(ApiError::new(
                ErrorCode::NotInstalled,
                "Install a download provider first.",
            ));
        };
        let registry = provider::Registry::load(dir).map_err(|_| failed())?;
        if m == "providers" {
            return Ok(json!(
                registry.all().iter().map(|p| p.name()).collect::<Vec<_>>()
            ));
        }
        let name = p["provider"].as_str().ok_or_else(bad)?;
        let selected = registry
            .all()
            .iter()
            .find(|v| v.name() == name)
            .ok_or_else(bad)?;
        let valid = |link: &str| {
            url::Url::parse(link).is_ok_and(|u| {
                u.scheme() == "https"
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.fragment().is_none()
                    && registry.find(&u).is_ok_and(|v| v.name() == name)
            })
        };
        match m {
            "search" => {
                let q = parse::<Search>(p.clone())?.query;
                if q.trim().is_empty() || q.len() > 512 {
                    return Err(bad());
                }
                if valid(&q) {
                    return Ok(json!([{"item":q}]));
                }
                let v = provider::process::call(selected, json!({"verb":"search","query":q}))
                    .await
                    .map_err(|_| failed())?;
                let results = v["items"]
                    .as_array()
                    .ok_or_else(failed)?
                    .iter()
                    .take(100)
                    .filter_map(|i| {
                        let link = i["url"].as_str()?;
                        if !valid(link) {
                            return None;
                        }
                        Some(json!({"item":link,"title":i["title"].as_str().unwrap_or_default()}))
                    })
                    .collect::<Vec<_>>();
                Ok(json!(results))
            }
            "download" => {
                let d: Download = parse(p.clone())?;
                if !valid(&d.item) || d.item.len() > 4096 {
                    return Err(bad());
                }
                let format = d.format.unwrap_or_else(|| "Original".into());
                if !matches!(format.as_str(), "Original" | "MP3" | "M4A") {
                    return Err(bad());
                }
                let converter = std::env::var_os("AMP_CONVERTER")
                    .map(PathBuf::from)
                    .unwrap_or_default();
                if format != "Original" && (!converter.is_absolute() || !converter.is_file()) {
                    return Err(ApiError::new(
                        ErrorCode::NotInstalled,
                        "Install the converter first.",
                    ));
                }
                let spec = plugin_queue::Spec {
                    bindings: vec![],
                    title: d.provider,
                    source: String::new(),
                    urls: vec![d.item],
                    local: None,
                    out: ctx.data_dir().join("downloads"),
                    providers: dir.clone(),
                    converter,
                    format,
                    bitrate: "256".into(),
                };
                let job = self
                    .queue
                    .enqueue(spec)
                    .map_err(|_| ApiError::new(ErrorCode::Busy, "Download queue is full."))?;
                Ok(json!({"job":job}))
            }
            _ => Err(bad()),
        }
    }
}

#[async_trait::async_trait]
impl Engine for Downloader {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "downloader".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: vec![
                MethodSpec::local("providers"),
                MethodSpec {
                    timeout_ms: 30000,
                    ..MethodSpec::local("inspect_source")
                },
                MethodSpec {
                    timeout_ms: 30000,
                    ..MethodSpec::local("add_source")
                },
                MethodSpec {
                    timeout_ms: 30000,
                    ..MethodSpec::local("search")
                },
                MethodSpec::local("download"),
                MethodSpec::local("queue"),
                MethodSpec::local("cancel"),
            ],
            topics: vec!["downloader.queue".into()],
            module: Some("downloader".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        self.providers
            .get_or_insert_with(|| ctx.data_dir().join("providers"));
        self.queue.ctx = Some(ctx);
        Ok(())
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        match self.run(&r.method, r.params, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.pending = None;
        self.queue.cancel_all();
    }
}
#[cfg(test)]
mod tests;
