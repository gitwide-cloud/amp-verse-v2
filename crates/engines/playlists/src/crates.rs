//! Crate membership is local. Expand source playlists through the same
//! audience checks as ordinary list playback, never through a saved snapshot.
use super::*;
use std::collections::{BTreeMap, HashSet};

#[derive(serde::Deserialize, Serialize)]
struct Crate {
    summary: Summary,
    info: CrateInfo,
}

fn load(ctx: &Ctx) -> Result<BTreeMap<String, Crate>> {
    let value = ctx.settings().get()["crates"].take();
    if value.is_null() {
        Ok(BTreeMap::new())
    } else {
        parse(value)
    }
}
pub(super) fn station_entries(ctx: &Ctx, id: &str) -> Result<Vec<Entry>> {
    Ok(load(ctx)?.remove(id).ok_or_else(missing)?.info.entries)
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
    all.insert(id.clone(), Crate { summary, info });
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
    for entry in std::mem::take(&mut c.info.entries) {
        match &entry {
            Entry::Song { id } => songs.push(id.clone()),
            Entry::Playlist { id } => {
                let result = indexed(
                    ctx,
                    roots.to_vec(),
                    "get".into(),
                    json!({"id":id}),
                    audience,
                )
                .await;
                let mut data = match result {
                    Ok(v) => v,
                    Err(e) if e.code == ErrorCode::NotFound => continue,
                    Err(e) => return Err(e),
                };
                songs.extend(parse::<Vec<String>>(data["song_ids"].take())?);
            }
        }
        entries.push(entry);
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
            && let Ok(links) =
                ask(ctx, "library", "source_matches", json!({"relink":rows})).await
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
    let c = all.get_mut(&id).ok_or_else(missing)?;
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
                if audience.is_none() && id.starts_with("crate:source-") {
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
                let shuffle = parse::<Play>(p)?.shuffle.unwrap_or(options.shuffle);
                ask(ctx,"player","set_queue",json!({"ids":songs,"start":0,"list_id":id,"smart":false,"shuffle":shuffle,"repeat":options.repeat})).await?;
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
            let shuffle = parse::<Play>(p)?.shuffle.unwrap_or(options.shuffle);
            ask(ctx,"player","set_queue",json!({"ids":queue,"start":0,"list_id":id,"smart":false,"shuffle":shuffle,"repeat":"off"})).await?;
            ask(ctx, "player", "play", json!({"queue_index":0})).await?;
            return Ok(json!(Members { song_ids: queue }));
        }
        "create_crate" => {}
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
            entries.splice(range, ids.into_iter().map(|id| Entry::Song { id }));
        }
        "crate_add_playlist" => {
            let a: CrateAddPlaylist = parse(p)?;
            if a.playlist_id.starts_with("crate:") {
                return Err(ApiError::new(
                    ErrorCode::BadParams,
                    "A crate can't hold another crate.",
                ));
            }
            resolve(&roots, &a.playlist_id)?;
            let pos = a.position.unwrap_or(entries.len());
            if pos > entries.len() {
                return Err(bad());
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
                entries.remove(i);
            }
        }
        "move" => {
            let Move { from, to, .. } = parse(p)?;
            if from >= entries.len() || to >= entries.len() {
                return Err(bad());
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
    settings["crates"] = json!(all);
    ctx.settings().set(settings)?;
    ctx.announce("playlists.changed", Changed { id: id.clone() });
    if create {
        Ok(json!(all[&id].summary))
    } else {
        Ok(json!(Saved { id }))
    }
}
pub(super) fn copy_shared(
    ctx: &Ctx,
    name: String,
    group: bool,
    songs: Vec<String>,
) -> Result<Value> {
    let id = format!("crate:copy-{}", coordination::token());
    let total = songs.len();
    let mut cfg = ctx.settings().get();
    let summary = Summary {
        id: id.clone(),
        name,
        kind: if group { "crate" } else { "playlist" }.into(),
        smart: false,
        folder: String::new(),
    };
    let entries = songs.into_iter().map(|id| Entry::Song { id }).collect();
    cfg["crates"][&id] = json!({"summary":summary,"info":CrateInfo{entries,played:Default::default(),play_limit:1,auto_reset:AutoReset::Off,last_reset:None,total,remaining:total}});
    ctx.settings().set(cfg)?;
    ctx.announce("playlists.changed", Changed { id });
    Ok(json!(summary))
}
