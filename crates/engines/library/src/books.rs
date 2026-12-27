//! One partition at ingestion keeps playback, search, analysis and server exports consistent.
use super::*;
use tokio::sync::broadcast;

#[derive(Clone, Default, PartialEq)]
pub(super) struct Roots(Vec<PathBuf>);

#[cfg(windows)]
fn key(path: &Path) -> PathBuf {
    browse::display(path).to_lowercase().into()
}
#[cfg(not(windows))]
fn key(path: &Path) -> PathBuf {
    path.to_owned()
}

impl Roots {
    fn new(paths: Vec<PathBuf>) -> Result<Self, ApiError> {
        if paths.iter().any(|p| !p.is_absolute()) {
            return Err(bad());
        }
        let mut paths: Vec<_> = paths.iter().map(|p| key(p)).collect();
        // A share can be selected by drive letter in Bookshelf and UNC in Music.
        #[cfg(windows)]
        for i in 0..paths.len() {
            let unc = network::mapped(browse::display(&paths[i]));
            if Path::new(&unc) != paths[i] {
                paths.push(key(Path::new(&unc)));
            }
        }
        paths.sort();
        paths.dedup();
        Ok(Self(paths))
    }
    pub(super) fn contains(&self, path: &Path) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let path = key(path);
        path.ancestors()
            .any(|p| self.0.binary_search_by(|r| r.as_path().cmp(p)).is_ok())
    }
    pub(super) fn covers(&self, loc: &Location) -> bool {
        // Scan roots are canonical, relative paths come from a walk that rejects links.
        !self.0.is_empty() && self.contains(&loc.root.join(&loc.relative))
    }
    pub(super) fn excludes(&self, loc: &Location, track: &data::Track) -> bool {
        self.covers(loc)
            || !data::media_kind::is_music(&loc.root.join(&loc.relative), &track.preparation)
    }
    fn load(ctx: &Ctx) -> Result<Self, ApiError> {
        match std::fs::read(ctx.data_dir().join("book_roots.json")) {
            Ok(raw) => Self::new(serde_json::from_slice(&raw).map_err(|_| failed())?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(failed()),
        }
    }
    fn save(&self, ctx: &Ctx) -> Result<(), ApiError> {
        let dir = ctx.data_dir();
        std::fs::create_dir_all(&dir).map_err(|_| failed())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|_| failed())?;
        serde_json::to_writer(&mut tmp, &self.0).map_err(|_| failed())?;
        tmp.as_file().sync_all().map_err(|_| failed())?;
        tmp.persist(dir.join("book_roots.json"))
            .map_err(|_| failed())?;
        Ok(())
    }
}

impl LibraryEngine {
    pub fn with_events(events: broadcast::Receiver<Announcement>) -> Self {
        Self {
            events: Some(events),
            ..Default::default()
        }
    }

    pub(super) async fn start_books(&mut self, ctx: &Ctx) -> Result<(), ApiError> {
        self.book_roots = Roots::load(ctx)?;
        let Some(mut events) = self.events.take() else {
            return Ok(());
        };
        if let Outcome::Ok(paths) = ctx.ask("bookshelf", "folders", json!({})).await {
            self.apply_roots(ctx, parse(paths)?)?;
        }
        let ctx = ctx.clone();
        self.book_listener.spawn(async move {
            loop {
                let paths = match events.recv().await {
                    Ok(a) if a.engine.as_str() == "bookshelf" && a.topic == "bookshelf.folders" => {
                        a.data["paths"].clone()
                    }
                    Ok(a)
                        if a.engine.as_str() == "addons"
                            && a.topic == "addons.changed"
                            && a.data["id"] == "bookshelf"
                            && a.data["removed"] == true =>
                    {
                        json!([])
                    }
                    Ok(a)
                        if a.topic == "core.engines"
                            && a.data["id"] == "bookshelf"
                            && a.data["state"] == "running" =>
                    {
                        Value::Null
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => Value::Null,
                    Err(broadcast::error::RecvError::Closed) => break,
                    _ => continue,
                };
                let paths = if paths.is_null() {
                    let Outcome::Ok(list) = ctx.ask("bookshelf", "folders", json!({})).await else {
                        continue;
                    };
                    list
                } else {
                    paths
                };
                loop {
                    match ctx.ask("library", "book_roots", &paths).await {
                        Outcome::Error(e)
                            if matches!(e.code, ErrorCode::Busy | ErrorCode::Timeout) =>
                        {
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await
                        }
                        _ => break,
                    }
                }
            }
        });
        Ok(())
    }

    pub(super) fn spoken_review(&self, p: &Value) -> Result<Value, ApiError> {
        let offset = p["offset"].as_u64().unwrap_or(0) as usize;
        let mut rows: Vec<_> = self
            .books
            .values()
            .filter(|(_, loc)| !self.book_roots.covers(loc))
            .collect();
        rows.sort_unstable_by(|a, b| a.1.id.cmp(&b.1.id));
        let total = rows.len();
        let items: Vec<_> = rows
            .into_iter()
            .skip(offset)
            .take(50)
            .map(|(t, loc)| {
                let path = loc.root.join(&loc.relative);
                json!({"id":loc.id,"title":t.title,"path":browse::display(&path),
                   "kind":data::media_kind::kind(&path, &t.preparation).id()})
            })
            .collect();
        Ok(json!({"items":items,"total":total}))
    }

    pub(super) fn apply_roots(
        &mut self,
        ctx: &Ctx,
        paths: Vec<PathBuf>,
    ) -> Result<Value, ApiError> {
        let next = Roots::new(paths)?;
        if next == self.book_roots {
            return Ok(Value::Null);
        }
        next.save(ctx)?;
        self.book_roots = next;
        let mut change = Changed {
            added: vec![],
            removed: vec![],
            changed: vec![],
        };
        let index = &mut self.index;
        for i in (0..index.locations.len()).rev() {
            if !self
                .book_roots
                .excludes(&index.locations[i], &index.library.tracks[i])
            {
                continue;
            }
            let (track, loc) = index.remove_at(i);
            change.removed.push(loc.id.clone());
            self.books.insert(loc.id.clone(), (track, loc));
        }
        for (id, (track, loc)) in std::mem::take(&mut self.books) {
            if !self.folders.contains_key(&loc.folder) {
                continue;
            }
            if self.book_roots.excludes(&loc, &track) {
                self.books.insert(id, (track, loc));
            } else if !index.ids.contains_key(&id) {
                change.added.push(id);
                index.insert(track, loc);
            }
        }
        self.shared_order = None;
        self.compare_copies(ctx);
        ctx.announce("library.changed", change);
        Ok(Value::Null)
    }
}
