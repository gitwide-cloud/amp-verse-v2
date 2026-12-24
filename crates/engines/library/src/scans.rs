use super::*;
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

type Stamp = (u64, Option<SystemTime>);
struct Input {
    path: PathBuf,
    root: PathBuf,
    relative: PathBuf,
    stamp: Stamp,
}
enum Event {
    Counted(usize),
    Batch(usize, Vec<(data::Track, Location)>),
    End(Result<HashSet<String>, ()>),
}
#[derive(Default)]
pub(super) struct Queue {
    #[cfg(test)]
    pub(super) before_end: Option<std::sync::mpsc::Receiver<()>>,
    next: u64,
    waiting: VecDeque<(String, PathBuf)>,
    active: Option<Active>,
}
struct Active {
    auto: Option<Vec<String>>,
    folder: PathBuf,
    progress: Scan,
    stop: Arc<AtomicBool>,
    events: mpsc::Receiver<Event>,
    last: Instant,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed)
    }
}

fn files(
    root: &Path,
    dir: &Path,
    selected: Option<&std::collections::BTreeSet<PathBuf>>,
    out: &mut Vec<Input>,
    stop: &AtomicBool,
) -> Result<(), ()> {
    for entry in std::fs::read_dir(dir).map_err(|_| ())? {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let entry = entry.map_err(|_| ())?;
        let ty = entry.file_type().map_err(|_| ())?;
        let path = entry.path();
        if ty.is_symlink() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if entry.metadata().map_err(|_| ())?.file_attributes() & 0x400 != 0 {
                continue;
            }
        }
        if ty.is_dir() {
            let name = entry.file_name();
            if name == "ampdj"
                || name == ".ampverse"
                || name.to_string_lossy().starts_with(".amp-work-")
            {
                continue;
            }
            if selected.is_some_and(|set| !set.iter().any(|f| root.join(f).starts_with(&path))) {
                continue;
            }
            files(root, &path, selected, out, stop)?;
        } else if ty.is_file() && data::supported(&path) {
            let relative = path.strip_prefix(root).map_err(|_| ())?.to_owned();
            if selected.is_some_and(|set| !set.contains(&relative)) {
                continue;
            }
            let meta = entry.metadata().map_err(|_| ())?;
            out.push(Input {
                path,
                root: root.into(),
                relative,
                stamp: (meta.len(), meta.modified().ok()),
            });
        }
    }
    Ok(())
}

fn read(
    folder: &Path,
    mut previous: HashMap<PathBuf, (String, Stamp)>,
    stop: &AtomicBool,
    send: &impl Fn(Event) -> Result<(), ()>,
) -> Result<HashSet<String>, ()> {
    let root = folder.canonicalize().map_err(|_| ())?;
    data::storage::register(&root);
    let mut inputs = Vec::new();
    files(&root, &root, None, &mut inputs, stop)?;
    for source in data::music_sources::list(&root).map_err(|_| ())? {
        if stop.load(Ordering::Relaxed) {
            return Err(());
        }
        if !data::music_sources::identity_matches(&source.root, &source.library_id) {
            return Err(());
        }
        let base = source.root.canonicalize().map_err(|_| ())?;
        data::storage::register(&base);
        files(
            &base,
            &base,
            source.selected_files.as_ref(),
            &mut inputs,
            stop,
        )?;
    }
    inputs.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    inputs.dedup_by(|a, b| a.path == b.path);
    let total = inputs.len();
    send(Event::Counted(total))?;
    let mut batch = Vec::new();
    let mut tick = Instant::now();
    let mut covers = HashMap::<String, Option<Arc<str>>>::new();
    for (i, input) in inputs.into_iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            send(Event::Batch(i, batch))?;
            return Err(());
        }
        let Input {
            path,
            root: base,
            relative,
            stamp,
        } = input;
        let old = previous.remove(&path);
        if !old
            .as_ref()
            .is_some_and(|(_, s)| s == &stamp && stamp.1.is_some())
        {
            let mut preparation = data::preparation::load(&path).map_err(|_| ())?;
            data::genres::read_embedded(&path, &mut preparation);
            let title = preparation
                .extensions
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
            let id = data::song_registry::registered_id(&preparation)
                .map(str::to_owned)
                .or_else(|| analysis::moved_id(&preparation))
                .unwrap_or_else(|| data::song_registry::legacy_id(&path.to_string_lossy()));
            let art = preparation
                .extensions
                .get("artwork_id")
                .and_then(Value::as_str)
                .and_then(|key| {
                    covers
                        .entry(key.to_owned())
                        .or_insert_with(|| {
                            let bytes = data::artwork::read(&base, key).ok()??;
                            let url = thumbnail(bytes, 48).ok()?;
                            Some(Arc::from(url.as_str()?))
                        })
                        .clone()
                });
            let track_path = if root == base {
                relative.clone()
            } else {
                data::music_sources::relative(&root, &path).ok_or(())?
            };
            let track = data::Track {
                path: track_path,
                title,
                preparation,
            };
            batch.push((
                track,
                Location {
                    art,
                    folder: folder.into(),
                    root: base,
                    relative,
                    id,
                    size: stamp.0,
                    modified: stamp.1,
                },
            ));
        }
        let done = i + 1;
        if done % 250 == 0 || done == total || tick.elapsed() >= Duration::from_millis(250) {
            send(Event::Batch(done, std::mem::take(&mut batch)))?;
            tick = Instant::now();
            std::thread::yield_now();
        }
    }
    Ok(previous.into_values().map(|(id, _)| id).collect())
}

impl LibraryEngine {
    pub(super) fn enqueue(&mut self, folders: Vec<PathBuf>, ctx: &Ctx) -> Value {
        let n = folders.len();
        self.scans.next += 1;
        let mut job = format!("j{}", self.scans.next);
        for folder in folders {
            if let Some(active) = &self.scans.active
                && active.folder == folder
                && !active.stop.load(Ordering::Relaxed)
            {
                if n == 1 {
                    job.clone_from(&active.progress.job)
                }
                continue;
            }
            if let Some((queued, _)) = self.scans.waiting.iter().find(|(_, f)| f == &folder) {
                if n == 1 {
                    job.clone_from(queued)
                }
                continue;
            }
            self.scans.waiting.push_back((job.clone(), folder));
        }
        self.start_next(ctx);
        json!({"job":job,"folders":n})
    }
    fn start_next(&mut self, ctx: &Ctx) {
        if self.scans.active.is_some() {
            return;
        }
        let Some((job, folder)) = self.scans.waiting.pop_front() else {
            return;
        };
        let progress = Scan {
            job,
            folder: self.folders[&folder].clone(),
            state: "counting".into(),
            queued: self.scans.waiting.len(),
            ..Default::default()
        };
        ctx.announce("library.scan", &progress);
        let previous = self
            .index
            .locations
            .iter()
            .filter(|l| l.folder == folder)
            .map(|l| {
                (
                    l.root.join(&l.relative),
                    (l.id.clone(), (l.size, l.modified)),
                )
            })
            .collect();
        let (tx, events) = mpsc::channel(2);
        let stop = Arc::new(AtomicBool::new(false));
        self.scans.active = Some(Active {
            auto: (!cfg!(target_os = "android")
                && ctx.settings().get()["analyse_new_songs"] == "auto")
                .then(Vec::new),
            folder: folder.clone(),
            progress,
            events,
            stop: stop.clone(),
            last: Instant::now(),
        });
        #[cfg(test)]
        let before_end = self.scans.before_end.take();
        let worker = ctx.clone();
        let rt = tokio::runtime::Handle::current();
        let spawn = std::thread::Builder::new()
            .name("library-scan".into())
            .spawn(move || {
                #[cfg(windows)]
                unsafe {
                    use windows_sys::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
                    };
                    SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
                }
                #[cfg(target_os = "linux")]
                unsafe {
                    // IOPRIO_WHO_PROCESS, current thread, IOPRIO_CLASS_IDLE.
                    libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13);
                }
                let send = |event| {
                    tx.blocking_send(event).map_err(|_| ())?;
                    let _ = rt.block_on(worker.ask("library", "scan_apply", json!({})));
                    Ok(())
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    read(&folder, previous, &stop, &send)
                }))
                .unwrap_or(Err(()));
                #[cfg(test)]
                if let Some(gate) = before_end {
                    let _ = gate.recv();
                }
                let _ = send(Event::End(result));
            });
        if spawn.is_err()
            && let Some(mut a) = self.scans.active.take()
        {
            a.progress.state = "failed".into();
            ctx.announce("library.scan", &a.progress);
            self.start_next(ctx);
        }
    }
    pub(super) fn pump(&mut self, ctx: &Ctx) {
        let Some(active) = self.scans.active.as_mut() else {
            return;
        };
        active.progress.queued = self.scans.waiting.len();
        while let Ok(event) = active.events.try_recv() {
            let mut change = Changed {
                added: vec![],
                removed: vec![],
                changed: vec![],
            };
            let p = &mut active.progress;
            match event {
                Event::Counted(total) => {
                    p.files_total = Some(total);
                    p.state = "reading".into();
                }
                Event::Batch(done, tracks) => {
                    p.files_done = done;
                    if self.folders.contains_key(&active.folder) {
                        for (track, loc) in tracks {
                            if let Some(&i) = self.index.ids.get(&loc.id) {
                                if self.index.locations[i].folder != active.folder {
                                    continue;
                                }
                                change.changed.push(loc.id.clone());
                                self.index.docs[i] = search::document(&track);
                                self.index.library.tracks[i] = track;
                                self.index.locations[i] = loc;
                            } else {
                                if let Some(ids) = &mut active.auto
                                    && matches!(
                                        analysis::state(&track.preparation),
                                        Analysis::Waiting
                                    )
                                {
                                    ids.push(loc.id.clone());
                                }
                                change.added.push(loc.id.clone());
                                self.index.insert(track, loc);
                            }
                        }
                        p.added += change.added.len();
                        p.updated += change.changed.len();
                        if !change.added.is_empty() || !change.changed.is_empty() {
                            self.shared_order = None;
                        }
                        if done % 250 == 0 || !change.added.is_empty() || !change.changed.is_empty()
                        {
                            ctx.announce("library.changed", change);
                        }
                    }
                }
                Event::End(result) => {
                    if active.stop.load(Ordering::Relaxed) {
                        p.state = "cancelled".into();
                    } else if let Ok(missing) = result {
                        p.state = "done".into();
                        if let Some(ids) = active.auto.take().filter(|ids| !ids.is_empty()) {
                            let ctx = ctx.clone();
                            tokio::spawn(async move {
                                for batch in ids.chunks(1000) {
                                    if let Outcome::Error(_) = ctx
                                        .ask(
                                            "genius",
                                            "analyze",
                                            json!({"ids":batch,"priority":"normal"}),
                                        )
                                        .await
                                    {
                                        break;
                                    }
                                }
                            });
                        }
                        if !missing.is_empty() {
                            let mut i = 0;
                            while i < self.index.locations.len() {
                                let loc = &self.index.locations[i];
                                if loc.folder == active.folder && missing.contains(&loc.id) {
                                    let removed = self.index.locations.swap_remove(i);
                                    self.index.library.tracks.swap_remove(i);
                                    self.index.docs.swap_remove(i);
                                    self.index.ids.remove(&removed.id);
                                    if let Some(other) = self.index.locations.get(i) {
                                        self.index.ids.insert(other.id.clone(), i);
                                    }
                                    change.removed.push(removed.id);
                                } else {
                                    i += 1
                                }
                            }
                            self.shared_order = None;
                        }
                        p.removed = change.removed.len();
                        self.last_scan =
                            Some(UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as u64);
                    } else {
                        p.state = "failed".into();
                        p.message = Some("Could not finish reading that folder.".into());
                    }
                    ctx.announce("library.changed", change);
                    let mut event = json!(&*p);
                    event["changed"] = json!(p.updated);
                    ctx.announce("library.scan", event);
                    self.scans.active = None;
                    self.start_next(ctx);
                    return;
                }
            }
            if active.last.elapsed() >= Duration::from_millis(250) {
                ctx.announce("library.scan", &*p);
                active.last = Instant::now();
            }
        }
    }
    pub(super) fn jobs(&self) -> Value {
        let mut jobs = Vec::new();
        if let Some(a) = &self.scans.active {
            jobs.push(json!(a.progress));
        }
        for (job, path) in &self.scans.waiting {
            jobs.push(json!({"job":job,"folder":self.folders[path],"state":"queued"}))
        }
        json!(jobs)
    }
    pub(super) fn cancel_scan(&mut self, job: Option<&str>, folder: Option<&Path>) {
        if let Some(active) = &self.scans.active
            && (Some(active.progress.job.as_str()) == job
                || Some(active.folder.as_path()) == folder)
        {
            active.stop.store(true, Ordering::Relaxed);
        }
        self.scans
            .waiting
            .retain(|(id, path)| Some(id.as_str()) != job && Some(path.as_path()) != folder);
    }
}
