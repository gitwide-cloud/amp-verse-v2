//! Serial transfer queue. UI notifications follow state changes, never a timer.
use crate::{
    engine::{self, Format, Options},
    provider::Registry,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::task::AbortHandle;

const MAX_JOBS: usize = 200;
// Keep the existing average memory allowance per job, including reserved output paths.
const QUEUE_BYTES: usize = MAX_JOBS * 12_500;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub import_id: String,
    pub row_id: String,
    pub url: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Completion {
    pub path: PathBuf,
    pub binding: Binding,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    #[serde(default)]
    pub audio_stream: crate::AudioStream,
    #[serde(default)]
    pub direct: bool,
    pub destination: Option<crate::Destination>,
    pub folder: Option<String>,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    pub title: String,
    #[serde(default)]
    pub source: String,
    pub urls: Vec<String>,
    pub local: Option<PathBuf>,
    pub out: PathBuf,
    pub providers: PathBuf,
    pub converter: PathBuf,
    pub format: String,
    pub bitrate: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Failure {
    pub song: usize,
    pub url: String,
    pub message: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub stream: Option<String>,
    #[serde(default = "transfer_id")]
    pub transfer_id: String,
    #[serde(default)]
    pub completions: Vec<Completion>,
    pub id: u64,
    pub spec: Spec,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub failed: usize,
    pub detail: String,
    pub files: Vec<PathBuf>,
    #[serde(default)]
    pub failures: Vec<Failure>,
}
fn transfer_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
struct Control {
    cancelled: AtomicBool,
    abort: Mutex<Option<AbortHandle>>,
}
struct Item {
    record: Record,
    control: Arc<Control>,
}
#[derive(Default)]
struct Inner {
    items: Vec<Item>,
    running: bool,
    next: u64,
}
#[derive(Clone, Default)]
pub struct Queue {
    pub(super) ctx: Option<amp_engine_sdk::Ctx>,
    inner: Arc<Mutex<Inner>>,
}
impl Queue {
    fn announce(&self, job: u64, phase: &str) {
        if let Some(ctx) = &self.ctx {
            ctx.announce(
                "downloader.queue",
                serde_json::json!({"job":job,"phase":phase}),
            );
        }
    }
    pub fn restore(value: &Value) -> Self {
        let queue = Self::default();
        if let Ok(records) = serde_json::from_value::<Vec<Record>>(value.clone()) {
            let mut inner = queue.inner.lock().unwrap_or_else(|e| e.into_inner());
            for mut record in records.into_iter().take(MAX_JOBS) {
                inner.next = inner.next.max(record.id);
                if matches!(
                    record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting" | "Canceling"
                ) {
                    record.phase = "Interrupted".into();
                    record.detail = "App closed. Retry explicitly to continue.".into();
                }
                inner.items.push(Item {
                    record,
                    control: Arc::new(Control {
                        cancelled: AtomicBool::new(false),
                        abort: Mutex::new(None),
                    }),
                });
            }
        }
        queue
    }
    pub(super) fn using_provider(&self, name: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .iter()
            .any(|item| {
                item.record.spec.title.eq_ignore_ascii_case(name)
                    && matches!(
                        item.record.phase.as_str(),
                        "Queued" | "Downloading" | "Converting" | "Canceling"
                    )
            })
    }
    pub(super) fn jobs(&self) -> Vec<crate::Job> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .items
            .iter()
            .map(|item| {
                let r = &item.record;
                let mut title = r.spec.title.clone();
                if let Some(mut link) = r.spec.urls.first().and_then(|u| url::Url::parse(u).ok()) {
                    link.set_query(None);
                    link.set_fragment(None);
                    if link.username().is_empty() && link.password().is_none() {
                        title = format!("{title} — {link}");
                    }
                }
                crate::Job {
                    stream: r.stream.clone(),
                    transfer_id: r.transfer_id.clone(),
                    destination: r.spec.destination,
                    folder: r.spec.folder.clone(),
                    job: r.id as u32,
                    title,
                    phase: r.phase.clone(),
                    // Provider errors may include local paths or signed URLs.
                    detail: if r.failed > 0 {
                        format!("{} song(s) failed", r.failed)
                    } else {
                        r.detail.clone()
                    },
                    files: r.files.len(),
                    done: r.done,
                    total: r.total,
                    failed: r.failed,
                }
            })
            .collect()
    }
    pub fn snapshot(&self) -> Value {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::to_value(inner.items.iter().map(|i| &i.record).collect::<Vec<_>>())
            .unwrap_or_default()
    }
    pub(super) fn completed_file(&self, job: u32, index: usize) -> Option<(PathBuf, String)> {
        let inner = self.inner.lock().ok()?;
        let r = &inner
            .items
            .iter()
            .find(|item| item.record.id == u64::from(job))?
            .record;
        Some((r.files.get(index)?.clone(), r.transfer_id.clone()))
    }
    pub(super) fn source(&self, job: u32) -> Option<String> {
        let inner = self.inner.lock().ok()?;
        let spec = &inner
            .items
            .iter()
            .find(|i| i.record.id == u64::from(job))?
            .record
            .spec;
        if !matches!(
            spec.destination,
            Some(
                crate::Destination::Library
                    | crate::Destination::Folder
                    | crate::Destination::Downloads
            )
        ) || spec.urls.len() != 1
        {
            return None;
        }
        use sha2::{Digest, Sha256};
        let source = format!("{} {}", spec.title, spec.urls.first()?);
        Some(format!(
            "song_{:x}",
            Sha256::digest(source.replace('\\', "/").as_bytes())
        ))
    }
    pub fn completed(&self) -> Vec<PathBuf> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .iter()
            .flat_map(|i| i.record.files.clone())
            .collect()
    }
    pub fn enqueue(&self, spec: Spec) -> Result<u64, String> {
        if spec.local.is_none() && spec.urls.is_empty() {
            return Err("Choose at least one song.".into());
        }
        let mut inner = self.inner.lock().map_err(|_| "Queue unavailable")?;
        if let Some(item) = inner.items.iter().find(|i| {
            i.record.spec == spec
                && matches!(
                    i.record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting" | "Canceling"
                )
        }) {
            return Ok(item.record.id);
        }
        if inner
            .items
            .iter()
            .filter(|i| {
                matches!(
                    i.record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting" | "Canceling"
                )
            })
            .count()
            >= MAX_JOBS
        {
            return Err("Queue full. Let a job finish first.".into());
        }
        let size = serde_json::to_vec(&spec).map_err(|e| e.to_string())?.len();
        if size > 200_000 {
            return Err("Selection is too large. Queue fewer songs at a time.".into());
        }
        while inner.items.len() >= MAX_JOBS {
            let Some(index) = inner.items.iter().position(|i| {
                i.record.completions.is_empty()
                    && !matches!(
                        i.record.phase.as_str(),
                        "Queued" | "Downloading" | "Converting" | "Canceling"
                    )
            }) else {
                return Err("Queue history is full. Clear finished jobs first.".into());
            };
            inner.items.remove(index);
        }
        let budget = |spec: &Spec| {
            serde_json::to_vec(spec)
                .map_or(usize::MAX / 2, |v| v.len())
                .saturating_add(
                    spec.urls
                        .len()
                        .max(1)
                        .saturating_mul(spec.out.to_string_lossy().len() + 260),
                )
                .saturating_add(1024)
        };
        let used = inner
            .items
            .iter()
            .map(|i| {
                if matches!(
                    i.record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting" | "Canceling"
                ) {
                    budget(&i.record.spec)
                } else {
                    // Finished/interrupted jobs cannot create more output paths.
                    // Reserve their actual retained data, not a hypothetical full batch.
                    serde_json::to_vec(&i.record).map_or(usize::MAX / 2, |v| v.len())
                }
            })
            .sum::<usize>();
        if used.saturating_add(budget(&spec)) > QUEUE_BYTES {
            return Err("Queue history is full. Clear finished jobs first.".into());
        }
        inner.next += 1;
        let id = inner.next;
        let total = if spec.local.is_some() {
            1
        } else {
            spec.urls.len()
        };
        inner.items.push(Item {
            record: Record {
                stream: None,
                transfer_id: transfer_id(),
                completions: Vec::new(),
                id,
                spec,
                phase: "Queued".into(),
                done: 0,
                total,
                failed: 0,
                detail: "Waiting to start".into(),
                files: Vec::new(),
                failures: Vec::new(),
            },
            control: Arc::new(Control {
                cancelled: AtomicBool::new(false),
                abort: Mutex::new(None),
            }),
        });
        self.announce(id, "Queued");
        let start = !inner.running;
        if start {
            inner.running = true;
        }
        drop(inner);
        if start {
            let queue = self.clone();
            tokio::spawn(async move {
                queue.run().await;
            });
        }

        Ok(id)
    }
    pub fn cancel(&self, id: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(item) = inner.items.iter_mut().find(|i| {
            i.record.id == id
                && matches!(
                    i.record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting" | "Canceling"
                )
        }) {
            if item.control.cancelled.swap(true, Ordering::AcqRel) {
                return;
            }
            if let Ok(handle) = item.control.abort.lock()
                && let Some(handle) = handle.as_ref()
            {
                handle.abort();
            }
            item.record.phase = if item.record.phase == "Queued" {
                "Canceled"
            } else {
                "Canceling"
            }
            .into();
            item.record.detail = "Completed files kept.".into();
            self.announce(id, &item.record.phase);
        }
        drop(inner);
    }
    pub fn cancel_all(&self) {
        let ids: Vec<_> = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .iter()
            .filter(|i| {
                matches!(
                    i.record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting"
                )
            })
            .map(|i| i.record.id)
            .collect();
        for id in ids {
            self.cancel(id);
        }
    }
    pub fn remove(&self, id: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.items.retain(|i| {
            i.record.id != id
                || !i.record.completions.is_empty()
                || matches!(
                    i.record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting" | "Canceling"
                )
        });
        drop(inner);
    }
    pub fn clear_finished(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.items.retain(|i| {
            !i.record.completions.is_empty()
                || matches!(
                    i.record.phase.as_str(),
                    "Queued" | "Downloading" | "Converting" | "Canceling"
                )
        });
        drop(inner);
    }
    /// Explicit recovery only: discard delivery bindings, never completed files.
    pub fn discard_deliveries(&self, import: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            for item in &mut inner.items {
                item.record
                    .completions
                    .retain(|c| c.binding.import_id != import);
            }
        }
    }
    pub fn acknowledge_imports(&self, receipts: &Value) {
        if let Ok(mut inner) = self.inner.lock() {
            for item in &mut inner.items {
                item.record.completions.retain(|c| {
                    !receipts.as_array().into_iter().flatten().any(|r| {
                        r["id"] == c.binding.import_id
                            && r["filled"]
                                .as_array()
                                .is_some_and(|ids| ids.iter().any(|id| id == &c.binding.row_id))
                    })
                });
            }
        }
    }
    fn update(&self, id: u64, change: impl FnOnce(&mut Record)) {
        if let Ok(mut inner) = self.inner.lock()
            && let Some(item) = inner.items.iter_mut().find(|i| i.record.id == id)
        {
            let old = item.record.phase.clone();
            change(&mut item.record);
            if old != item.record.phase {
                self.announce(id, &item.record.phase);
            }
        }
    }
    async fn run(self) {
        loop {
            let next = {
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let next = inner
                    .items
                    .iter_mut()
                    .find(|i| i.record.phase == "Queued")
                    .map(|i| {
                        i.record.phase = if i.record.spec.local.is_some() {
                            "Converting"
                        } else {
                            "Downloading"
                        }
                        .into();
                        self.announce(i.record.id, &i.record.phase);
                        (i.record.clone(), i.control.clone())
                    });
                if next.is_none() {
                    inner.running = false;
                }
                next
            };
            let Some((record, control)) = next else {
                return;
            };

            let queue = self.clone();
            let id = record.id;
            let saved = Arc::new(Mutex::new(Vec::new()));
            let completed = saved.clone();
            let task = tokio::spawn(async move {
                queue.transfer(record, completed).await;
            });
            if let Ok(mut handle) = control.abort.lock() {
                *handle = Some(task.abort_handle());
            }
            if control.cancelled.load(Ordering::Acquire) {
                task.abort();
            }
            let result = task.await;
            let files = saved.lock().map(|v| v.clone()).unwrap_or_default();
            self.update(id, |r| {
                r.files = files;
                if control.cancelled.load(Ordering::Acquire) {
                    r.phase = "Canceled".into();
                    r.detail = "Completed files kept.".into();
                } else if result.is_err() {
                    r.phase = "Failed".into();
                    r.detail = "Transfer task stopped unexpectedly. Retry this job.".into();
                } else if r.failed > 0 {
                    r.phase = "Failed".into();
                } else {
                    r.phase = "Finished".into();
                    r.detail = "Ready in the output folder".into();
                }
            });
            if let Ok(mut handle) = control.abort.lock() {
                *handle = None;
            };
        }
    }
    async fn transfer(&self, record: Record, completed: Arc<Mutex<Vec<PathBuf>>>) {
        let spec = record.spec;
        let errors = Arc::new(Mutex::new(Vec::new()));
        let opts = Options {
            input_container: Default::default(),
            audio_stream: spec.audio_stream,
            completed: Some(completed.clone()),
            errors: Some(errors.clone()),
            quiet: true,
            converter: spec.converter,
            out: spec.out,
            format: match spec.format.as_str() {
                "Original" => Format::Keep,
                "M4A" => Format::M4a,
                "Opus" => Format::Opus,
                "FLAC" => Format::Flac,
                _ => Format::Mp3,
            },
            bitrate: format!("{}k", spec.bitrate),
            json: false,
            force: false,
            dry_run: false,
        };
        if let Some(source) = spec.local {
            let result = engine::convert_local(&source, &opts).await;
            match result {
                Ok(path) => {
                    if let Ok(mut files) = completed.lock() {
                        files.push(path);
                    }
                }
                Err(error) => self.update(record.id, |r| {
                    r.failed = 1;
                    r.detail = error.to_string();
                }),
            }
            self.update(record.id, |r| r.done = 1);
            return;
        }
        let loaded = if spec.providers.as_os_str().is_empty()
            && let Some(ctx) = &self.ctx
        {
            Registry::mirror(ctx)
        } else {
            Registry::load(&spec.providers)
        };
        let registry = match loaded {
            Ok(r) => r,
            Err(error) => {
                self.update(record.id, |r| {
                    r.failed = r.total;
                    r.done = r.total;
                    r.detail = error.to_string();
                });
                return;
            }
        };
        // A different source installed while this job waited must never take
        // over a reviewed direct URL or turn it into a subprocess request.
        if (spec.direct || spec.providers.as_os_str().is_empty())
            && !spec.urls.iter().all(|raw| {
                url::Url::parse(raw).is_ok_and(|url| {
                    registry.find(&url).is_ok_and(|p| {
                        p.name() == spec.title
                            && if spec.direct {
                                p.direct()
                            } else {
                                p.extractor()
                            }
                    })
                })
            })
        {
            self.update(record.id, |r| {
                r.failed = r.total;
                r.done = r.total;
                r.detail = "The selected source changed. Check the source and retry.".into();
            });
            return;
        }
        for (index, url) in spec.urls.iter().enumerate() {
            self.update(record.id, |r| {
                r.detail = format!("Downloading / converting song {} of {}", index + 1, r.total)
            });
            let result = engine::run(std::slice::from_ref(url), &opts, &registry).await;
            let failed = match result {
                Ok(n) => n as usize,
                Err(error) => {
                    if let Ok(mut errors) = errors.lock() {
                        errors.push(error.to_string());
                    }
                    1
                }
            };
            self.update(record.id, |r| {
                r.stream = opts.input_container.get().cloned();
                r.done = index + 1;
                r.failed += failed;
                r.files = completed.lock().map(|f| f.clone()).unwrap_or_default();
                if failed == 0 {
                    for binding in spec.bindings.iter().filter(|b| b.url == *url) {
                        if let Some(path) = r.files.last() {
                            r.completions.push(Completion {
                                path: path.clone(),
                                binding: binding.clone(),
                            });
                        }
                    }
                }

                if failed > 0 {
                    let message = errors
                        .lock()
                        .ok()
                        .and_then(|rows| rows.last().cloned())
                        .unwrap_or_else(|| "Download could not complete".into());
                    r.failures.push(Failure {
                        song: index + 1,
                        url: url.clone(),
                        message: message.chars().take(600).collect(),
                    });
                    r.detail = errors
                        .lock()
                        .map(|e| e.join("; ").chars().take(2000).collect())
                        .unwrap_or_default();
                }
            });
        }
        if let Ok(errors) = errors.lock()
            && !errors.is_empty()
        {
            let detail = errors.join("; ").chars().take(2000).collect::<String>();
            self.update(record.id, |r| {
                r.detail = format!("{} song(s) failed: {detail}", r.failed)
            });
        };
    }
}

#[test]
fn queue_accepts_200_distinct_jobs_and_restores_all_of_them() {
    let queue = Queue::default();
    // Hold the worker so no provider or network access is needed.
    queue.inner.lock().unwrap().running = true;
    let spec = |id: usize| -> Spec {
        serde_json::from_value(serde_json::json!({
            "title":"test", "urls":[format!("https://audio.invalid/{id}")],
            "out":"downloads", "providers":"providers", "converter":"",
            "format":"Original", "bitrate":"256"
        }))
        .unwrap()
    };
    for id in 1..=200 {
        assert_eq!(queue.enqueue(spec(id)).unwrap(), id as u64);
    }
    assert_eq!(queue.enqueue(spec(1)).unwrap(), 1);
    assert!(queue.enqueue(spec(201)).is_err());
    assert_eq!(Queue::restore(&queue.snapshot()).jobs().len(), 200);
    queue.cancel(1);
    assert_eq!(queue.enqueue(spec(201)).unwrap(), 201);
    assert_eq!(queue.jobs().len(), 200);
}
