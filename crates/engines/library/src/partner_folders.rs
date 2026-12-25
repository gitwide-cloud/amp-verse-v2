//! Folder handles are local, opaque and scoped to an authenticated partner.
//! Neither path components nor private membership cross the Core boundary.
use super::*;
use std::collections::BTreeMap;

impl LibraryEngine {
    pub(super) fn partner_folders(&self, ctx: &Ctx, p: &Value) -> Result<Value, ApiError> {
        let peer = p["folder_peer"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 128)
            .ok_or_else(bad)?;
        let folder = p
            .get("folder")
            .map(|id| id.as_str().ok_or_else(bad))
            .transpose()?;
        let offset = p["offset"].as_u64().unwrap_or(0) as usize;
        let policy = &self.index.privacy;
        let mut groups = BTreeMap::<&Path, Vec<&Location>>::new();
        for loc in &self.index.locations {
            if policy.level(loc) == Visibility::Public
                && policy
                    .folders
                    .get(&loc.folder)
                    .copied()
                    .unwrap_or(policy.default)
                    == Visibility::Public
            {
                groups.entry(&loc.folder).or_default().push(loc);
            }
        }
        let dir = ctx.data_dir();
        std::fs::create_dir_all(&dir).map_err(|_| failed())?;
        let mut db = rusqlite::Connection::open(dir.join("partner-folders.sqlite3"))
            .map_err(|_| failed())?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS handles(
            peer TEXT NOT NULL, root BLOB NOT NULL, handle TEXT NOT NULL UNIQUE, PRIMARY KEY(peer,root)
        )").map_err(|_|failed())?;
        let tx = db.transaction().map_err(|_| failed())?;
        let mut summaries = Vec::new();
        for (path, tracks) in groups {
            let key = path.as_os_str().as_encoded_bytes();
            tx.execute("INSERT INTO handles(peer,root,handle) VALUES(?,?,lower(hex(randomblob(16)))) ON CONFLICT(peer,root) DO NOTHING",
                rusqlite::params![peer,key]).map_err(|_|failed())?;
            let id: String = tx
                .query_row(
                    "SELECT handle FROM handles WHERE peer=? AND root=?",
                    rusqlite::params![peer, key],
                    |r| r.get(0),
                )
                .map_err(|_| failed())?;
            if let Some(wanted) = folder {
                if wanted != id {
                    continue;
                }
                use std::hash::{Hash, Hasher};
                let mut revision = std::collections::hash_map::DefaultHasher::new();
                for t in &tracks {
                    (&t.id, t.size, t.modified).hash(&mut revision)
                }
                let ids: Vec<_> = tracks
                    .iter()
                    .skip(offset)
                    .take(1000)
                    .map(|t| &t.id)
                    .collect();
                tx.commit().map_err(|_| failed())?;
                return Ok(json!({"ids":ids,"total":tracks.len(),"seq":revision.finish()}));
            }
            let bytes = tracks.iter().fold(0u64, |n, l| n.saturating_add(l.size));
            summaries.push(json!({"id":id,"name":format!("Music folder {}",&id[..6]),"songs":tracks.len(),"bytes":bytes}));
        }
        tx.commit().map_err(|_| failed())?;
        if folder.is_some() {
            return Err(missing());
        }
        Ok(Value::Array(summaries))
    }
}
