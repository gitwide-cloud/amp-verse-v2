use super::*;
use std::fs;
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Policy {
    pub default: Visibility,
    #[serde(default)]
    pub folders: HashMap<PathBuf, Visibility>,
    #[serde(default)]
    pub playlists: HashMap<String, Visibility>,
    pub songs: HashMap<String, Visibility>,
}
impl Policy {
    pub fn load(ctx: &Ctx) -> Result<Self, ApiError> {
        match fs::read(ctx.data_dir().join("visibility.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| failed()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(failed()),
        }
    }
    pub fn level(&self, loc: &Location) -> Visibility {
        self.songs
            .get(&loc.id)
            .or_else(|| self.folders.get(&loc.folder))
            .copied()
            .unwrap_or(self.default)
    }
    /// Moving an item must not silently change its inherited audience.
    pub fn keeps_audience(&self, loc: &Location, destination: &Path) -> bool {
        let current = self.level(loc);
        let next = self
            .songs
            .get(&loc.id)
            .or_else(|| self.folders.get(destination))
            .copied()
            .unwrap_or(self.default);
        current != Visibility::Private && current == next
    }
    pub fn shared(&self, loc: &Location) -> bool {
        self.level(loc) != Visibility::Private
    }
    fn save(&self, ctx: &Ctx) -> Result<(), ApiError> {
        let dir = ctx.data_dir();
        fs::create_dir_all(&dir).map_err(|_| failed())?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| failed())?;
        serde_json::to_writer(&mut file, self).map_err(|_| failed())?;
        file.as_file().sync_all().map_err(|_| failed())?;
        file.persist(dir.join("visibility.json"))
            .map_err(|_| failed())?;
        Ok(())
    }
}
impl LibraryEngine {
    // Server chooses the audience from authenticated peer state. Remote requests
    // never supply home privileges or request a local filesystem path.
    pub(super) fn audience_page(&self, circle: bool, params: Value) -> Result<Value, ApiError> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Page {
            offset: usize,
            limit: usize,
            sizes: Option<std::collections::HashSet<u64>>,
        }
        let Page {
            offset,
            limit,
            sizes,
        } = parse(params)?;
        if sizes.as_ref().is_some_and(|v| !circle || v.len() > 500) {
            return Err(bad());
        }
        if !(1..=100).contains(&limit) {
            return Err(bad());
        }
        let mut songs = Vec::new();
        let mut total = 0;
        for (i, loc) in self.index.locations.iter().enumerate() {
            if sizes.as_ref().is_some_and(|v| !v.contains(&loc.size)) {
                continue;
            }
            let level = self.index.privacy.level(loc);
            if level == Visibility::Private || (circle && level != Visibility::Public) {
                continue;
            }
            if total >= offset && songs.len() < limit {
                let mut row = self.index.row(i);
                if level == Visibility::Unlisted {
                    songs.push(json!({"id":row.id,"title":row.title,"artist":row.artist,"access":"request"}));
                } else {
                    row.path.clear();
                    row.visibility = Some(level);
                    songs.push(json!(row));
                }
            }
            total += 1;
        }
        Ok(json!({"songs":songs,"total":total}))
    }
    // Shared containers never confer access to the songs or lists they contain.
    pub(super) fn playlist_access(&self, p: Value) -> Result<Value, ApiError> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Access {
            public_only: bool,
            lists: Vec<String>,
            songs: Vec<String>,
        }
        let Access {
            public_only,
            mut lists,
            mut songs,
        } = parse(p)?;
        let visible = |level: Visibility| {
            level == Visibility::Public || (!public_only && level == Visibility::Unlisted)
        };
        let policy = &self.index.privacy;
        lists.retain(|id| visible(policy.playlists.get(id).copied().unwrap_or(policy.default)));
        songs.retain(|id| {
            self.index
                .lookup(id)
                .is_ok_and(|i| visible(policy.level(&self.index.locations[i])))
        });
        Ok(json!({"lists":lists,"songs":songs}))
    }
    pub(super) fn visibility_summary(&self) -> Value {
        let mut public = 0;
        let mut private = 0;
        let mut unlisted = 0;
        for loc in &self.index.locations {
            match self.index.privacy.level(loc) {
                Visibility::Public => public += 1,
                Visibility::Private => private += 1,
                Visibility::Unlisted => unlisted += 1,
            }
        }
        json!({"private":private,"public":public,"unlisted":unlisted})
    }
    pub(super) fn change_visibility(
        &mut self,
        ctx: &Ctx,
        method: &str,
        p: Value,
    ) -> Result<Value, ApiError> {
        let mut next = self.index.privacy.clone();
        let mut changed = Vec::new();
        let response = if method == "set_visibility_default" {
            next.default = parse(p["visibility"].clone())?;
            if next.default == self.index.privacy.default {
                return Ok(json!({"visibility":next.default}));
            }
            json!({"visibility":next.default})
        } else {
            if p.get("visibility").is_none() {
                return Err(bad());
            }
            let SetVisibility {
                ids,
                folder,
                playlist,
                visibility,
            } = parse(p)?;
            let ids = ids.unwrap_or_default();
            if usize::from(!ids.is_empty())
                + usize::from(folder.is_some())
                + usize::from(playlist.is_some())
                != 1
            {
                return Err(bad());
            }
            if let Some(folder) = folder {
                let folder = self.folder(&folder)?;
                if let Some(level) = visibility {
                    next.folders.insert(folder.clone(), level);
                } else {
                    next.folders.remove(&folder);
                }
                changed.extend(
                    self.index
                        .locations
                        .iter()
                        .filter(|l| l.folder == folder && !next.songs.contains_key(&l.id))
                        .map(|l| l.id.clone()),
                );
                json!({"changed":changed.len()})
            } else if let Some(id) = playlist {
                if id.trim().is_empty() || id.len() > 256 {
                    return Err(bad());
                }
                if let Some(level) = visibility {
                    next.playlists.insert(id, level);
                } else {
                    next.playlists.remove(&id);
                }
                json!({"changed":1})
            } else {
                if ids.is_empty() || ids.len() > 20000 {
                    return Err(bad());
                }
                for id in ids {
                    self.index.lookup(&id)?;
                    if next.songs.get(&id).copied() == visibility {
                        continue;
                    }
                    if let Some(level) = visibility {
                        next.songs.insert(id.clone(), level);
                    } else {
                        next.songs.remove(&id);
                    }
                    changed.push(id);
                }
                if changed.is_empty() {
                    return Ok(json!({"changed":0}));
                }
                json!({"changed":changed.len()})
            }
        };
        next.save(ctx)?;
        self.index.privacy = next;
        self.shared_order = None;
        ctx.announce(
            "library.changed",
            json!({"ids":changed,"changed":changed,"added":[],"removed":[]}),
        );
        Ok(response)
    }
}
