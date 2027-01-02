//! Crates preview their sources until generated. Shared reads always recheck access.
mod snapshot;
use super::*;
use snapshot::Snapshot;
use std::collections::{BTreeMap, HashSet};

#[derive(serde::Deserialize, Serialize)]
struct Crate {
    summary: Summary,
    info: CrateInfo,
    #[serde(default)]
    folders: Vec<PathBuf>,
    #[serde(default)]
    snapshot: Option<Snapshot>,
    #[serde(default)]
    pending: bool,
}

fn load(ctx: &Ctx) -> Result<BTreeMap<String, Crate>> {
    let value = ctx.settings().get()["crates"].take();
    if value.is_null() {
        Ok(BTreeMap::new())
    } else {
        parse(value)
    }
}
pub(super) async fn station_entries(
    ctx: &Ctx,
    id: &str,
    audience: Option<bool>,
) -> Result<Vec<Entry>> {
    let c = load(ctx)?.remove(id).ok_or_else(missing)?;
    let Some(snapshot) = c.snapshot else {
        return Ok(c.info.entries);
    };
    let mut songs = snapshot.ids(ctx, audience).await?;
    if let Some(public) = audience {
        let allowed = project(ctx, public, &[id], &songs).await?;
        if !allowed.lists.iter().any(|key| key == id) {
            return Err(missing());
        }
        songs = allowed.songs;
    }
    Ok(songs.into_iter().map(|id| Entry::Song { id }).collect())
}
pub(super) fn summaries(ctx: &Ctx, p: &Value) -> Result<Vec<Value>> {
    let matcher = p["query"]
        .as_str()
        .filter(|q| !q.trim().is_empty())
        .map(Matcher::new);
    Ok(load(ctx)?
        .into_values()
        .filter(|c| {
            p["folder"].as_str().is_none_or(|f| c.summary.folder == f)
                && matcher
                    .as_ref()
                    .is_none_or(|m| m.score(&Doc::title(&c.summary.name)).is_some())
        })
        .map(|c| json!(c.summary))
        .collect())
}

fn now() -> i64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs() as i64
}

// A local snapshot can refer to songs in multiple roots. Store the ids,
// never paths supplied by the sending server. The receipt survives deletion
// so a pending offer does not resurrect a locally deleted playlist.
pub(super) fn receive(ctx: &Ctx, p: Value) -> Result<Value> {
    let job = p["id"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(bad)?;
    let id = format!("crate:{job}");
    let mut cfg = ctx.settings().get();
    if cfg["partner_receipts"][job].is_object() {
        return Ok(json!({"id":id}));
    }
    let ids: Vec<String> = parse(p["song_ids"].clone())?;
    if ids.is_empty()
        || ids.len() > 500
        || ids
            .iter()
            .any(|id| id.is_empty() || id.len() > 512 || id.starts_with("server:"))
    {
        return Err(bad());
    }
    let mut all = load(ctx)?;
    if all.contains_key(&id) {
        return Err(bad());
    }
    let count = ids.len();
    let summary = Summary {
        id: id.clone(),
        kind: "crate".into(),
        smart: false,
        name: name(parse(p["name"].clone())?)?,
        folder: String::new(),
    };
    let info = CrateInfo {
        entries: ids.into_iter().map(|id| Entry::Song { id }).collect(),
        played: BTreeMap::new(),
        play_limit: 1,
        auto_reset: AutoReset::Off,
        last_reset: Some(now()),
        remaining: count,
        total: count,
    };
    all.insert(
        id.clone(),
        Crate {
            summary,
            info,
            folders: vec![],
            snapshot: None,
            pending: false,
        },
    );
    cfg["crates"] = json!(all);
    cfg["partner_receipts"][job] =
        json!({"kind":"partner","name":p["partner"],"playlist":p["playlist"]});
    ctx.settings().set(cfg)?;
    ctx.announce("playlists.changed", Changed { id: id.clone() });
    Ok(json!({"id":id}))
}

async fn expand(
    ctx: &Ctx,
    roots: &[Folder],
    c: &mut Crate,
    audience: Option<bool>,
) -> Result<Vec<String>> {
    let mut songs = Vec::new();
    let mut entries = Vec::new();
    if let Some(public) = audience {
        if project(ctx, public, &[&c.summary.id], &[])
            .await?
            .lists
            .is_empty()
        {
            return Err(missing());
        }
        c.summary.folder.clear();
    }
    if let Some(snapshot) = &c.snapshot {
        songs = snapshot.ids(ctx, audience).await?;
        entries = if audience.is_some() {
            songs.iter().cloned().map(|id| Entry::Song { id }).collect()
        } else {
            std::mem::take(&mut c.info.entries)
        };
    } else {
        for entry in std::mem::take(&mut c.info.entries) {
            match &entry {
                Entry::Song { id } => songs.push(id.clone()),
                Entry::Playlist { id } => {
                    let result = snapshot::playlist(ctx, roots, id, audience).await;
                    let mut data = match result {
                        Ok(v) => v,
                        Err(e) if e.code == ErrorCode::NotFound => {
                            if audience.is_none() {
                                entries.push(entry);
                            }
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    songs.extend(parse::<Vec<String>>(data["song_ids"].take())?);
                }
            }
            entries.push(entry);
        }
        // Keep removed source paths visible to the owner for repair. Explicit
        // generation still requires every selected folder to be indexed.
        let available = c
            .folders
            .iter()
            .filter(|p| snapshot::usable(p, roots))
            .cloned()
            .collect::<Vec<_>>();
        songs.extend(snapshot::folders(ctx, roots, &available).await?);
    }
    let mut seen = HashSet::new();
    // DJ snapshots, like partner receipts, retain intentional repeats.
    if !c.summary.id.starts_with("crate:dj-")
        && !c.summary.id.starts_with("crate:source-")
        && !c.summary.id.starts_with("crate:copy-")
        && !c
            .summary
            .id
            .strip_prefix("crate:")
            .is_some_and(|job| ctx.settings().get()["partner_receipts"][job].is_object())
    {
        songs.retain(|id| seen.insert(id.clone()));
    }
    if c.summary.id.starts_with("crate:source-") && !songs.is_empty() {
        let rows = ctx.settings().get()["source_lists"][&c.summary.id]["rows"].take();
        if rows.is_array()
            && let Ok(links) = ask(ctx, "library", "source_matches", json!({"relink":rows})).await
            && let Some(links) = links.as_object()
        {
            for song in &mut songs {
                if let Some(new) = links.get(song.as_str()).and_then(Value::as_str) {
                    *song = new.to_owned();
                }
            }
        }
    }
    if let Some(public) = audience {
        let allowed = project(ctx, public, &[&c.summary.id], &songs).await?;
        if allowed.lists.is_empty() {
            return Err(missing());
        }
        songs = allowed.songs;
        let included: HashSet<_> = songs.iter().collect();
        entries.retain(|e| match e {
            Entry::Song { id } => included.contains(id),
            Entry::Playlist { .. } => true,
        });
        c.info.played.retain(|id, _| included.contains(id));
    }
    c.info.entries = entries;
    c.info.total = songs.len();
    c.info.remaining = songs
        .iter()
        .filter(|id| c.info.played.get(*id).copied().unwrap_or_default() < c.info.play_limit)
        .count();
    Ok(songs)
}

pub(super) async fn dispatch(
    ctx: &Ctx,
    roots: Vec<Folder>,
    req: Request,
    audience: Option<bool>,
) -> Result<Value> {
    let mut all = load(ctx)?;
    let local = matches!(req.origin, Origin::LocalUi);
    let audience = match &req.origin {
        Origin::Companion => Some(true),
        Origin::Addon { id } if id.as_str() != "dj" => Some(true),
        _ => audience,
    };
    let p = req.params;
    let method = req.method.as_str();
    let create = method == "create_crate";
    let id = if create {
        let args: Create = parse(p.clone())?;
        let id = format!("crate:{}", coordination::token());
        let folder = args.folder.unwrap_or_default();
        if !folder.is_empty() && !roots.iter().any(|r| r.music == Path::new(&folder)) {
            return Err(missing());
        }
        all.insert(
            id.clone(),
            Crate {
                folders: vec![],
                snapshot: None,
                pending: false,
                summary: Summary {
                    id: id.clone(),
                    kind: "crate".into(),
                    smart: false,
                    name: name(args.name)?,
                    folder,
                },
                info: CrateInfo {
                    entries: vec![],
                    played: BTreeMap::new(),
                    play_limit: 1,
                    auto_reset: AutoReset::Off,
                    last_reset: Some(now()),
                    remaining: 0,
                    total: 0,
                },
            },
        );
        id
    } else {
        p["id"].as_str().ok_or_else(bad)?.to_owned()
    };
    let managed = matches!(
        method,
        "crate_generate" | "crate_add_folder" | "crate_remove_folder"
    );
    if managed
        && (!local || audience.is_some() || all.get(&id).is_none_or(|c| c.summary.kind != "crate"))
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only the local crate editor can manage sources.",
        ));
    }
    if method == "crate_add_playlist"
        && let Some(target) = p["playlist_id"]
            .as_str()
            .filter(|s| s.starts_with("crate:"))
        && all.get(target).is_none_or(|c| c.summary.kind != "playlist")
    {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "A crate can't hold another crate.",
        ));
    }
    let c = all.get_mut(&id).ok_or_else(missing)?;
    if c.snapshot.is_some()
        && matches!(
            method,
            "add"
                | "replace_song"
                | "remove"
                | "move"
                | "crate_add_playlist"
                | "crate_add_folder"
                | "crate_remove_folder"
        )
    {
        c.pending = true;
    }
    let mut generated = None;
    // Editing positions index playable entries. Translate them to ordered
    // receipt positions without moving or removing the intervening gaps.
    let mut receipt = if id.starts_with("crate:copy-")
        && matches!(
            method,
            "add" | "replace_song" | "remove" | "move" | "crate_add_playlist"
        ) {
        ctx.settings().get()["source_lists"][&id]["rows"]
            .as_array()
            .cloned()
    } else {
        None
    };
    let position = |rows: &[Value], index: usize| {
        rows.iter()
            .enumerate()
            .filter(|(_, r)| !r["id"].is_null())
            .nth(index)
            .map_or(rows.len(), |(i, _)| i)
    };
    let entries = &mut c.info.entries;
    match method {
        "get" | "play" => {
            let songs = expand(ctx, &roots, c, audience).await?;
            let options = options(ctx, &id)?;
            if method == "get" {
                let page: Get = parse(p)?;
                let total = songs.len();
                let song_ids = songs
                    .into_iter()
                    .skip(page.offset.unwrap_or(0))
                    .take(page.limit.unwrap_or(usize::MAX))
                    .collect::<Vec<_>>();
                let mut details = json!({"playlist":c.summary,"options":options,"filters":[],"crate":c.info,"song_ids":song_ids,"total":total});
                if local && audience.is_none() {
                    details["source_folders"] = json!(c.folders);
                    details["generated_at"] = json!(c.snapshot.as_ref().map(|s| s.generated_at));
                    details["generation_pending"] = json!(c.pending);
                }
                if audience.is_none()
                    && (id.starts_with("crate:source-") || id.starts_with("crate:copy-"))
                {
                    let settings = ctx.settings().get();
                    if let Some(rows) = settings["source_lists"][&id]["rows"].as_array() {
                        details["wanted"]=json!(rows.iter().enumerate().filter(|(_,r)|r["id"].is_null()).map(|(i,r)|json!({"position":i,"label":r["label"],"seconds":r["seconds"]})).collect::<Vec<_>>());
                    }
                }
                return Ok(details);
            }
            if c.summary.kind == "playlist" {
                if songs.is_empty() {
                    return Err(missing());
                }
                let shuffle = parse::<Play>(p.clone())?.shuffle.unwrap_or(options.shuffle);
                ask(ctx,"player","set_queue",mood_queue(json!({"ids":songs,"start":0,"list_id":id,"smart":false,"shuffle":shuffle,"repeat":options.repeat}), &p["mood_skips"])).await?;
                ask(ctx, "player", "play", json!({"queue_index":0})).await?;
                return Ok(json!(Members { song_ids: songs }));
            }
            let mut queue = Vec::new();
            for pass in 0..c.info.play_limit {
                queue.extend(
                    songs
                        .iter()
                        .filter(|id| c.info.played.get(*id).copied().unwrap_or_default() <= pass)
                        .cloned(),
                );
            }
            if queue.is_empty() {
                return Err(bad());
            }
            let shuffle = parse::<Play>(p.clone())?.shuffle.unwrap_or(options.shuffle);
            ask(ctx,"player","set_queue",mood_queue(json!({"ids":queue,"start":0,"list_id":id,"smart":false,"shuffle":shuffle,"repeat":"off"}), &p["mood_skips"])).await?;
            ask(ctx, "player", "play", json!({"queue_index":0})).await?;
            return Ok(json!(Members { song_ids: queue }));
        }
        "create_crate" => {}
        "crate_add_folder" => {
            let path = snapshot::folder_input(&p, &roots)?;
            if c.folders.len() >= 64 || c.folders.contains(&path) {
                return Err(bad());
            }
            c.folders.push(path);
        }
        "crate_remove_folder" => {
            let path: PathBuf = parse(p["folder"].clone())?;
            let i = c
                .folders
                .iter()
                .position(|s| *s == path)
                .ok_or_else(missing)?;
            c.folders.remove(i);
        }
        "crate_generate" => {
            let before = ctx.settings().get()["crates"].take();
            let frozen = Snapshot::generate(ctx, &roots, c).await?;
            let songs = frozen.ids(ctx, None).await?;
            if ctx.settings().get()["crates"] != before {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "The sources changed. Try again.",
                ));
            }
            c.info.total = songs.len();
            c.info.remaining = songs
                .iter()
                .filter(|s| c.info.played.get(*s).copied().unwrap_or_default() < c.info.play_limit)
                .count();
            generated =
                Some(json!({"id":id,"generated_at":frozen.generated_at,"total":songs.len()}));
            c.snapshot = Some(frozen);
            c.pending = false;
        }
        "add" | "replace_song" => {
            let (range, ids) = insertion(method, p, entries.len())?;
            if method == "replace_song" && !matches!(entries[range.start], Entry::Song { .. }) {
                return Err(bad());
            }
            for id in &ids {
                if id.is_empty() || id.len() > 512 {
                    return Err(bad());
                }
                if id.starts_with("server:") {
                    Member::server(id.clone())?;
                }
            }
            if let Some(rows) = &mut receipt {
                let start = position(rows, range.start);
                let end = start + range.len();
                if end > rows.len() {
                    return Err(failed());
                }
                rows.splice(start..end, ids.iter().map(|id| json!({"id":id})));
            }
            entries.splice(range, ids.into_iter().map(|id| Entry::Song { id }));
        }
        "crate_add_playlist" => {
            let a: CrateAddPlaylist = parse(p)?;
            if !a.playlist_id.starts_with("crate:") {
                resolve(&roots, &a.playlist_id)?;
            }
            let pos = a.position.unwrap_or(entries.len());
            if pos > entries.len() {
                return Err(bad());
            }
            if let Some(rows) = &mut receipt {
                rows.insert(position(rows, pos), json!({"id":a.playlist_id}));
            }
            entries.insert(pos, Entry::Playlist { id: a.playlist_id });
        }
        "rename" => c.summary.name = name(parse::<Rename>(p)?.name)?,
        "remove" => {
            let mut positions = parse::<Remove>(p)?.positions;
            positions.sort_unstable();
            positions.dedup();
            for i in positions.into_iter().rev() {
                if i >= entries.len() {
                    return Err(bad());
                }
                if let Some(rows) = &mut receipt {
                    let at = position(rows, i);
                    if at == rows.len() {
                        return Err(failed());
                    }
                    rows.remove(at);
                }
                entries.remove(i);
            }
        }
        "move" => {
            let Move { from, to, .. } = parse(p)?;
            if from >= entries.len() || to >= entries.len() {
                return Err(bad());
            }
            if let Some(rows) = &mut receipt {
                let start = position(rows, from);
                let end = position(rows, to);
                if start == rows.len() || end == rows.len() {
                    return Err(failed());
                }
                let slot = rows.remove(start);
                rows.insert(end, slot);
            }
            let item = entries.remove(from);
            entries.insert(to, item);
        }
        "crate_reset" => {
            c.info.played.clear();
            c.info.last_reset = Some(now());
        }
        "crate_settings" => {
            let a: CrateSettings = parse(p)?;
            if let Some(limit) = a.play_limit {
                if !(1..=99).contains(&limit) {
                    return Err(bad());
                }
                c.info.play_limit = limit;
            }
            if let Some(reset) = a.auto_reset {
                c.info.auto_reset = reset;
            }
        }
        "delete" => {
            all.remove(&id);
        }
        _ => return Err(bad()),
    }
    let mut settings = ctx.settings().get();
    if id.starts_with("crate:copy-") && settings["source_lists"][&id].is_object() {
        if let Some(rows) = receipt {
            settings["source_lists"][&id]["rows"] = json!(rows);
        }
        if method == "rename" {
            settings["source_lists"][&id]["title"] = json!(all[&id].summary.name);
        } else if method == "delete"
            && let Some(lists) = settings["source_lists"].as_object_mut()
        {
            lists.remove(&id);
        }
    }
    settings["crates"] = json!(all);
    ctx.settings().set(settings)?;
    ctx.announce("playlists.changed", Changed { id: id.clone() });
    if let Some(summary) = generated {
        Ok(summary)
    } else if create {
        Ok(json!(all[&id].summary))
    } else {
        Ok(json!(Saved { id }))
    }
}
pub(super) fn copy_shared(
    ctx: &Ctx,
    name: String,
    group: bool,
    slots: Vec<Value>,
) -> Result<Value> {
    let id = format!("crate:copy-{}", coordination::token());
    let entries: Vec<_> = slots
        .iter()
        .filter_map(|row| row["id"].as_str())
        .map(|id| Entry::Song { id: id.into() })
        .collect();
    let total = entries.len();
    let missing = slots.len() - total;
    let mut cfg = ctx.settings().get();
    let summary = Summary {
        id: id.clone(),
        name,
        kind: if group { "crate" } else { "playlist" }.into(),
        smart: false,
        folder: String::new(),
    };
    if missing > 0 {
        cfg["source_lists"][&id] = json!({"title":summary.name,"rows":slots});
    }
    cfg["crates"][&id] = json!({"summary":summary,"info":CrateInfo{entries,played:Default::default(),play_limit:1,auto_reset:AutoReset::Off,last_reset:None,total,remaining:total}});
    ctx.settings().set(cfg)?;
    ctx.announce("playlists.changed", Changed { id });
    let mut result = json!(summary);
    result["available"] = json!(total);
    result["missing"] = json!(missing);
    Ok(result)
}
