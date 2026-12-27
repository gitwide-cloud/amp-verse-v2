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
    Batch(usize, Vec<(data::Track, Location, bool)>),
    End(Result<Report, Failure>),
}
#[derive(Default)]
pub(super) struct Queue {
    #[cfg(test)]
    pub(super) before_end: Option<std::sync::mpsc::Receiver<()>>,
    next: u64,
    waiting: VecDeque<(String, PathBuf)>,
    active: Option<Active>,
}
impl Queue {
    pub(super) fn running(&self) -> bool {
        self.active.is_some()
    }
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

type Logger = Box<dyn Fn(&str) + Send + Sync>;
static LOGGER: std::sync::OnceLock<Logger> = std::sync::OnceLock::new();

/// Server only. Keep OS details out of announcements and the Core request log.
pub fn set_scan_logger(log: impl Fn(&str) + Send + Sync + 'static) {
    let _ = LOGGER.set(Box::new(log));
}
pub(super) fn warn(path: &Path, error: &std::io::Error) {
    if let Some(log) = LOGGER.get() {
        // Debug formatting escapes control characters in untrusted filenames.
        log(&format!("Library scan {path:?}: {error:?}"));
    }
}

enum Failure {
    Root(PathBuf, std::io::Error),
    Interrupted,
    Worker,
}
impl Failure {
    fn describe(self, folder: &str) -> ApiError {
        match self {
            Self::Root(path, e) => {
                warn(&path, &e);
                network::scan_error(folder, e)
            }
            Self::Interrupted => ApiError::new(ErrorCode::Failed, "The scan was interrupted."),
            Self::Worker => ApiError::new(
                ErrorCode::Failed,
                "The library scanner stopped unexpectedly.",
            ),
        }
    }
}

#[derive(Default)]
struct Skips {
    folders: HashSet<PathBuf>,
    paths: Vec<String>,
    files: usize,
    uncertain: bool,
}
impl Skips {
    fn folder(&mut self, path: &Path, e: &std::io::Error) {
        if self.folders.insert(path.to_owned()) {
            warn(path, e);
            if self.paths.len() < 3 {
                self.paths.push(path.to_string_lossy().into_owned());
            }
        }
    }
    fn file(&mut self, path: &Path, e: &std::io::Error) {
        warn(path, e);
        self.files += 1;
        self.uncertain = true;
    }
}
struct Report {
    missing: HashSet<String>,
    skipped: Skips,
}
fn files(
    root: &Path,
    dir: &Path,
    selected: Option<&std::collections::BTreeSet<PathBuf>>,
    out: &mut Vec<Input>,
    stop: &AtomicBool,
    skipped: &mut Skips,
    open: fn(&Path) -> std::io::Result<std::fs::ReadDir>,
) -> std::io::Result<()> {
    for entry in open(dir)? {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let entry = match entry {
            Ok(x) => x,
            Err(e) => {
                // No path is available for an iterator error. Preserve old entries.
                skipped.file(dir, &e);
                continue;
            }
        };
        let path = entry.path();
        let ty = match entry.file_type() {
            Ok(ty) => ty,
            Err(e) => {
                skipped.file(&path, &e);
                continue;
            }
        };
        if ty.is_symlink() {
            continue;
        }
        #[cfg(windows)]
        let meta = {
            use std::os::windows::fs::MetadataExt;
            match entry.metadata() {
                Ok(meta) if meta.file_attributes() & 0x400 != 0 => continue,
                Ok(meta) => meta,
                Err(e) => {
                    if ty.is_dir() {
                        skipped.folder(&path, &e)
                    } else {
                        skipped.file(&path, &e)
                    }
                    continue;
                }
            }
        };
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
            if let Err(e) = files(root, &path, selected, out, stop, skipped, open) {
                skipped.folder(&path, &e);
            }
        } else if ty.is_file() && data::supported(&path) {
            let relative = path
                .strip_prefix(root)
                .map_err(std::io::Error::other)?
                .to_owned();
            if selected.is_some_and(|set| !set.contains(&relative)) {
                continue;
            }
            #[cfg(not(windows))]
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) => {
                    skipped.file(&path, &e);
                    continue;
                }
            };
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
    covered: HashMap<PathBuf, Stamp>,
    stop: &AtomicBool,
    send: &impl Fn(Event) -> Result<(), Failure>,
) -> Result<Report, Failure> {
    let root = folder
        .canonicalize()
        .map_err(|e| Failure::Root(folder.into(), e))?;
    data::storage::register(&root);
    let mut inputs = Vec::new();
    let mut skipped = Skips::default();
    files(&root, &root, None, &mut inputs, stop, &mut skipped, |dir| {
        std::fs::read_dir(dir)
    })
    .map_err(|e| Failure::Root(root.clone(), e))?;
    let sources = data::music_sources::list(&root).unwrap_or_else(|_| {
        // Never write to a broken or read-only v1 catalog to repair a scan.
        skipped.file(
            &root.join("ampdj/music-sources.json"),
            &std::io::Error::other("Unavailable music source metadata"),
        );
        vec![]
    });
    for source in sources {
        if stop.load(Ordering::Relaxed) {
            return Err(Failure::Interrupted);
        }
        let base = match source.root.canonicalize() {
            Err(e) => {
                skipped.folder(&source.root, &e);
                skipped.uncertain = true;
                continue;
            }
            Ok(base) => base,
        };
        if !data::music_sources::identity_matches(&source.root, &source.library_id) {
            skipped.folder(
                &base,
                &std::io::Error::other("Linked library identity unavailable"),
            );
            skipped.uncertain = true;
            continue;
        }
        data::storage::register(&base);
        if let Err(e) = files(
            &base,
            &base,
            source.selected_files.as_ref(),
            &mut inputs,
            stop,
            &mut skipped,
            |dir| std::fs::read_dir(dir),
        ) {
            skipped.folder(&base, &e);
        }
    }

    inputs.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    inputs.dedup_by(|a, b| a.path == b.path);
    // Legacy nested roots may already have been indexed by their parent. Never
    // transfer ownership or treat a parent row as missing from this scan.
    if !covered.is_empty() {
        inputs.retain(|i| i.stamp.1.is_none() || covered.get(&i.path) != Some(&i.stamp));
    }
    let total = inputs.len();
    send(Event::Counted(total))?;
    let mut batch = Vec::new();
    let mut tick = Instant::now();
    let mut covers = HashMap::<String, Option<Arc<str>>>::new();
    for (i, input) in inputs.into_iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            send(Event::Batch(i, batch))?;
            return Err(Failure::Interrupted);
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
            let mut complete = true;
            let mut preparation = match data::preparation::load(&path) {
                Ok(value) => value,
                Err(_) => {
                    skipped.file(
                        &path,
                        &std::io::Error::other("Unreadable preparation metadata"),
                    );
                    // Keep a known row intact. New files can still be listed by tag.
                    if old.is_some() {
                        continue;
                    }
                    complete = false;
                    Default::default()
                }
            };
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
                let Some(relative) = data::music_sources::relative(&root, &path) else {
                    skipped.file(&path, &std::io::Error::other("Linked path unavailable"));
                    continue;
                };
                relative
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
                    modified: complete.then_some(stamp.1).flatten(),
                },
                complete,
            ));
        }
        let done = i + 1;
        if done % 250 == 0 || done == total || tick.elapsed() >= Duration::from_millis(250) {
            send(Event::Batch(done, std::mem::take(&mut batch)))?;
            tick = Instant::now();
            std::thread::yield_now();
        }
    }
    let missing = previous
        .into_iter()
        .filter_map(|(path, (id, _))| {
            (!skipped.uncertain
                && !path
                    .ancestors()
                    .any(|parent| skipped.folders.contains(parent)))
            .then_some(id)
        })
        .collect();
    Ok(Report { missing, skipped })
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
        let key = PathBuf::from(browse::display(&folder));
        let mut covered = HashMap::new();
        for parent in self.folders.keys().filter(|p| *p != &folder) {
            let Ok(prefix) = key.strip_prefix(browse::display(parent)) else {
                continue;
            };
            for loc in self
                .index
                .locations
                .iter()
                .chain(self.books.values().map(|(_, loc)| loc))
            {
                if &loc.folder == parent && loc.relative.starts_with(prefix) {
                    covered.insert(loc.root.join(&loc.relative), (loc.size, loc.modified));
                }
            }
        }
        let previous = self
            .index
            .locations
            .iter()
            .chain(self.books.values().map(|(_, loc)| loc))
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
                && ctx.settings().get()["analyse_new_songs"]
                    .as_str()
                    .is_none_or(|m| m == "auto"))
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
                    tx.blocking_send(event).map_err(|_| Failure::Interrupted)?;
                    let _ = rt.block_on(worker.ask("library", "scan_apply", json!({})));
                    Ok(())
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    read(&folder, previous, covered, &stop, &send)
                }))
                .unwrap_or(Err(Failure::Worker));
                #[cfg(test)]
                if let Some(gate) = before_end {
                    let _ = gate.recv();
                }
                let _ = send(Event::End(result));
            });
        if let Err(error) = spawn
            && let Some(mut a) = self.scans.active.take()
        {
            warn(&a.folder, &error);
            a.progress.state = "failed".into();
            a.progress.code = Some(ErrorCode::Failed);
            a.progress.message = Some("The library scanner could not start.".into());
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
                        let mut cached = Vec::with_capacity(tracks.len());
                        for (mut track, loc, complete) in tracks {
                            if !self.overrides.originals.is_empty()
                                && self
                                    .overrides
                                    .originals
                                    .get(&loc.root.join(&loc.relative))
                                    .is_some_and(|copy| copy.is_file())
                            {
                                continue;
                            }
                            self.overrides.overlay(&loc.id, &mut track);
                            cached.push(loc.id.clone());
                            if self.book_roots.covers(&loc) {
                                self.books.insert(loc.id.clone(), (track, loc));
                                continue;
                            }
                            if let Some(&i) = self.index.ids.get(&loc.id) {
                                if self.index.locations[i].folder != active.folder {
                                    continue;
                                }
                                change.changed.push(loc.id.clone());
                                self.index.docs[i] = search::document(&track);
                                self.index.library.tracks[i] = track;
                                self.index.locations[i] = loc;
                            } else {
                                // A newly indexed row cannot belong to a local in-flight job. The queue is not persisted.
                                let mut track = track;
                                analysis::reconcile_loaded(&mut track.preparation);
                                if complete
                                    && let Some(ids) = &mut active.auto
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
                        if !cached.is_empty() {
                            let rows = cached.iter().filter_map(|id| {
                                self.index
                                    .ids
                                    .get(id)
                                    .map(|&i| {
                                        (&self.index.library.tracks[i], &self.index.locations[i])
                                    })
                                    .or_else(|| self.books.get(id).map(|(track, loc)| (track, loc)))
                            });
                            self.scan_cache.update(rows, &[], None);
                        }
                        p.added += change.added.len();
                        p.updated += change.changed.len();
                        if !change.changed.is_empty() {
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
                    } else if let Ok(Report { missing, skipped }) = result {
                        p.state = "done".into();
                        p.files_done = p.files_total.unwrap_or(p.files_done);
                        p.skipped_folders = skipped.folders.len();
                        p.skipped_paths = skipped.paths;
                        p.skipped_files = skipped.files;
                        if let Some(mut ids) = active.auto.take().filter(|ids| !ids.is_empty()) {
                            ids.retain(|id| self.index.ids.contains_key(id));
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
                            self.books.retain(|id, (_, loc)| {
                                loc.folder != active.folder || !missing.contains(id)
                            });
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
                        let stamp = UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as u64;
                        self.last_scan = Some(stamp);
                        self.scan_cache.update(
                            std::iter::empty(),
                            &missing.into_iter().collect::<Vec<_>>(),
                            Some((&active.folder, stamp)),
                        );
                    } else if let Err(failure) = result {
                        let error = failure.describe(&p.folder);
                        p.state = "failed".into();
                        p.code = Some(error.code);
                        p.message = Some(error.message);
                    }
                    ctx.announce("library.changed", change);
                    let mut event = json!(&*p);
                    event["changed"] = json!(p.updated);
                    ctx.announce("library.scan", event);
                    self.scans.active = None;
                    self.start_next(ctx);
                    if self.scans.active.is_none() && !self.paired.source.is_empty() {
                        self.compare_copies(ctx)
                    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    #[test]
    fn denied_children_do_not_hide_readable_files() {
        fn open(dir: &Path) -> io::Result<std::fs::ReadDir> {
            if dir
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("denied-"))
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            std::fs::read_dir(dir)
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for i in 0..5 {
            std::fs::create_dir(root.join(format!("denied-{i}"))).unwrap();
        }
        std::fs::write(root.join("found.mp3"), []).unwrap();
        let mut skipped = Skips::default();
        let mut inputs = vec![];
        files(
            root,
            root,
            None,
            &mut inputs,
            &AtomicBool::new(false),
            &mut skipped,
            open,
        )
        .unwrap();
        assert_eq!(inputs.len(), 1);
        assert_eq!(skipped.folders.len(), 5);
        assert_eq!(skipped.paths.len(), 3);
    }
}
