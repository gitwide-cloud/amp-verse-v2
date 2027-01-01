use super::*;
#[path = "../../../audio_id.rs"]
pub(super) mod audio_id;
fn have(index: &Index, remote: &[Value]) -> Result<Value, ApiError> {
    if remote.len() > 1000 {
        return Err(bad());
    }
    let mut result = vec!["no"; remote.len()];

    let mut ids = vec![];
    for (i, item) in remote.iter().enumerate() {
        if let Ok(id) = parse::<audio_id::AudioId>(item["audio_id"].clone()) {
            ids.push((i, id, item["audio_hash"].as_u64()));
        }
    }
    for (i, track) in index.library.tracks.iter().enumerate() {
        if index.privacy.level(&index.locations[i]) == Visibility::Private {
            continue;
        }
        let ext = &track.preparation.extensions;
        let hash = ext.get("audio_hash").and_then(Value::as_u64);
        if ids.is_empty() {
            continue;
        }
        if let Some(local) = ext
            .get("audio_id")
            .and_then(|v| parse::<audio_id::AudioId>(v.clone()).ok())
        {
            for (slot, id, other) in &ids {
                if hash
                    .zip(*other)
                    .is_some_and(|(a, b)| (a ^ b).count_ones() > 16)
                {
                    continue;
                }
                if result[*slot] == "same" || local.duration_ms.abs_diff(id.duration_ms) > 125000 {
                    continue;
                }
                match audio_id::match_audio(&local, id) {
                    audio_id::Match::Version => result[*slot] = "same",
                    audio_id::Match::Recording => result[*slot] = "other_version",
                    audio_id::Match::None => {}
                }
            }
        }
    }
    Ok(json!(result))
}
use std::fs;
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Policy {
    pub default: Visibility,
    #[serde(default)]
    pub ratings: HashMap<String, String>,
    #[serde(default)]
    pub genius_songs: HashMap<String, (String, String, String)>,
    #[serde(default)]
    pub genius_books: HashMap<String, String>,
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
    pub(super) fn save(&self, ctx: &Ctx) -> Result<(), ApiError> {
        let dir = ctx.data_dir();
        fs::create_dir_all(&dir).map_err(|_| failed())?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| failed())?;
        {
            use std::io::{BufWriter, Write};
            let mut out = BufWriter::with_capacity(64 * 1024, file.as_file_mut());
            serde_json::to_writer(&mut out, self).map_err(|_| failed())?;
            out.flush().map_err(|_| failed())?;
        }
        file.as_file().sync_all().map_err(|_| failed())?;
        publish_visibility(file.into_temp_path(), &dir.join("visibility.json"))
    }
}

// SMB and file scanners can briefly deny replacement on Windows. Never remove
// the previous privacy policy or publish a change in memory before this succeeds.
fn publish_visibility(
    mut file: tempfile::TempPath,
    path: &std::path::Path,
) -> Result<(), ApiError> {
    for delay in [10, 20, 40, 80, 160] {
        match file.persist(path) {
            Ok(()) => return Ok(()),
            Err(e) if cfg!(windows) && matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) => {
                file = e.path;
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            Err(_) => return Err(failed()),
        }
    }
    file.persist(path).map_err(|_| failed())
}

#[cfg(all(test, windows))]
#[test]
fn privacy_replacement_keeps_the_previous_policy_when_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("visibility.json");
    fs::write(&dest, b"private").unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&dest)
        .unwrap();
    let stage = || {
        let f = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        fs::write(&f, b"unlisted").unwrap();
        f
    };
    assert!(publish_visibility(stage(), &dest).is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"private");
    drop(lock);
    publish_visibility(stage(), &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"unlisted");
}
impl LibraryEngine {
    // Server chooses the audience from authenticated peer state. Remote requests
    // never supply home privileges or request a local filesystem path.
    pub(super) fn partner_summary(&self, p: Value) -> Result<Value, ApiError> {
        if let Some(rows) = p["compare"].as_array() {
            return have(&self.index, rows);
        }
        if let Some(id) = p["id"].as_str() {
            let i = self.index.lookup(id)?;
            let loc = &self.index.locations[i];
            let level = self.index.privacy.level(loc);
            if level == Visibility::Private {
                return Err(missing());
            }
            let row = self.index.row(i);
            return Ok(
                json!({"id":id,"visibility":level,"title":row.title,"artist":row.artist.unwrap_or_default(),"size":loc.size}),
            );
        }
        if let Some(values) = p["ids"].as_array() {
            if values.len() > 20000 {
                return Err(bad());
            }
            let mut bytes = 0u64;
            let mut ids = vec![];
            for id in values.iter().filter_map(Value::as_str) {
                if let Ok(i) = self.index.lookup(id) {
                    let loc = &self.index.locations[i];
                    if self.index.privacy.level(loc) == Visibility::Public {
                        bytes = bytes.saturating_add(loc.size);
                        ids.push(id);
                    }
                }
            }
            return Ok(json!({"songs":ids.len(),"bytes":bytes,"ids":ids}));
        }
        let mut bytes = 0u64;
        let mut songs = 0;
        for loc in &self.index.locations {
            if self.index.privacy.level(loc) == Visibility::Public {
                songs += 1;
                bytes = bytes.saturating_add(loc.size);
            }
        }
        Ok(json!({"public_songs":songs,"public_bytes":bytes}))
    }
    pub(super) fn audience_page(&self, circle: bool, params: Value) -> Result<Value, ApiError> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Page {
            offset: usize,
            limit: usize,
            sizes: Option<std::collections::HashSet<u64>>,
            query: Option<String>,
        }
        let Page {
            offset,
            limit,
            sizes,
            query,
        } = parse(params)?;
        let matcher = query
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(amp_search::Matcher::new);
        let mut seq = 0u64;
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
            if let Some(m) = &matcher {
                let row = self.index.row(i);
                let doc = amp_search::Doc::new(
                    &row.title,
                    row.artist.as_deref().unwrap_or_default(),
                    "",
                    "",
                    "",
                    None,
                    None,
                );
                if m.score(&doc).is_none() {
                    continue;
                }
            }
            use std::hash::{Hash, Hasher};
            let mut state = std::collections::hash_map::DefaultHasher::new();
            (
                seq,
                &loc.id,
                (level == Visibility::Public).then_some((loc.size, loc.modified)),
                level == Visibility::Public,
            )
                .hash(&mut state);
            seq = state.finish();
            if total >= offset && songs.len() < limit {
                let mut row = self.index.row(i);
                if level == Visibility::Unlisted {
                    songs.push(json!({"id":row.id,"title":row.title,"artist":row.artist,"access":"request"}));
                } else {
                    row.path.clear();
                    row.visibility = Some(level);
                    let mut value = json!(row);
                    let extra = &self.index.library.tracks[i].preparation.extensions;
                    if let Some(hash) = extra.get("audio_hash").and_then(Value::as_u64) {
                        value["audio_hash"] = json!(hash);
                    }
                    if let Some(identity) = extra
                        .get("audio_id")
                        .and_then(|v| parse::<audio_id::AudioId>(v.clone()).ok())
                        .filter(|a| a.fp.len() <= 20000)
                    {
                        value["audio_id"] = json!(identity);
                    }
                    songs.push(value);
                }
            }
            total += 1;
        }
        Ok(json!({"songs":songs,"total":total,"seq":seq>>11}))
    }
    // Shared containers never confer access to the songs or lists they contain.
    fn circle_identity(&self, i: usize) -> Option<(u64, u64)> {
        let loc = &self.index.locations[i];
        let track = &self.index.library.tracks[i];
        if self.index.privacy.level(loc) != Visibility::Public
            || !data::media_kind::is_music(&track.path, &track.preparation)
            || !loc
                .relative
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| {
                    matches!(
                        x.to_ascii_lowercase().as_str(),
                        "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "aiff"
                    )
                })
        {
            return None;
        }
        let ext = &track.preparation.extensions;
        Some((
            ext.get("audio_hash")?.as_u64()?,
            ext.get("audio_id")?["duration_ms"]
                .as_u64()
                .filter(|ms| *ms > 0)?,
        ))
    }
    pub(super) fn circle_matches(&self, p: Value) -> Result<Value, ApiError> {
        let rows = p["songs"]
            .as_array()
            .filter(|v| v.len() <= 500)
            .ok_or_else(bad)?;
        let mut wanted = HashMap::new();
        let mut matches = vec![None::<String>; rows.len()];
        for (pos, row) in rows.iter().enumerate() {
            let hash = u64::from_str_radix(
                row["audio_hash"]
                    .as_str()
                    .filter(|h| h.len() == 16)
                    .ok_or_else(bad)?,
                16,
            )
            .map_err(|_| bad())?;
            let ms = row["duration_ms"].as_u64().ok_or_else(bad)?;
            wanted.entry((hash, ms)).or_insert_with(Vec::new).push(pos);
        }
        let mut seen = std::collections::HashSet::new();
        for (i, loc) in self.index.locations.iter().enumerate() {
            let Some(key) = self.circle_identity(i) else {
                continue;
            };
            if let Some(positions) = wanted.get(&key) {
                let unique = seen.insert(key);
                for pos in positions {
                    matches[*pos] = unique.then(|| loc.id.clone());
                }
            }
        }
        Ok(json!(matches))
    }
    pub(super) fn circle_tracks(&self, p: Value) -> Result<Value, ApiError> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Query {
            playlist: String,
            ids: Vec<String>,
        }
        let Query { playlist, ids } = parse(p)?;
        if ids.len() > 500 || playlist.is_empty() {
            return Err(bad());
        }
        let policy = &self.index.privacy;
        if policy
            .playlists
            .get(&playlist)
            .copied()
            .unwrap_or(policy.default)
            != Visibility::Public
        {
            return Err(missing());
        }
        let mut songs = Vec::new();
        for id in ids {
            let Ok(i) = self.index.lookup(&id) else {
                continue;
            };
            let Some((hash, ms)) = self.circle_identity(i) else {
                continue;
            };
            let track = &self.index.library.tracks[i];
            songs.push(json!({"title":track.title,"artist":search::track_columns::cell(track,"artist"),"audio_hash":format!("{hash:016x}"),"duration_ms":ms}));
        }
        Ok(json!(songs))
    }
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
                playlists,
                visibility,
            } = parse(p)?;
            let ids = ids.unwrap_or_default();
            if usize::from(!ids.is_empty())
                + usize::from(folder.is_some())
                + usize::from(playlist.is_some())
                + usize::from(playlists.is_some())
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
            } else if playlist.is_some() || playlists.is_some() {
                let ids = playlists.unwrap_or_else(|| playlist.into_iter().collect());
                if ids.is_empty()
                    || ids.len() > 4096
                    || ids.iter().any(|id| id.trim().is_empty() || id.len() > 256)
                {
                    return Err(bad());
                }
                let mut count = 0;
                for id in ids {
                    if next.playlists.get(&id).copied() == visibility {
                        continue;
                    }
                    if let Some(level) = visibility {
                        next.playlists.insert(id, level);
                    } else {
                        next.playlists.remove(&id);
                    }
                    count += 1;
                }
                if count == 0 {
                    return Ok(json!({"changed":0}));
                }
                json!({"changed":count})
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
