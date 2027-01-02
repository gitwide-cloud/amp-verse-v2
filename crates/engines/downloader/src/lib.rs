mod providers;
mod requests;
mod transfers;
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
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioStream {
    #[default]
    Auto,
    Aac,
    Opus,
    Mp3,
}
#[derive(Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum PreferredStream {
    Opus,
    M4a,
    Mp3,
}
impl PreferredStream {
    fn select(self, available: &[AudioStream]) -> AudioStream {
        let stream = match self {
            Self::Opus => AudioStream::Opus,
            Self::M4a => AudioStream::Aac,
            Self::Mp3 => AudioStream::Mp3,
        };
        if available.contains(&stream) {
            stream
        } else {
            AudioStream::Auto
        }
    }
}
fn valid_link(registry: &provider::Registry, name: &str, link: &str) -> bool {
    url::Url::parse(link).is_ok_and(|u| {
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.fragment().is_none()
            && registry.find(&u).is_ok_and(|v| v.name() == name)
    })
}
mod imports;
mod m3u;
mod preview;
pub use preview::{Resolve, ResolvedList, ResolvedTrack};
mod upload;
pub use upload::{UploadSource, UploadedSource};
mod source;
pub use source::{RemoveSource, SourcePath, SourceReview};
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
    #[ts(optional)]
    pub title: Option<String>,
    #[ts(optional)]
    pub artist: Option<String>,
    #[ts(optional)]
    pub stream: Option<PreferredStream>,
    #[ts(optional)]
    pub audio_stream: Option<AudioStream>,
    #[ts(optional)]
    pub destination: Option<Destination>,
    #[ts(optional)]
    pub folder: Option<String>,
    pub provider: String,
    pub item: String,
    pub format: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Destination {
    Downloads,
    Lab,
    Library,
    Folder,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ReadCompleted {
    pub job: u32,
    pub index: usize,
    #[ts(type = "number")]
    pub offset: u64,
}
#[derive(Serialize, TS)]
pub struct CompletedChunk {
    pub transfer_id: String,
    pub name: String,
    #[ts(type = "number")]
    pub offset: u64,
    #[ts(type = "number")]
    pub length: u64,
    pub data: String,
}
#[derive(Deserialize, TS)]
pub struct Cancel {
    pub job: u32,
}
#[derive(Serialize, TS)]
pub struct Job {
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    pub retryable: bool,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    pub transfer_id: String,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<Destination>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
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
    imports: imports::Imports,
    cleanup: tokio::task::JoinSet<()>,
    providers: Option<PathBuf>,
    pending: Option<source::Snapshot>,
    mobile: source::Mobile,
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
        match m {
            "imports" => Ok(self.imports.recent()),
            "read_completed" | "queue" | "cancel" | "retry_failed" => {
                self.transfer(m, p, ctx).await
            }
            "upload_source" | "remove_source" | "inspect_source" | "add_source"
            | "sync_sources" => self.manage_provider(m, p, ctx).await,
            _ => self.provider_request(m, p, ctx).await,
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
                MethodSpec {
                    allowed: vec![OriginKind::Engine],
                    ..MethodSpec::local("export_sources")
                },
                MethodSpec {
                    allowed: vec![OriginKind::Engine],
                    ..MethodSpec::local("sync_sources")
                },
                MethodSpec::local("providers"),
                MethodSpec::local("detect"),
                MethodSpec::local("upload_source"),
                MethodSpec::local("remove_source"),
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
                MethodSpec {
                    timeout_ms: 60000,
                    ..MethodSpec::local("resolve")
                },
                MethodSpec {
                    timeout_ms: 60000,
                    ..MethodSpec::local("import_playlist")
                },
                MethodSpec::local("download"),
                MethodSpec::local("queue"),
                MethodSpec::local("imports"),
                MethodSpec::local("read_completed"),
                MethodSpec::local("cancel"),
                MethodSpec::local("retry_failed"),
            ],
            topics: vec![
                "downloader.queue".into(),
                "downloader.providers".into(),
                "downloader.import_progress".into(),
            ],
            module: Some("downloader".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        let dir = ctx.data_dir().join("staging");
        self.cleanup.spawn(async move {
            loop {
                let root = dir.clone();
                let _ = tokio::task::spawn_blocking(move || upload::sweep(&root, "")).await;
                tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            }
        });
        self.queue.ctx = Some(ctx);
        Ok(())
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        if matches!(r.method.as_str(), "export_sources" | "sync_sources")
            && !matches!(&r.origin, Origin::Engine {engine} if engine.as_str()=="server")
        {
            return Outcome::error(ErrorCode::Denied, "Only Server can sync download sources.");
        }
        match self.run(&r.method, r.params, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.pending = None;
        self.cleanup.abort_all();
        self.queue.cancel_all();
    }
}
#[cfg(test)]
mod tests;
