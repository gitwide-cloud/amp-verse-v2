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
        ctx.settings().set(settings)?;
        self.start_inbox(ctx);
        Ok(json!({"id":id,"pending":true}))
    }
    pub(super) async fn inbox_update(&mut self, ctx: &Ctx, p: Value) -> Result<Value, ApiError> {
        self.pump(ctx);
        let id = p["id"].as_str().ok_or_else(bad)?;
        let mut settings = ctx.settings().get();
        let item = &mut settings["download_inbox"][id];
        if !valid_hash(&item["sha256"]) {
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

#[cfg(test)]
mod tests {
    use super::*;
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
