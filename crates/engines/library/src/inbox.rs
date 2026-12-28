//! Host-staged media only. The worker never holds Library's inbox while Server
//! or Genius asks Library for song metadata.
use super::*;
use sha2::{Digest, Sha256};
use std::{fs, time::Duration};

fn digest(path: &Path) -> Result<String, ApiError> {
    let metadata = path.symlink_metadata().map_err(|_| missing())?;
    if !metadata.is_file()
        || !(1..=256 * 1024 * 1024).contains(&metadata.len())
        || path.canonicalize().map_err(|_| missing())? != path
    {
        return Err(bad());
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path).map_err(|_| missing())?, &mut hash)
        .map_err(|_| failed())?;
    Ok(format!("{:x}", hash.finalize()))
}

async fn process(ctx: &Ctx, id: &str, pending: &Value, phone: bool) -> Option<Value> {
    if !phone {
        return match ctx
            .ask("genius", "analyze", json!({"ids":[id],"priority":"normal"}))
            .await
        {
            Outcome::Ok(_) => Some(json!({"id":id,"accepted":true})),
            _ => None,
        };
    }
    if let Some(receipt) = pending.get("receipt") {
        let Outcome::Ok(result) = ctx.ask("server", "upload_result", receipt).await else {
            return None;
        };
        return Some(json!({"id":id,"result":result}));
    }
    let Outcome::Ok(source) = ctx.ask("server", "catalog_source", json!({})).await else {
        return None;
    };
    if !source.is_string() {
        return None;
    }
    let Outcome::Ok(receipt) = ctx
        .ask(
            "server",
            "upload_song",
            json!({"id":id,"source":source,"sha256":pending["sha256"]}),
        )
        .await
    else {
        return None;
    };
    Some(json!({"id":id,"upload":receipt,"source":source}))
}

fn valid_hash(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn validated_fields(pending: &Value, result: &Value) -> Result<Value, ApiError> {
    let receipt = &pending["receipt"];
    let fields = &result["fields"];
    if !valid_hash(&receipt["source"])
        || receipt["source"] != result["source"]
        || receipt["song_id"] != result["song_id"]
        || !receipt["song_id"].is_string()
        || receipt["id"] != pending["sha256"]
        || !valid_hash(&receipt["id"])
        || !fields.as_object().is_some_and(|o| {
            !o.is_empty()
                && o.values()
                    .all(|v| v["value"] != Value::Null && v["source"].is_string())
        })
        || !fields
            .as_object()
            .is_some_and(|o| o.values().any(|v| v["source"] == "deep"))
        || fields.to_string().len() > 1024 * 1024
    {
        return Err(bad());
    }
    let tag = &fields["tags"];
    let mut tags = json!({});
    if tag["source"] == "manual"
        || (tag["source"] == "online"
            && tag["confidence"]
                .as_f64()
                .is_some_and(|c| (0.9..=1.).contains(&c)))
    {
        for key in [
            "artist",
            "title",
            "album",
            "album_artist",
            "track",
            "version",
            "genre",
            "year",
            "mbid",
            "artist_mbid",
            "release_mbid",
        ] {
            let v = &tag["value"][key];
            if v.as_str().is_some_and(|s| {
                !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
            }) || v.is_u64()
            {
                tags[key] = v.clone();
            }
        }
    }
    let organize = tags["title"].is_string() && tags["artist"].is_string();
    Ok(
        json!({"state":"done","fields":fields,"tags":tags,"write_tags":organize,"organize":organize}),
    )
}

impl LibraryEngine {
    pub(super) fn start_inbox(&mut self, ctx: &Ctx) {
        while self.inbox.try_join_next().is_some() {}
        if !self.inbox.is_empty()
            || ctx.settings().get()["download_inbox"]
                .as_object()
                .is_none_or(|o| o.is_empty())
        {
            return;
        }
        let ctx = ctx.clone();
        self.inbox.spawn(async move {
            loop {
                let settings = ctx.settings().get();
                let Some(queue) = settings["download_inbox"].as_object() else {
                    return;
                };
                if queue.is_empty() {
                    return;
                }
                for (id, item) in queue {
                    if let Some(update) = process(&ctx, id, item, cfg!(target_os = "android")).await
                    {
                        ctx.ask("library", "inbox_update", update).await;
                    }
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        });
    }

    pub(super) async fn receive_download(
        &mut self,
        ctx: &Ctx,
        p: Value,
    ) -> Result<Value, ApiError> {
        let name = p["path"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 240
                    && !s.starts_with('.')
                    && !s.contains(['/', '\\', ':'])
                    && !s.chars().any(char::is_control)
            })
            .ok_or_else(bad)?;
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .ok_or_else(bad)?
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "opus"
        ) {
            return Err(bad());
        }
        if let Some(root) = p.get("watched_folder") {
            let folder = self.folder(root.as_str().ok_or_else(bad)?)?;
            if self.book_roots.contains(&folder) {
                return Err(bad());
            }
            return self.upload_change(
                ctx,
                "watched_download",
                &json!({"folder":folder,"file":name}),
            );
        }
        let profile = ctx.data_dir().canonicalize().map_err(|_| missing())?;
        let folder = profile.join("inbox");
        if self.book_roots.contains(&folder)
            || folder.canonicalize().map_err(|_| missing())? != folder
        {
            return Err(bad());
        }
        let path = folder.join(name);
        let hash = tokio::task::spawn_blocking(move || {
            let hash = digest(&path)?;
            lofty::read_from_path(&path).map_err(|_| bad())?;
            Ok::<_, ApiError>(hash)
        })
        .await
        .map_err(|_| failed())??;
        let folder_name = folder.to_str().ok_or_else(bad)?.to_owned();
        self.folders.insert(folder, folder_name);
        let song = self.upload_change(ctx, "receive_download", &json!({"file":name}))?;
        let id = song["id"].as_str().ok_or_else(bad)?;
        let mut settings = ctx.settings().get();
        settings["folders"] = json!(self.folders.values().collect::<Vec<_>>());
        let item = &mut settings["download_inbox"][id];
        if item.is_null() {
            *item = json!({"sha256":hash,"file":name});
        } else if item["sha256"] != hash || item["file"] != name {
            return Err(bad());
        }
        let key = p["source"]
            .as_str()
            .filter(|s| {
                s.strip_prefix("song_")
                    .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            })
            .map(str::to_owned);
        if let Some(key) = key.as_ref() {
            settings["download_sources"][key] = json!(id);
        }
        ctx.settings().set(settings)?;
        self.start_inbox(ctx);
        Ok(json!({"id":id,"pending":true,"key":key}))
    }
    pub(super) async fn inbox_update(&mut self, ctx: &Ctx, p: Value) -> Result<Value, ApiError> {
        self.pump(ctx);
        let id = p["id"].as_str().ok_or_else(bad)?;
        let mut settings = ctx.settings().get();
        let item = &mut settings["download_inbox"][id];
        if !valid_hash(&item["sha256"]) && (cfg!(target_os = "android") || item["watched"] != true)
        {
            return Err(bad());
        }
        if cfg!(target_os = "android") {
            if let Some(upload) = p.get("upload") {
                if !item["receipt"].is_null()
                    || !valid_hash(&p["source"])
                    || upload["id"] != item["sha256"]
                    || upload["analysis_queued"] != true
                    || !upload["song_id"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 256)
                {
                    return Err(bad());
                }
                item["receipt"] =
                    json!({"id":upload["id"],"source":p["source"],"song_id":upload["song_id"]});
                ctx.settings().set(settings)?;
                return Ok(Value::Null);
            }
            let mut apply = validated_fields(item, &p["result"])?;
            let index = self.index.lookup(id)?;
            let loc = &self.index.locations[index];
            let root = ctx
                .data_dir()
                .canonicalize()
                .map_err(|_| missing())?
                .join("inbox");
            if loc.root != root || loc.relative != Path::new(item["file"].as_str().ok_or_else(bad)?)
            {
                return Err(bad());
            }
            let path = root.join(&loc.relative);
            if item["sha256"]
                != tokio::task::spawn_blocking(move || digest(&path))
                    .await
                    .map_err(|_| failed())??
            {
                return Err(bad());
            }
            apply["id"] = json!(id);
            self.analysis_request("apply_analysis", apply, ctx).await?;
        } else if p["accepted"] != true {
            return Err(bad());
        }
        settings["download_inbox"]
            .as_object_mut()
            .ok_or_else(bad)?
            .remove(id);
        ctx.settings().set(settings)?;
        Ok(Value::Null)
    }
}

fn recording(artist: &str, title: &str) -> Option<(String, String)> {
    let clean = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let artist = clean(artist);
    let title = title
        .split_once(" - ")
        .filter(|(prefix, _)| {
            prefix.trim().parse::<u16>().is_ok()
                || clean(prefix.split(',').next().unwrap_or_default()) == artist
        })
        .map_or(title, |(_, title)| title);
    let title = clean(title.split(['(', '[']).next()?);
    (!artist.is_empty() && !title.is_empty()).then_some((artist, title))
}

pub(super) async fn server_versions(ctx: &Ctx, rows: &Value, result: &mut Value) {
    let Some(items) = result.as_array_mut() else {
        return;
    };
    let mut wanted = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        if item["status"] == "missing"
            && let Some((artist, title)) =
                rows[i]["label"].as_str().and_then(|s| s.split_once(" - "))
            && let Some(key) = recording(artist, title)
        {
            wanted.entry(key).or_insert_with(Vec::new).push(i);
        }
    }
    if wanted.is_empty() {
        return;
    }
    let Ok(source) = catalog::source(ctx).await else {
        return;
    };
    let dir = ctx.data_dir();
    let blocked = dir.join(format!("catalog-{source}.blocked"));
    if blocked.try_exists().unwrap_or(true) {
        return;
    }
    let Ok(file) = fs::File::open(dir.join(format!("catalog-{source}.json"))) else {
        return;
    };
    let mut found = HashMap::new();
    for line in std::io::BufRead::lines(std::io::BufReader::new(file)) {
        let Some(page) = line
            .ok()
            .and_then(|s| serde_json::from_str::<CatalogPage>(&s).ok())
        else {
            return;
        };
        for song in page.songs {
            if !song.skip
                && let Some(key) =
                    recording(song.artist.as_deref().unwrap_or_default(), &song.title)
                && wanted.contains_key(&key)
            {
                found
                    .entry(key)
                    .and_modify(|hit| *hit = None)
                    .or_insert(Some(song));
            }
        }
    }
    if blocked.try_exists().unwrap_or(true) {
        return;
    }
    for (key, positions) in wanted {
        if let Some(Some(song)) = found.get(&key) {
            for i in positions {
                items[i] = json!({"status":"check","title":song.title,"id":format!("server:{source}:{}",song.id)});
            }
        }
    }
}

impl LibraryEngine {
    // Imported playlists can outlive path-based song IDs after a NAS rescan.
    pub(super) fn source_relinks(&self, rows: &Value) -> Result<Value, ApiError> {
        let rows = rows
            .as_array()
            .filter(|a| a.len() <= 1000)
            .ok_or_else(bad)?;
        let mut wanted = HashMap::new();
        for row in rows {
            if let (Some(id), Some(key)) = (row["id"].as_str(), row["key"].as_str())
                && !id.starts_with("server:")
                && !self.index.ids.contains_key(id)
                && row["alternate"] != true
            {
                wanted.entry(key).or_insert_with(Vec::new).push(id);
            }
        }
        if wanted.is_empty() {
            return Ok(json!({}));
        }
        let mut result = json!({});
        for loc in &self.index.locations {
            let Some(stem) = loc.relative.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some((_, video)) = stem.split_at_checked(stem.len().saturating_sub(12)) else {
                continue;
            };
            let Some(video) = video.strip_prefix('_') else {
                continue;
            };
            if video.len() != 11
                || !video
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                continue;
            }
            let key = data::song_registry::legacy_id(&format!(
                "youtube https://www.youtube.com/watch?v={video}"
            ));
            if let Some(ids) = wanted.get(key.as_str()) {
                for &id in ids {
                    // Never guess between two files for the same recording.
                    if result.get(id).is_some_and(|v| v != &loc.id) {
                        result[id] = Value::Null;
                    } else {
                        result[id] = json!(loc.id);
                    }
                }
            }
        }
        Ok(result)
    }
    pub(super) fn source_matches(&self, ctx: &Ctx, p: &Value) -> Result<Value, ApiError> {
        use data::playlist_text_import as text;
        let rows = p["rows"]
            .as_array()
            .filter(|a| a.len() <= 1000)
            .ok_or_else(bad)?;
        let settings = ctx.settings().get();
        let mut labels = Vec::with_capacity(rows.len());
        for row in rows {
            let label = row["label"].as_str().ok_or_else(bad)?;
            let (artist, title) = label.split_once(" - ").unwrap_or(("", label));
            labels.push(text::Wanted {
                artist: artist.into(),
                title: title.into(),
            });
        }
        // A tagged alternate version is a suggestion, never an exact identity.
        let mut variants = HashMap::new();
        for (i, t) in self.index.library.tracks.iter().enumerate() {
            let Some(artist) = t
                .preparation
                .extensions
                .get("artist")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
            else {
                continue;
            };
            let Some(key) = recording(artist, &t.title) else {
                continue;
            };
            variants
                .entry(key)
                .and_modify(|hit| *hit = None)
                .or_insert(Some(i));
        }
        let mut result = Vec::with_capacity(rows.len());
        for (row, matched) in rows
            .iter()
            .zip(text::match_library(&self.index.library, &labels))
        {
            let key = row["key"].as_str().ok_or_else(bad)?;
            let bound = settings["download_sources"][key]
                .as_str()
                .and_then(|id| self.index.lookup(id).ok());
            let item = bound.or(matched.track).and_then(|i| {
                let t = &self.index.library.tracks[i];
                if bound.is_none()
                    && row["seconds"].as_f64().is_some_and(|s| {
                        s > 0.
                            && t.preparation
                                .analysis
                                .as_ref()
                                .is_some_and(|a| a.duration > 0. && (s - a.duration).abs() > 3.)
                    })
                {
                    return None;
                }
                Some(json!({"id":self.index.locations[i].id,"title":t.title,"status":"have"}))
            });
            let item = item.or_else(|| {
                let key = recording(&matched.wanted.artist, &matched.wanted.title)?;
                let i = variants.get(&key).copied().flatten()?;
                let t = &self.index.library.tracks[i];
                if key.1.is_empty() || matched.wanted.title.eq_ignore_ascii_case(&t.title) {
                    return None;
                }
                Some(json!({"id":self.index.locations[i].id,"title":t.title,"status":"check"}))
            });
            result.push(item.unwrap_or_else(|| json!({"status":"missing"})));
        }
        Ok(Value::Array(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_require_a_matching_artist_and_title() {
        assert_eq!(
            recording("A-B", "A B, Guest - Title (Remix)"),
            recording("A B", "05 - Title")
        );
        assert_ne!(recording("Other", "Title"), recording("A B", "Title"));
        assert!(recording("", "Title").is_none());
    }
    #[test]
    fn only_completed_analysis_for_the_receipt_can_organize() {
        let source = "c".repeat(64);
        let hash = "a".repeat(64);
        let mut item =
            json!({"sha256":hash,"receipt":{"id":hash,"source":source,"song_id":"song_1"}});
        let mut result = json!({"source":source,"song_id":"song_1","fields":{"bpm":{"value":120,"source":"quick"},"tags":{"source":"online","confidence":0.98,"value":{"title":"Example","artist":"Fixture"}}}});
        assert!(validated_fields(&item, &result).is_err());
        result["fields"]["grid"] = json!({"source":"deep","value":[1,2]});
        assert_eq!(validated_fields(&item, &result).unwrap()["organize"], true);
        result["fields"]["tags"]["confidence"] = json!(0.7);
        assert_eq!(validated_fields(&item, &result).unwrap()["organize"], false);
        for key in ["source", "song_id"] {
            let mut other = result.clone();
            other[key] = json!("wrong");
            assert!(validated_fields(&item, &other).is_err());
        }
        item["sha256"] = json!("b".repeat(64));
        assert!(validated_fields(&item, &result).is_err());
    }
}
