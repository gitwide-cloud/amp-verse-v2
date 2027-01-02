//! Register a single verified server copy without rescanning the entire folder.
use super::*;

impl LibraryEngine {
    pub(super) fn upload_change(
        &mut self,
        ctx: &Ctx,
        method: &str,
        p: &Value,
    ) -> Result<Value, ApiError> {
        let root = if method == "watched_download" {
            PathBuf::from(p["folder"].as_str().ok_or_else(bad)?)
        } else if method == "receive_download" {
            ctx.data_dir().join("inbox")
        } else {
            ctx.data_dir()
                .parent()
                .ok_or_else(bad)?
                .join("server/received-music")
        };
        let canonical = root.canonicalize().map_err(|_| missing())?;
        let folder = if method == "watched_download" {
            root
        } else if self.folders.contains_key(&canonical) {
            canonical.clone()
        } else {
            // After restart, add_folder retains the saved Windows key without the verbatim prefix.
            PathBuf::from(browse::display(&canonical))
        };
        let name = p["file"]
            .as_str()
            .filter(|s| !s.contains(['/', '\\', ':']) && !s.starts_with('.'))
            .ok_or_else(bad)?;
        let path = canonical.join(name);
        let known = self
            .index
            .locations
            .iter()
            .position(|l| l.root == canonical && l.relative == Path::new(name));
        if method == "forget_upload" {
            if path.try_exists().map_err(|_| failed())? {
                return Err(bad());
            }
            self.cancel_scan(None, Some(&folder));
            if let Some(i) = known {
                let removed = self.index.locations.swap_remove(i);
                self.index.library.tracks.swap_remove(i);
                self.index.docs.swap_remove(i);
                self.index.ids.remove(&removed.id);
                self.scan_cache
                    .update(std::iter::empty(), std::slice::from_ref(&removed.id), None);
                if let Some(other) = self.index.locations.get(i) {
                    self.index.ids.insert(other.id.clone(), i);
                }
                self.shared_order = None;
                ctx.announce(
                    "library.changed",
                    Changed {
                        added: vec![],
                        changed: vec![],
                        removed: vec![removed.id],
                    },
                );
            }
            return Ok(Value::Null);
        }
        if self.book_roots.contains(&path)
            || !self.folders.contains_key(&folder)
            || path.canonicalize().map_err(|_| missing())? != path
        {
            return Err(bad());
        }
        if let Some(i) = known {
            return Ok(json!({"id":self.index.locations[i].id}));
        }
        let meta = path.symlink_metadata().map_err(|_| missing())?;
        if !meta.is_file() {
            return Err(bad());
        }
        data::storage::register(&canonical);
        let mut preparation = data::preparation::load(&path).map_err(|_| failed())?;
        data::genres::read_embedded(&path, &mut preparation);
        if !data::media_kind::is_music(&path, &preparation) {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Spoken audio belongs in Bookshelf or Podcasts.",
            ));
        }
        let id = data::song_registry::registered_id(&preparation)
            .map(str::to_owned)
            .or_else(|| analysis::moved_id(&preparation))
            .unwrap_or_else(|| data::song_registry::legacy_id(&path.to_string_lossy()));
        if self.index.ids.contains_key(&id) {
            return Err(bad());
        }
        let title = preparation
            .extensions
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| p["title"].as_str())
            .unwrap_or(name)
            .to_owned();
        let loc = Location {
            art: None,
            folder,
            root: canonical,
            relative: name.into(),
            id: id.clone(),
            size: meta.len(),
            modified: meta.modified().ok(),
        };
        self.index.insert(
            data::Track {
                path: name.into(),
                title,
                preparation,
            },
            loc,
        );
        self.shared_order = None;
        let i = self.index.lookup(&id)?;
        self.cache_track(i);
        if method == "watched_download"
            && !cfg!(target_os = "android")
            && matches!(
                analysis::state(&self.index.library.tracks[i].preparation),
                Analysis::Waiting
            )
            && ctx.settings().get()["analyse_new_songs"]
                .as_str()
                .is_none_or(|m| m == "auto")
        {
            let mut settings = ctx.settings().get();
            settings["download_inbox"][&id] = json!({"watched":true,"file":name});
            ctx.settings().set(settings)?;
            self.start_inbox(ctx);
        }
        ctx.announce(
            "library.changed",
            Changed {
                added: vec![id.clone()],
                changed: vec![],
                removed: vec![],
            },
        );
        Ok(json!({"id":id}))
    }
}
