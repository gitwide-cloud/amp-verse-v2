use super::*;
use std::fs;
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Policy {
    pub default: Visibility,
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
    pub fn shared(&self, id: &str) -> bool {
        self.songs.get(id).copied().unwrap_or(self.default) != Visibility::Private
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
            let SetVisibility { ids, visibility } = parse(p)?;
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
