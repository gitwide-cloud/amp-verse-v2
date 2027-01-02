//! Process AMP source labels through Library. Never open media links from a playlist.
use super::*;
use data::song_registry::legacy_id;
use std::{fs, io::Write};

fn key(text: &str) -> Result<String> {
    let (source, url) = text.rsplit_once(' ').ok_or_else(bad)?;
    if source.is_empty()
        || source.len() > 80
        || !source
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -_".contains(&b))
        || !url.starts_with("https://")
        || url.len() > 4096
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(bad());
    }
    // Export only ordinary shareable links. Never save common signed URL credentials.
    let address = &url["https://".len()..];
    let host = address.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty()
        || host.contains('@')
        || url.contains('#')
        || url.split_once('?').is_some_and(|(_, q)| {
            q.split('&').any(|part| {
                let key = part
                    .split('=')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                matches!(
                    key.as_str(),
                    "token"
                        | "access_token"
                        | "signature"
                        | "sig"
                        | "key"
                        | "password"
                        | "api_key"
                        | "x-amz-signature"
                        | "x-amz-credential"
                        | "x-goog-signature"
                )
            })
        })
    {
        return Err(bad());
    }
    Ok(legacy_id(text))
}

fn rows(body: &str) -> Result<(String, String, Vec<Value>)> {
    if body.len() > 650000 || body.contains(['\0', '\r']) {
        return Err(bad());
    }
    let mut lines = body.lines();
    if lines.next() != Some("#EXTM3U") {
        return Err(bad());
    }
    let title = name(
        lines
            .next()
            .and_then(|l| l.strip_prefix("#PLAYLIST:"))
            .ok_or_else(bad)?
            .into(),
    )?;
    let key_id = key(lines
        .next()
        .and_then(|l| l.strip_prefix("#AMP-PLAYLIST:"))
        .ok_or_else(bad)?)?;
    let mut rows = Vec::new();
    while let Some(info) = lines.next() {
        let (duration, label) = info
            .strip_prefix("#EXTINF:")
            .and_then(|s| s.split_once(','))
            .ok_or_else(bad)?;
        let seconds = duration.parse::<i64>().map_err(|_| bad())?;
        let track = key(lines
            .next()
            .and_then(|l| l.strip_prefix("#AMP-SOURCE:"))
            .ok_or_else(bad)?)?;
        if rows.len() >= 1000
            || lines.next() != Some(label)
            || label.is_empty()
            || label.len() > 1024
            || label.starts_with('#')
            || label.chars().any(char::is_control)
        {
            return Err(bad());
        }
        rows.push(json!({"key":track,"label":label,"seconds":seconds}));
    }
    if rows.is_empty() {
        return Err(bad());
    }
    Ok((key_id, title, rows))
}

// Only write generated playlist files. Never replace unrelated or user-edited files.
fn publish(root: &Path, title: &str, body: &str, last: &Value) -> Result<PathBuf> {
    let dir = root.join("Playlists");
    fs::create_dir_all(&dir).map_err(save_error)?;
    store::checked(&dir, true)?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(save_error)?;
    temp.write_all(body.as_bytes()).map_err(save_error)?;
    temp.as_file().sync_all().map_err(save_error)?;
    if let Some(file) = last["file"].as_str() {
        let path = Path::new(file);
        if path.parent() == Some(dir.as_path()) && path.extension().is_some_and(|e| e == "m3u8") {
            store::checked(path, false)?;
            if path.exists() {
                if path.metadata().map_err(save_error)?.len() > 650000 {
                    return Err(bad());
                }
                let old = fs::read_to_string(path).map_err(save_error)?;
                if old == body {
                    return Ok(path.into());
                }
                if last["hash"] != legacy_id(&old) {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "This exported playlist has been edited. Move it first.",
                    ));
                }
                temp.persist(path).map_err(|e| save_error(e.error))?;
                return Ok(path.into());
            }
        }
    }
    let clean = title
        .chars()
        .take(52)
        .map(|ch| if "<>:\"/\\|?*".contains(ch) { '_' } else { ch })
        .collect::<String>();
    let clean = clean.trim_matches([' ', '.']);
    let stem = clean
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_uppercase();
    let base = if clean.is_empty()
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || stem.starts_with("COM")
        || stem.starts_with("LPT")
    {
        format!("Playlist {clean}")
    } else {
        clean.to_owned()
    };
    for i in 1..=999 {
        let file = if i == 1 {
            format!("{base}.m3u8")
        } else {
            format!("{base} ({i}).m3u8")
        };
        let path = dir.join(file);
        match temp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => temp = e.file,
            Err(e) => return Err(save_error(e.error)),
        }
    }
    Err(failed())
}

fn set_entries(cfg: &mut Value, id: &str, title: &str, rows: &[Value]) {
    let entries = rows
        .iter()
        .filter_map(|r| r["id"].as_str().map(|id| Entry::Song { id: id.into() }))
        .collect::<Vec<_>>();
    let total = entries.len();
    cfg["crates"][id] = json!({"summary":{"kind":"playlist","name":title,"id":id,"folder":"","smart":false},
        "info":CrateInfo{entries,played:Default::default(),play_limit:1,auto_reset:AutoReset::Off,last_reset:None,total,remaining:total}});
}

pub(super) async fn handle(ctx: &Ctx, req: &Request) -> Result<Value> {
    if !matches!(&req.origin,Origin::Addon{id} if id.as_str()=="downloader")
        && !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="downloader")
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only Downloader can hand off source playlists.",
        ));
    }
    let body = req.params["body"].as_str().ok_or_else(bad)?;
    let (key, title, mut rows) = rows(body)?;
    let matches = ask(ctx, "library", "source_matches", json!({"rows":rows})).await?;
    let matched = matches
        .as_array()
        .filter(|m| m.len() == rows.len())
        .ok_or_else(failed)?;
    if req.method == "preview_source" {
        return Ok(matches);
    }
    for (row, m) in rows.iter_mut().zip(matched) {
        row["id"] = m["id"].clone();
        if m["status"] == "check" && row["id"].is_string() {
            row["alternate"] = json!(true);
        }
    }
    let id = format!("crate:source-{key}");
    let mut cfg = ctx.settings().get();
    let receipt = &cfg["source_lists"][&id];
    let prior = &cfg["crates"][&id];
    if !prior.is_null() {
        let previous = receipt["rows"]
            .as_array()
            .ok_or_else(bad)?
            .iter()
            .filter_map(|row| row["id"].as_str());
        let present = prior["info"]["entries"]
            .as_array()
            .ok_or_else(bad)?
            .iter()
            .map(|e| e["id"].as_str().unwrap_or_default());
        if !present.eq(previous) || prior["summary"]["name"] != receipt["title"] {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "This playlist has manual edits. Keep it or delete it before importing again.",
            ));
        }
    }
    #[cfg(any(test, target_os = "android"))]
    let root = ctx.data_dir().join("Downloads");
    #[cfg(not(any(test, target_os = "android")))]
    let root = dirs::download_dir().ok_or_else(missing)?;
    let file = publish(&root, &title, body, receipt)?;
    set_entries(&mut cfg, &id, &title, &rows);
    cfg["source_lists"][&id] =
        json!({"file":file,"hash":legacy_id(body),"title":title,"rows":rows});
    ctx.settings().set(cfg)?;
    ctx.announce("playlists.changed", Changed { id: id.clone() });
    Ok(json!({"id":id,"file":file,"songs":rows.len()}))
}
// A folder delivery can precede its Library scan. Only bind paths that Library has indexed.
pub(super) async fn link_indexed(ctx: &Ctx) {
    let cfg = ctx.settings().get();
    let mut pending = std::collections::BTreeMap::new();
    if let Some(lists) = cfg["source_lists"].as_object() {
        for (id, receipt) in lists {
            if cfg["crates"][id].is_null() {
                continue;
            }
            for row in receipt["rows"].as_array().into_iter().flatten() {
                if let (Some(key), Some(path)) = (row["key"].as_str(), row["pending_path"].as_str())
                {
                    pending.insert(key, path);
                }
            }
        }
    }
    if pending.is_empty() {
        return;
    }
    let paths: Vec<_> = pending.values().collect();
    if let Ok(result) = ask(ctx, "library", "ids_for_paths", json!({"paths":paths})).await
        && let Some(ids) = result["ids"].as_array()
        && ids.len() == pending.len()
    {
        let found: std::collections::HashMap<_, _> = pending
            .keys()
            .copied()
            .zip(ids)
            .filter(|(_, id)| id.is_string())
            .map(|(key, id)| (key, json!({"id":id})))
            .collect();
        if !found.is_empty() {
            let _ = apply_arrivals(ctx, &found);
        }
    }
}

pub(super) fn source_arrived(ctx: &Ctx, params: Value) -> Result<Value> {
    let track = params["key"].as_str().ok_or_else(bad)?;
    if !params["id"]
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 512)
        && !params["path"]
            .as_str()
            .is_some_and(|s| s.len() <= 4096 && Path::new(s).is_absolute())
    {
        return Err(bad());
    }
    apply_arrivals(
        ctx,
        &std::collections::HashMap::from([(track, params.clone())]),
    )
}
fn apply_arrivals(ctx: &Ctx, arrivals: &std::collections::HashMap<&str, Value>) -> Result<Value> {
    let mut cfg = ctx.settings().get();
    let mut updates = Vec::new();
    if let Some(lists) = cfg["source_lists"].as_object() {
        for (id, receipt) in lists {
            if cfg["crates"][id].is_null() {
                continue;
            }
            let mut rows = receipt["rows"].as_array().ok_or_else(failed)?.clone();
            if !rows.iter().any(|row| {
                (row["id"].is_null() || row["alternate"] == true)
                    && row["key"]
                        .as_str()
                        .is_some_and(|key| arrivals.contains_key(key))
            }) {
                continue;
            }
            let saved = rows
                .iter()
                .filter_map(|row| row["id"].as_str())
                .collect::<Vec<_>>();
            let Some(entries) = cfg["crates"][id]["info"]["entries"].as_array() else {
                continue;
            };
            if !entries
                .iter()
                .map(|e| e["id"].as_str().unwrap_or_default())
                .eq(saved)
            {
                continue;
            }
            for row in &mut rows {
                if (row["id"].is_null() || row["alternate"] == true)
                    && row["key"]
                        .as_str()
                        .is_some_and(|key| arrivals.contains_key(key))
                {
                    let entry = &arrivals[row["key"].as_str().ok_or_else(bad)?];
                    if entry["path"].is_string() {
                        row["pending_path"] = entry["path"].clone();
                    } else {
                        row["id"] = entry["id"].clone();
                        row.as_object_mut().ok_or_else(bad)?.remove("alternate");
                        row.as_object_mut().ok_or_else(bad)?.remove("pending_path");
                    }
                }
            }
            updates.push((id.clone(), rows));
        }
    }
    if updates.is_empty() {
        return Ok(Value::Null);
    }
    for (id, rows) in &updates {
        let entries = rows
            .iter()
            .filter_map(|r| r["id"].as_str().map(|id| Entry::Song { id: id.into() }))
            .collect::<Vec<_>>();
        let info = &mut cfg["crates"][id]["info"];
        let added = entries
            .len()
            .saturating_sub(info["entries"].as_array().map_or(0, Vec::len));
        info["total"] = json!(entries.len());
        info["remaining"] = json!(info["remaining"].as_u64().unwrap_or_default() + added as u64);
        info["entries"] = json!(entries);
        cfg["source_lists"][id]["rows"] = json!(rows);
    }
    ctx.settings().set(cfg)?;
    for (id, _) in updates {
        ctx.announce("playlists.changed", Changed { id });
    }
    Ok(Value::Null)
}
pub(super) fn wanted(ctx: &Ctx) -> Result<Value> {
    let cfg = ctx.settings().get();
    let mut items = Vec::new();
    let mut shared_keys = std::collections::HashSet::new();
    if let Some(lists) = cfg["source_lists"].as_object() {
        for (id, receipt) in lists {
            if cfg["crates"][id].is_null() {
                continue;
            }
            for (position, row) in receipt["rows"]
                .as_array()
                .ok_or_else(failed)?
                .iter()
                .enumerate()
            {
                if !row["id"].is_null() {
                    continue;
                }
                if let Some(key) = row["key"].as_str()
                    && key.starts_with("icq:")
                    && !shared_keys.insert(key)
                {
                    continue;
                }
                let label = row["label"].as_str().ok_or_else(failed)?;
                let (artist, title) = label.split_once(" - ").unwrap_or(("", label));
                items.push(json!({"id":format!("{id}:{position}"),"key":row["key"],"artist":artist,"title":title,"playlist":receipt["title"],"replaces":"","search":label,"step":"find","progress":null,"link":null}));
                if items.len() >= 500 {
                    return Ok(Value::Array(items));
                }
            }
        }
    }
    Ok(Value::Array(items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    fn request(method: &str, body: &str) -> Request {
        Request {
            id: 1,
            engine: "playlists".parse().unwrap(),
            method: method.into(),
            params: json!({"body":body}),
            origin: Origin::Addon {
                id: "downloader".parse().unwrap(),
            },
        }
    }
    #[tokio::test]
    async fn playlist_reimport_and_missing_slots() {
        let profile = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let c = fake.ctx("playlists".parse().unwrap(), profile.path().into());
        let mut body = String::from(
            "#EXTM3U\n#PLAYLIST:Five tones\n#AMP-PLAYLIST:Offline tones https://audio.invalid/playlist\n",
        );
        for n in 1..=5 {
            body.push_str(&format!("#EXTINF:2,Fixture - Tone {n}\n#AMP-SOURCE:Offline tones https://audio.invalid/{n}\nFixture - Tone {n}\n"));
        }
        fake.replies.lock().unwrap().insert(
            "library.source_matches".into(),
            Outcome::Ok(json!([
                {"id":"a"},{"status":"missing"},{"id":"c","status":"check"},{"id":"d"},{"status":"missing"}
            ])),
        );
        let out = profile.path().join("Downloads").join("Playlists");
        fs::create_dir_all(&out).unwrap();
        let existing = out.join("Five tones.m3u8");
        fs::write(&existing, "existing").unwrap();
        let req = request("import_source", &body);
        let first = handle(&c, &req).await.unwrap();
        assert_eq!(first["songs"], 5);
        assert_eq!(first["file"], json!(out.join("Five tones (2).m3u8")));
        assert_eq!(fs::read_to_string(&existing).unwrap(), "existing");
        assert_eq!(
            fs::read_to_string(first["file"].as_str().unwrap()).unwrap(),
            body
        );
        assert_eq!(handle(&c, &req).await.unwrap(), first);
        assert_eq!(wanted(&c).unwrap().as_array().unwrap().len(), 2);
        let id = first["id"].as_str().unwrap();
        assert_eq!(
            c.settings().get()["crates"][id]["info"]["entries"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let path = profile.path().join("tone5.mp3");
        source_arrived(
            &c,
            json!({"path":path,"key":legacy_id("Offline tones https://audio.invalid/5")}),
        )
        .unwrap();
        fake.replies.lock().unwrap().insert(
            "library.ids_for_paths".into(),
            Outcome::Ok(json!({"ids":[null]})),
        );
        link_indexed(&c).await;
        assert_eq!(wanted(&c).unwrap().as_array().unwrap().len(), 2);
        fake.replies.lock().unwrap().insert(
            "library.ids_for_paths".into(),
            Outcome::Ok(json!({"ids":["5"]})),
        );
        link_indexed(&c).await;
        assert_eq!(wanted(&c).unwrap().as_array().unwrap().len(), 1);
        for n in [5, 2, 3] {
            source_arrived(&c,json!({"id":format!("{n}"),"key":legacy_id(&format!("Offline tones https://audio.invalid/{n}"))})).unwrap();
        }
        let cfg = c.settings().get();
        let ids = cfg["crates"][id]["info"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["a", "2", "3", "d", "5"]);
        let mut get = req.clone();
        get.origin = Origin::LocalUi;
        get.method = "get".into();
        get.params = json!({"id":id});
        fake.replies.lock().unwrap().clear();
        let details = dispatch(Playlists::default(), get, &c).await.unwrap();
        assert_eq!(details["song_ids"], json!(ids));
        assert!(wanted(&c).unwrap().as_array().unwrap().is_empty());
        let mut other = req.clone();
        other.origin = Origin::Addon {
            id: "community.foo.test".parse().unwrap(),
        };
        assert!(handle(&c, &other).await.is_err());
        assert!(rows(&body.replace("https://audio.invalid/2", "file:///tmp/x")).is_err());
    }
}
