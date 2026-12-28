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
        if m == "imports" {
            return Ok(self.imports.recent());
        }
        if m == "read_completed" {
            let request: ReadCompleted = parse(p)?;
            let (path, transfer_id) = self
                .queue
                .completed_file(request.job, request.index)
                .ok_or_else(bad)?;
            let mut chunk = read_chunk(ctx, path, transfer_id, request.offset).await?;
            if request.offset == 0
                && let Some(source) = self.queue.source(request.job)
            {
                chunk["source"] = json!(source);
            }
            return Ok(chunk);
        }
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
        if m == "upload_source" {
            let dir = ctx.data_dir().join("staging");
            let chunk = parse(p)?;
            return tokio::task::spawn_blocking(move || upload::append(&dir, chunk))
                .await
                .map_err(|_| failed())?;
        }
        let managed = ctx.data_dir().join("providers");
        if m == "remove_source" {
            let name = parse::<RemoveSource>(p)?.name;
            if self.queue.using_provider(&name) {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Wait for this source's active downloads to finish.",
                ));
            }
            let key = name.clone();
            tokio::task::spawn_blocking(move || source::remove(&managed, &key))
                .await
                .map_err(|_| failed())?
                .map_err(source::error)?;
            self.pending = None;
            ctx.announce(
                "downloader.providers",
                json!({"name":name,"action":"removed"}),
            );
            return Ok(Value::Null);
        }
        if matches!(m, "inspect_source" | "add_source") {
            if let Some(device) = p.get("_device") {
                upload::authorize(
                    &ctx.data_dir().join("staging"),
                    device.as_str().ok_or_else(bad)?,
                    p["path"].as_str().ok_or_else(bad)?,
                )?;
            }
            let request = parse::<SourcePath>(p)?;
            let path = request.path.clone();
            if m == "inspect_source" {
                self.pending = None;
                let trusted = self.providers.clone();
                let snapshot = tokio::task::spawn_blocking(move || {
                    let mut snapshot = source::inspect(path)?;
                    snapshot.inspect_conflict(&managed, trusted.as_deref())?;
                    Ok::<_, &'static str>(snapshot)
                })
                .await
                .map_err(|_| failed())?
                .map_err(source::error)?;
                let review = json!(snapshot.review);
                if !cfg!(target_os = "android") || snapshot.review.runtime == "direct" {
                    self.pending = Some(snapshot);
                }
                return Ok(review);
            }
            if cfg!(target_os = "android")
                && !self
                    .pending
                    .as_ref()
                    .is_some_and(|s| s.review.runtime == "direct")
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Android requires a direct audio source without a program.",
                ));
            }
            let snapshot = self
                .pending
                .take()
                .filter(|s| s.path == path)
                .ok_or_else(|| source::error("Check this source before adding it."))?;
            if request.conflict.as_deref() == Some("replace")
                && self.queue.using_provider(&snapshot.review.name)
            {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Wait for this source's active downloads to finish.",
                ));
            }
            let review = snapshot
                .install(managed, self.providers.clone(), request)
                .await
                .map_err(source::error)?;
            ctx.announce(
                "downloader.providers",
                json!({"name":review["name"],"action":"added"}),
            );
            return Ok(review);
        }
        if m == "sync_sources" {
            return source::apply(ctx, p);
        }
        let mut registry = provider::Registry::sources(&managed, self.providers.as_deref())
            .map_err(|_| failed())?;
        if m == "export_sources" {
            return source::export(&registry);
        }
        registry.include_mirror(ctx).map_err(|_| failed())?;
        if registry.all().is_empty() {
            if m == "providers" {
                return Ok(json!([]));
            }
            if m == "detect" {
                return Ok(json!({"provider":null}));
            }
            return Err(ApiError::new(
                ErrorCode::NotInstalled,
                "Install a download provider first.",
            ));
        };

        // Which source handles a pasted link (issue 360: the screen picks the source for you).
        if m == "detect" {
            let found = p["url"]
                .as_str()
                .and_then(|u| url::Url::parse(u.trim()).ok())
                .and_then(|u| {
                    registry
                        .all()
                        .iter()
                        .find(|v| v.accepts(&u))
                        .map(|v| v.name().to_string())
                });
            return Ok(json!({"provider":found}));
        }
        if m == "providers" {
            if p["details"] == true {
                return Ok(json!(
                    registry
                        .all()
                        .iter()
                        .map(|v| {
                            let removable = source::managed_root(&managed, v.name())
                                .and_then(|root| root.canonicalize().map_err(|_| "Invalid source folder."))
                                .is_ok_and(|root| root == v.dir);
                            let mut row = json!({"name":v.name(),"audio_streams":v.streams(),"removable":removable});
                            if v.dir.as_os_str().is_empty() {
                                row["synced"] = json!(true);
                            }
                            row
                        })
                        .collect::<Vec<_>>()
                ));
            }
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
        let valid = |link: &str| valid_link(&registry, name, link);
        match m {
            "resolve" | "import_playlist" => {
                let url = p["url"].as_str().ok_or_else(bad)?;
                if selected.extractor() && !valid(url) {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Paste an HTTPS link from a host listed by this source.",
                    ));
                }
                if selected.direct() && !valid(url) {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Paste a direct HTTPS audio file link from a host listed by this source.",
                    ));
                }
                let stream = parse::<Resolve>(p.clone())?
                    .audio_stream
                    .unwrap_or_default();
                if !selected.streams().contains(&stream) {
                    return Err(bad());
                }
                if m == "import_playlist" {
                    let source = selected.clone();
                    let link = url.to_owned();
                    let read = async move {
                        let valid = |link: &str| valid_link(&registry, source.name(), link);
                        preview::resolve(&source, &link, valid, stream).await
                    };
                    return self.imports.begin(ctx, name, url, read, &mut self.cleanup);
                }
                let list = preview::resolve(selected, url, valid, stream).await?;
                self.imports.remember(name, url, &list);
                m3u::preview(ctx, list, url).await
            }
            "search" => {
                let q = parse::<Search>(p.clone())?.query;
                if q.trim().is_empty() || q.len() > 512 {
                    return Err(bad());
                }
                if valid(&q) {
                    return Ok(json!([{"item":q}]));
                }
                if selected.direct() {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Paste a direct HTTPS audio file link from a host listed by this source.",
                    ));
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
                if !matches!(
                    format.as_str(),
                    "Original" | "MP3" | "Opus" | "FLAC" | "M4A"
                ) {
                    return Err(bad());
                }
                // Android and the isolated package ship the Rust converter.
                #[cfg(target_os = "android")]
                let converter = PathBuf::new();
                #[cfg(not(target_os = "android"))]
                let converter = std::env::var_os("AMP_CONVERTER")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute() && path.is_file())
                    .unwrap_or_default();
                if (d.destination == Some(Destination::Folder)) != d.folder.is_some()
                    || d.folder.as_ref().is_some_and(|f| {
                        f.trim().is_empty() || f.len() > 4096 || f.chars().any(char::is_control)
                    })
                {
                    return Err(bad());
                }
                let available = selected.streams();
                let audio_stream = d
                    .audio_stream
                    .or_else(|| d.stream.map(|s| s.select(&available)))
                    .unwrap_or_default();
                if !available.contains(&audio_stream) {
                    return Err(bad());
                }
                let spec = plugin_queue::Spec {
                    audio_stream,
                    direct: selected.direct(),
                    destination: d.destination,
                    folder: d.folder,
                    bindings: vec![],
                    title: d.provider,
                    source: String::new(),
                    urls: vec![d.item],
                    local: None,
                    out: ctx.data_dir().join("downloads"),
                    providers: selected.dir.parent().map(PathBuf::from).unwrap_or_default(),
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

async fn read_chunk(
    ctx: &Ctx,
    path: PathBuf,
    transfer_id: String,
    offset: u64,
) -> Result<Value, ApiError> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let root = tokio::fs::canonicalize(ctx.data_dir())
        .await
        .map_err(|_| failed())?
        .join("downloads");
    let resolved = tokio::fs::canonicalize(&path).await.map_err(|_| failed())?;
    if resolved.parent() != Some(root.as_path())
        || !tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|_| failed())?
            .is_file()
    {
        return Err(bad());
    }
    let name = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.contains(['/', '\\', ':']) && !s.chars().any(char::is_control))
        .ok_or_else(bad)?
        .to_owned();
    let mut file = tokio::fs::File::open(resolved)
        .await
        .map_err(|_| failed())?;
    let length = file.metadata().await.map_err(|_| failed())?.len();
    if offset > length || length > 9_007_199_254_740_991 {
        return Err(bad());
    }
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|_| failed())?;
    let mut chunk = vec![0; (length - offset).min(192 * 1024) as usize];
    file.read_exact(&mut chunk).await.map_err(|_| failed())?;
    Ok(json!(CompletedChunk {
        transfer_id,
        name,
        offset,
        length,
        data: STANDARD.encode(chunk)
    }))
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
