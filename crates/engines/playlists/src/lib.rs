mod backup;
mod circle;
mod crates;
mod dj_import;
mod exchange;
mod people;
mod source;
mod station;
mod store;
pub mod wire;
use amp_engine_sdk::*;
use amp_library_data::{
    self as data, Playlist, coordination,
    playlist_learning::{Event, Learning},
    show::{self, Settings, SmartPlaylist},
};
use amp_search::{Doc, Matcher};
use async_trait::async_trait;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use store::Member;
use wire::*;

#[derive(Default, Clone)]
pub struct Playlists {
    locations: std::sync::Arc<std::sync::Mutex<HashMap<PathBuf, PathBuf>>>,
}
#[derive(Clone)]
struct Folder {
    paired_only: bool,
    music: PathBuf,
    storage: PathBuf,
}
impl std::ops::Deref for Folder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.music
    }
}
fn writable(root: &Path) -> bool {
    if cfg!(target_os = "android")
        || (cfg!(unix) && root.metadata().is_ok_and(|m| m.permissions().readonly()))
    {
        return false;
    }
    let Ok(dir) = store::directory(root) else {
        return false;
    };
    let probe = dir
        .ancestors()
        .take(3)
        .find(|d| d.is_dir())
        .unwrap_or(root)
        .join(format!(".amp-test-{}", coordination::token()));
    if std::fs::File::create_new(&probe).is_err() {
        return false;
    }
    std::fs::remove_file(probe).is_ok()
}
impl Playlists {
    fn folders(&self, ctx: &Ctx, roots: Vec<PathBuf>) -> Result<Vec<Folder>> {
        let mut cache = self.locations.lock().map_err(|_| failed())?;
        let mut folders = Vec::new();
        for music in roots {
            let storage = cache.entry(music.clone()).or_insert_with(|| {
                let local = ctx.data_dir().join(data::song_registry::legacy_id(&music.to_string_lossy()));
                // Keep private lists visible across restarts if a share later becomes writable.
                if !local.is_dir() && writable(&music) {
                    return music.clone();
                }
                if !cfg!(target_os = "android") {
                    let folder = music.file_name().unwrap_or_default().to_string_lossy();
                    let message = format!("Playlists for {folder} are kept in AMP Verse's own storage because the folder is read-only.");
                    ctx.announce("playlists.notice", json!({"folder": folder, "message": message}));
                }
                local
            }).clone();
            folders.push(Folder {
                music,
                storage,
                paired_only: false,
            });
        }
        // A phone with only paired music has no writable music root.
        let private = ctx.data_dir().join("paired-playlists");
        if folders.is_empty() || private.is_dir() {
            std::fs::create_dir_all(&private).map_err(save_error)?;
            folders.push(Folder {
                music: private.clone(),
                storage: private,
                paired_only: true,
            });
        }
        Ok(folders)
    }
}
impl Folder {
    fn prepare(&self) -> Result<()> {
        if self.storage != self.music {
            std::fs::create_dir_all(&self.storage).map_err(save_error)?;
        }
        Ok(())
    }
}
fn save_error(e: std::io::Error) -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        format!("Couldn't save the playlist: {}.", e.kind()),
    )
}
type Result<T> = std::result::Result<T, ApiError>;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the playlist parameters.")
}
fn missing() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "Playlist, folder or track not found.")
}
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "The playlist operation failed. Check the library and app storage.",
    )
}
fn parse<T: DeserializeOwned>(p: Value) -> Result<T> {
    serde_json::from_value(p).map_err(|_| bad())
}
fn name(s: String) -> Result<String> {
    let n = s.trim();
    if n.is_empty() || n.len() > 256 || n.chars().any(char::is_control) {
        return Err(bad());
    }
    Ok(n.into())
}
fn empty(name: String) -> Playlist {
    Playlist {
        version: 1,
        name,
        tracks: vec![],
        song_references: vec![],
        sync: None,
        companion_available: false,
    }
}
fn settings(root: &Folder) -> Result<Settings> {
    Settings::load(&root.storage).map_err(|_| failed())
}
fn rule(name: String, filters: Vec<Filter>) -> Result<SmartPlaylist> {
    if filters.len() > 64 || filters.iter().any(|f| f.validate().is_err()) {
        return Err(bad());
    }
    parse(json!({"id":coordination::token(),"name":name,"style":"steady","filters":filters}))
}
fn scan(root: &Path) -> Result<data::Library> {
    data::scan(root).map_err(|_| failed())
}
fn track_id(root: &Path, t: &data::Track) -> Result<String> {
    let (owner, rel) = data::music_sources::owner(root, &t.path).map_err(|_| missing())?;
    Ok(data::song_registry::registered_id(&t.preparation)
        .map(str::to_owned)
        .or_else(|| {
            t.preparation
                .extensions
                .get("genius_song_id")?
                .as_str()
                .filter(|s| {
                    s.strip_prefix("song_")
                        .is_some_and(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit()))
                })
                .map(str::to_owned)
        })
        .unwrap_or_else(|| data::song_registry::legacy_id(&owner.join(rel).to_string_lossy())))
}
fn prefix(root: &Path, smart: bool) -> String {
    format!(
        "{}:{}:",
        data::song_registry::legacy_id(&root.to_string_lossy()),
        if smart { "smart" } else { "list" }
    )
}
fn summary(root: &Path, smart: bool, id: &str, name: String) -> Summary {
    Summary {
        kind: if smart { "smart" } else { "playlist" }.into(),
        id: prefix(root, smart) + id,
        name,
        smart,
        folder: root.to_string_lossy().into_owned(),
    }
}
fn list(roots: &[Folder]) -> Result<Vec<Summary>> {
    let mut all = vec![];
    for root in roots {
        for (id, n) in store::list(root)? {
            all.push(summary(root, false, &id, n))
        }
        for p in settings(root)?.playlists {
            if root.paired_only && p.station.is_none() {
                continue;
            }
            all.push(summary(root, true, &p.id, p.name))
        }
    }
    all.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(all)
}
fn resolve<'a>(roots: &'a [Folder], id: &'a str) -> Result<(&'a Folder, bool, &'a str)> {
    for root in roots {
        for smart in [true, false] {
            if let Some(key) = id.strip_prefix(&prefix(root, smart)) {
                return Ok((root, smart, key));
            }
        }
    }
    Err(missing())
}
#[derive(serde::Deserialize)]
struct Projection {
    lists: Vec<String>,
    songs: Vec<String>,
}
async fn project(
    ctx: &Ctx,
    public_only: bool,
    lists: &[&str],
    songs: &[String],
) -> Result<Projection> {
    parse(
        ask(
            ctx,
            "library",
            "playlist_access",
            json!({"public_only":public_only,"lists":lists,"songs":songs}),
        )
        .await?,
    )
}

async fn indexed(
    ctx: &Ctx,
    roots: Vec<Folder>,
    method: String,
    params: Value,
    audience: Option<bool>,
) -> Result<Value> {
    let page = if audience.is_some() && method == "get" {
        Some(parse::<Get>(params.clone())?)
    } else {
        None
    };
    let play = method == "play";
    let explicit = if play {
        parse::<Play>(params.clone())?.shuffle
    } else {
        None
    };
    let mood_skips = params["mood_skips"].clone();
    let station_roots = roots.clone();
    let (mut playlist, mut filters, query, manual_total) =
        tokio::task::spawn_blocking(move || -> Result<_> {
            let id = params["id"].as_str().ok_or_else(bad)?;
            let (root, smart, key) = resolve(&roots, id)?;
            let (offset, limit) = if play || audience.is_some() {
                (0, usize::MAX)
            } else {
                let page: Get = parse(params.clone())?;
                (page.offset.unwrap_or(0), page.limit.unwrap_or(usize::MAX))
            };
            if smart {
                let rule = settings(root)?
                    .playlists
                    .into_iter()
                    .find(|p| p.id == key)
                    .ok_or_else(missing)?;
                let sort = (key == "demo").then_some("energy_then_bpm");
                let query =
                    json!({"folder":root.music,"rule":rule,"sort":sort,"offset":offset,"limit":limit});
                Ok((
                    summary(root, true, key, rule.name),
                    rule.filters,
                    query,
                    None,
                ))
            } else {
                let (p,entries)=store::members(root,key)?;
                let total=entries.len();
                let mut paths=Vec::new();
                let mut page=Vec::new();
                for entry in entries.into_iter().skip(offset).take(limit) {
                    match entry{
                       Member::Local(path)=>{paths.push(path);page.push(None)}
                       Member::Reference(id)=>page.push(Some(id))
                    }
                }
                Ok((
                    summary(root, false, key, p.name),
                    vec![],
                    json!({"folder":root.music,"paths":paths}),
                    Some((total,page)),
                ))
            }
        })
        .await
        .map_err(|_| failed())??;
    let station = if audience.is_none() {
        query.get("rule").and_then(|r| r.get("station")).cloned()
    } else {
        None
    };
    let (mut song_ids, mut total) = if let Some((total, mut page)) = manual_total {
        if page.iter().any(Option::is_none) {
            let mut data = ask(ctx, "library", "ids_for_paths", query).await?;
            let ids: Vec<Option<String>> = parse(data["ids"].take())?;
            let mut ids = ids.into_iter();
            for entry in page.iter_mut().filter(|v| v.is_none()) {
                *entry = ids.next().ok_or_else(missing)?
            }
        }
        (
            if audience.is_some() {
                page.into_iter().flatten().collect::<Vec<_>>()
            } else {
                page.into_iter()
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(missing)?
            },
            total,
        )
    } else {
        let query = station::query(ctx, station_roots, query, audience).await?;
        let mut data = ask(ctx, "library", "match", query).await?;
        (
            parse(data["song_ids"].take())?,
            parse(data["total"].take())?,
        )
    };
    if let Some(public_only) = audience {
        let visible = project(ctx, public_only, &[&playlist.id], &song_ids).await?;
        if visible.lists.is_empty() {
            return Err(missing());
        }
        song_ids = visible.songs;
        total = song_ids.len();
        if let Some(page) = page {
            song_ids = song_ids
                .into_iter()
                .skip(page.offset.unwrap_or_default())
                .take(page.limit.unwrap_or(usize::MAX))
                .collect();
        }
        playlist.folder.clear();
        filters.clear();
    }
    let options = options(ctx, &playlist.id)?;
    if !play {
        let mut details = json!(Details {
            crate_info: None,
            options,
            playlist,
            filters,
            song_ids,
            total
        });
        if let Some(v) = station {
            details["station"] = v;
        }
        return Ok(details);
    }
    if song_ids.is_empty() {
        if playlist.smart {
            return Err(ApiError::new(
                ErrorCode::NotFound,
                "No songs matched this station. Check its sources and filters.",
            ));
        }
        return Err(bad());
    }
    if station
        .as_ref()
        .is_some_and(|s| s["start"]["type"] == "Shuffle" && !s["radio"].is_object())
        && song_ids.len() > 1
    {
        let offset = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as usize
            % song_ids.len();
        song_ids.rotate_left(offset);
    }
    let shuffle = explicit.unwrap_or(options.shuffle);
    ask(
        ctx,
        "player",
        "set_queue",
        mood_queue(json!({"ids":song_ids,"start":0,"list_id":playlist.id,"smart":playlist.smart,"shuffle":shuffle,"repeat":options.repeat}), &mood_skips),
    )
    .await?;
    ask(ctx, "player", "play", json!({"queue_index":0})).await?;
    Ok(json!(Members { song_ids }))
}
fn insertion(
    method: &str,
    params: Value,
    len: usize,
) -> Result<(std::ops::Range<usize>, Vec<String>)> {
    if method == "replace_song" {
        let ReplaceSong {
            position, song_id, ..
        } = parse(params)?;
        if position >= len {
            return Err(bad());
        }
        return Ok((position..position + 1, vec![song_id]));
    }
    let Add {
        song_ids, position, ..
    } = parse(params)?;
    let pos = position.unwrap_or(len);
    if pos > len {
        return Err(bad());
    }
    Ok((pos..pos, song_ids))
}
async fn indexed_paths(
    ctx: &Ctx,
    method: &str,
    params: &Value,
) -> Result<HashMap<String, PathBuf>> {
    let ids = match method {
        "dislike" => vec![params["song"].as_str().ok_or_else(bad)?.to_owned()],
        "add" => parse::<Add>(params.clone())?.song_ids,
        "replace_song" => vec![parse::<ReplaceSong>(params.clone())?.song_id],
        _ => return Ok(HashMap::new()),
    };
    let local: Vec<_> = ids
        .into_iter()
        .filter(|id| !id.starts_with("server:"))
        .collect();
    let mut paths = HashMap::new();
    for chunk in local.chunks(2000) {
        let rows = ask(ctx, "library", "songs_by_ids", json!({"ids":chunk})).await?;
        for row in rows["songs"].as_array().ok_or_else(failed)? {
            let path = PathBuf::from(row["path"].as_str().ok_or_else(missing)?);
            if !path.is_absolute() {
                return Err(missing());
            }
            paths.insert(row["id"].as_str().ok_or_else(missing)?.to_owned(), path);
        }
    }
    Ok(paths)
}

fn edit(
    root: &Folder,
    key: &str,
    method: &str,
    params: Value,
    paths: &HashMap<String, PathBuf>,
) -> Result<()> {
    let (mut p, mut tracks) = store::members(root, key)?;
    match method {
        "rename" => p.name = name(parse::<Rename>(params)?.name)?,
        "add" | "replace_song" => {
            let (range, song_ids) = insertion(method, params, tracks.len())?;
            let add = song_ids
                .into_iter()
                .map(|id| {
                    if id.starts_with("server:") {
                        Member::server(id)
                    } else {
                        let path = paths.get(&id).ok_or_else(missing)?;
                        if let Ok(rel) = path.strip_prefix(&root.music) {
                            Ok(Member::Local(rel.to_owned()))
                        } else {
                            Member::reference(id)
                        }
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            tracks.splice(range, add);
        }
        "dislike" => {
            let song = params["song"].as_str().ok_or_else(bad)?;
            let before = tracks.len();
            tracks.retain(|entry| match entry {
                Member::Reference(id) => id != song,
                Member::Local(path) => paths.get(song) != Some(&root.music.join(path)),
            });
            if before == tracks.len() {
                return Err(missing());
            }
        }
        "remove" => {
            let Remove { mut positions, .. } = parse(params)?;
            positions.sort_unstable();
            positions.dedup();
            for i in positions.into_iter().rev() {
                if i >= tracks.len() {
                    return Err(bad());
                }
                tracks.remove(i);
            }
        }
        "move" => {
            let Move { from, to, .. } = parse(params)?;
            if from >= tracks.len() || to >= tracks.len() {
                return Err(bad());
            }
            let path = tracks.remove(from);
            tracks.insert(to, path);
        }
        _ => return Err(bad()),
    }
    let mut paired = Vec::new();
    for (at, entry) in tracks.into_iter().enumerate() {
        match entry {
            Member::Local(path) => p.tracks.push(path),
            Member::Reference(id) => paired.push((at, id)),
        }
    }
    store::write_members(root, Some(key), &p, &paired)?;
    Ok(())
}
fn record(root: &Path, id: &str, event: &Event, base: Option<f64>) -> Result<bool> {
    let mut learning = Learning::load(root, id);
    let changed = learning.record(event, base);
    if changed {
        learning.save(root).map_err(|_| failed())?
    }
    Ok(changed)
}
enum Action {
    Reply(Value),
    Changed(String),
    Preview(Value),
}
fn reply(val: impl Serialize) -> Result<Action> {
    Ok(Action::Reply(json!(val)))
}
fn run(
    method: &str,
    params: Value,
    mut roots: Vec<Folder>,
    paths: HashMap<String, PathBuf>,
) -> Result<Action> {
    if let Some(folder) = params.get("folder").and_then(Value::as_str) {
        let path = Path::new(folder).canonicalize().map_err(|_| missing())?;
        roots.retain(|r| r.music == path);
        if roots.is_empty() {
            return Err(missing());
        }
    }
    if method == "list" {
        let rows = list(&roots)?;
        let query = parse::<Option<List>>(params)?.and_then(|args| args.query);
        let Some(query) = query.filter(|q| !q.trim().is_empty()) else {
            return reply(rows);
        };
        let matcher = Matcher::new(&query);
        let mut ranked: Vec<_> = rows
            .into_iter()
            .filter_map(|row| {
                let score = matcher.score(&Doc::title(&row.name))?;
                Some((score, row))
            })
            .collect();
        ranked.sort_by_key(|row| std::cmp::Reverse(row.0));
        return reply(ranked.into_iter().map(|(_, row)| row).collect::<Vec<_>>());
    }
    let root = roots.first().ok_or_else(missing)?;
    if root.paired_only
        && (method == "import"
            || (matches!(method, "create_smart" | "smart_preview") && params["station"].is_null()))
    {
        return Err(missing());
    }
    match method {
        "create" | "import" => {
            let p = if method == "import" {
                let args: Import = parse(params)?;
                exchange::import(root, Path::new(&args.path), &scan(root)?)?
            } else {
                empty(name(parse::<Create>(params)?.name)?)
            };
            root.prepare()?;
            let key = store::save(root, None, &p)?;
            return Ok(Action::Changed(prefix(root, false) + &key));
        }
        "create_smart" => {
            let config = station::validate(&params["station"])?;
            let reuse = params["reuse"] == true && params["station"]["kind"] == "similar";
            let args: CreateSmart = parse(params)?;
            root.prepare()?;
            let mut s = settings(root)?;
            if reuse
                && args.filters.is_empty()
                && let Some(saved) = s
                    .playlists
                    .iter()
                    .find(|p| p.station == config && p.filters.is_empty() && p.name == args.name)
            {
                return Ok(Action::Changed(prefix(root, true) + &saved.id));
            }
            let mut p = rule(name(args.name)?, args.filters)?;
            p.station = config;
            let id = prefix(root, true) + &p.id;
            s.playlists.push(p);
            s.version = s.version.max(s.required_version());
            s.save(&root.storage).map_err(|_| {
                ApiError::new(
                    ErrorCode::Failed,
                    "Couldn't save the station. Check storage space and permissions.",
                )
            })?;
            return Ok(Action::Changed(id));
        }
        "smart_preview" => {
            let config = station::validate(&params["station"])?;
            let args: Preview = parse(params)?;
            let mut preview = rule("Preview".into(), args.filters)?;
            preview.station = config;
            return Ok(Action::Preview(
                json!({"folder":root.music,"rule":preview,"limit":args.limit}),
            ));
        }
        _ => {}
    }
    let id = params["id"].as_str().ok_or_else(bad)?.to_string();
    let (root, smart, key) = resolve(&roots, &id)?;
    match method {
        "export" => {
            let selected = params.get("_selected_station").cloned();
            let args: Export = parse(params)?;
            let p = if smart {
                let r = settings(root)?
                    .playlists
                    .into_iter()
                    .find(|p| p.id == key)
                    .ok_or_else(missing)?;
                let mut p = empty(r.name.clone());
                let lib = scan(root)?;
                if r.station.is_some() {
                    let ids: Vec<String> = parse(selected.ok_or_else(bad)?)?;
                    let paths = lib
                        .tracks
                        .iter()
                        .map(|t| Ok((track_id(root, t)?, t.path.clone())))
                        .collect::<Result<HashMap<_, _>>>()?;
                    p.tracks = ids
                        .iter()
                        .map(|id| {
                            paths.get(id).cloned().ok_or_else(|| {
                                ApiError::new(
                                    ErrorCode::BadParams,
                                    "File export requires all station tracks in this folder.",
                                )
                            })
                        })
                        .collect::<Result<Vec<_>>>()?;
                } else {
                    p.tracks = lib
                        .tracks
                        .into_iter()
                        .filter(|t| show::eligible(&r, t))
                        .map(|t| t.path)
                        .collect();
                }
                p
            } else {
                let (mut p, entries) = store::members(root, key)?;
                for item in entries {
                    let Member::Local(path) = item else {
                        return Err(ApiError::new(
                            ErrorCode::BadParams,
                            "File playlists can only include songs from their own folder.",
                        ));
                    };
                    p.tracks.push(path);
                }
                p
            };
            exchange::export(root, Path::new(&args.path), &args.format, &p)?;
            return reply(Success { ok: true });
        }
        "record_play" => {
            let a: RecordPlay = parse(params)?;
            let lib = scan(root)?;
            if a.minute < 0. || a.energy.is_some_and(|e| !(1.0..=10.0).contains(&e)) {
                return Err(bad());
            }
            let song = lib
                .tracks
                .iter()
                .find(|t| track_id(root, t).is_ok_and(|id| id == a.song))
                .ok_or_else(missing)?;
            let member = if smart {
                settings(root)?
                    .playlists
                    .iter()
                    .any(|p| p.id == key && show::eligible(p, song))
            } else {
                store::load(root, key)?.tracks.contains(&song.path)
            };
            if !member {
                return Err(bad());
            }
            let song = show::song_id(song);
            let event = if a.skipped.unwrap_or(false) {
                Event::Skipped {
                    song,
                    energy: a.energy,
                    minute: a.minute,
                }
            } else {
                Event::PlayedThrough {
                    song,
                    energy: a.energy,
                    minute: a.minute,
                }
            };
            if !record(&root.storage, key, &event, None)? {
                return reply(Saved { id });
            }
        }
        "delete" | "rename" | "update_smart" | "dislike" if smart => {
            // Demo can be the first write to Android's private playlist directory.
            root.prepare()?;
            let mut s = settings(root)?;
            let i = s
                .playlists
                .iter()
                .position(|p| p.id == key)
                .ok_or_else(missing)?;
            if method == "delete" {
                s.playlists.remove(i);
            } else if method == "dislike" {
                let song = params["song"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 512)
                    .ok_or_else(bad)?;
                let station = s.playlists[i].station.as_mut().ok_or_else(bad)?;
                if station["excluded"].is_null() {
                    station["excluded"] = json!([]);
                }
                let excluded = station["excluded"].as_array_mut().ok_or_else(bad)?;
                if !excluded.iter().any(|id| id == song) {
                    excluded.push(json!(song));
                }
                station::validate(station)?;
            } else if method == "update_smart" {
                let config = station::validate(&params["station"])?;
                let args: CreateSmart = parse(params)?;
                let edited = rule(name(args.name)?, args.filters)?;
                let old = &mut s.playlists[i];
                old.name = edited.name;
                old.filters = edited.filters;
                if let Some(mut config) = config {
                    if config.get("radio").is_none()
                        && let Some(r) = old.station.as_ref().and_then(|s| s.get("radio"))
                    {
                        config["radio"] = r.clone();
                    }
                    if let Some(ids) = old.station.as_ref().and_then(|s| s.get("excluded")) {
                        config["excluded"] = ids.clone();
                    }
                    old.station = station::validate(&config)?;
                }
                s.version = s.version.max(s.required_version());
            } else {
                s.playlists[i].name = name(parse::<Rename>(params)?.name)?
            }
            s.save(&root.storage).map_err(|_| {
                ApiError::new(
                    ErrorCode::Failed,
                    "Couldn't save the station. Check storage space and permissions.",
                )
            })?;
        }
        "delete" => store::delete(root, key)?,
        _ if smart => return Err(bad()),
        _ => edit(root, key, method, params, &paths)?,
    }
    Ok(Action::Changed(id))
}
fn mood_queue(mut queue: Value, skips: &Value) -> Value {
    if skips.as_array().is_some_and(|v| !v.is_empty()) {
        queue["mood_skips"] = skips.clone();
    }
    queue
}

async fn ask(ctx: &Ctx, engine: &str, method: &str, params: Value) -> Result<Value> {
    match ctx.ask(engine, method, params).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
fn options(ctx: &Ctx, id: &str) -> Result<Options> {
    let value = ctx.settings().get()["options"][id].take();
    if value.is_null() {
        Ok(Options::default())
    } else {
        parse(value)
    }
}
async fn set_options(engine: Playlists, ctx: &Ctx, req: Request) -> Result<Value> {
    let from_player = matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="player");
    if !from_player && !matches!(req.origin, Origin::LocalUi) {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only Player may save playback options.",
        ));
    }
    let SetOptions {
        id,
        energy_style,
        shuffle,
        repeat,
    } = parse(req.params)?;
    if let Some(style) = energy_style.as_deref() {
        static VIBES: std::sync::LazyLock<Vec<Value>> = std::sync::LazyLock::new(|| {
            serde_json::from_str(include_str!("../../../../ui/app/src/lib/vibes.json"))
                .expect("invalid DJ vibe catalogue")
        });
        if from_player || !VIBES.iter().any(|v| v["id"] == style) {
            return Err(bad());
        }
    }
    if shuffle.is_none() && repeat.is_none() && energy_style.is_none() {
        return Err(bad());
    }
    if id.starts_with("crate:") {
        if !crates::summaries(ctx, &json!({}))?
            .iter()
            .any(|c| c["id"] == id)
        {
            return Err(missing());
        }
    } else if !from_player {
        let context = ctx.clone();
        let roots: Vec<PathBuf> =
            parse(ask(ctx, "library", "folders", json!({"canonical":true})).await?)?;
        let smart = tokio::task::spawn_blocking({
            let id = id.clone();
            move || {
                let roots = engine.folders(&context, roots)?;
                list(&roots)?
                    .into_iter()
                    .find(|p| p.id == id)
                    .map(|p| p.smart)
                    .ok_or_else(missing)
            }
        })
        .await
        .map_err(|_| failed())??;
        if smart && repeat == Some(Repeat::All) {
            return Err(bad());
        }
    }
    let mut saved = options(ctx, &id)?;
    if energy_style.is_some() {
        saved.energy_style = energy_style;
    }
    if let Some(on) = shuffle {
        saved.shuffle = on
    }
    if let Some(mode) = repeat {
        saved.repeat = mode
    }
    let mut settings = ctx.settings().get();
    settings["options"][&id] = json!(saved);
    ctx.settings().set(settings)?;
    ctx.announce("playlists.changed", Changed { id: id.clone() });
    if !from_player {
        if let Some(on) = shuffle {
            ask(ctx, "player", "set_shuffle", json!({"id":id,"on":on})).await?;
        }
        if let Some(mode) = repeat {
            ask(ctx, "player", "set_repeat", json!({"id":id,"mode":mode})).await?;
        }
    }
    Ok(json!(saved))
}
async fn dispatch(engine: Playlists, mut req: Request, ctx: &Ctx) -> Result<Value> {
    let scope = req.method == "get" && req.params.get("dj_scope").is_some() && {
        let requested = req
            .params
            .as_object_mut()
            .ok_or_else(bad)?
            .remove("dj_scope");
        requested == Some(Value::Bool(true))
            && (matches!(req.origin, Origin::LocalUi)
                || matches!(&req.origin, Origin::Engine{engine} if engine.as_str()=="dj.ai")
                || matches!(&req.origin, Origin::Addon{id} if id.as_str()=="dj"))
    };
    // Recheck the owner of a live DJ session without loading the entire playlist.
    if scope && req.params["scope_only"] == true {
        let owner = ask(ctx, "server", "dj_scope", json!({})).await?;
        return Ok(json!({"dj_scope":owner}));
    }
    let count = if req.method == "get"
        && matches!(req.origin, Origin::LocalUi)
        && let Some(n) = req
            .params
            .as_object_mut()
            .and_then(|p| p.remove("with_songs"))
    {
        Some(n.as_u64().filter(|&n| n <= 2000).ok_or_else(bad)? as usize)
    } else {
        None
    };
    let mut result = if scope && !req.params["as_profile"].is_null() {
        if req.params["profile_edit"] != true && count.is_none() {
            let key = json!({"owner":req.params["as_profile"],"id":req.params["id"]});
            match ask(ctx, "server", "dj_sources", key).await {
                Ok(snapshot) if snapshot.is_object() => return Ok(snapshot),
                Err(e)
                    if !matches!(e.code, ErrorCode::NotInstalled | ErrorCode::NotImplemented) =>
                {
                    return Err(e);
                }
                _ => {}
            }
        }
        people::use_shared(ctx, &req).await?
    } else {
        dispatch_inner(engine, req, ctx).await?
    };
    if scope && let Ok(owner) = ask(ctx, "server", "dj_scope", json!({})).await {
        result["dj_scope"] = owner;
    }
    if let Some(n) = count {
        let ids = result["song_ids"].as_array().ok_or_else(failed)?;
        let ids = &ids[..ids.len().min(n)];
        result["songs"] =
            ask(ctx, "library", "songs_by_ids", json!({"ids":ids})).await?["songs"].take();
    }
    Ok(result)
}

async fn dispatch_inner(engine: Playlists, mut req: Request, ctx: &Ctx) -> Result<Value> {
    if req.method == "dislike"
        && (!matches!(req.origin, Origin::LocalUi)
            || req.params["profile_edit"] == true
            || !req.params["as_profile"].is_null())
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only your own lists can be edited here.",
        ));
    }
    if matches!(req.origin, Origin::LocalUi)
        && req.params["profile_edit"] == true
        && matches!(
            req.method.as_str(),
            "get" | "rename" | "remove" | "move" | "add" | "replace_song"
        )
    {
        return people::use_shared(ctx, &req).await;
    }
    if req.method == "copy" || (req.method == "play" && !req.params["as_profile"].is_null()) {
        return people::use_shared(ctx, &req).await;
    }
    if let Some(owner) = req.params.get("as_profile").filter(|v| !v.is_null()) {
        if !matches!(req.origin, Origin::LocalUi) || req.method != "list" {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "You can only browse another profile's lists.",
            ));
        }
        let mut items = ask(ctx, "icq", "share_items", json!({"from_profile":owner})).await?;
        items
            .as_array_mut()
            .ok_or_else(failed)?
            .retain(|row| matches!(row["kind"].as_str(), Some("playlist" | "crate")));
        return Ok(items);
    }
    if matches!(req.method.as_str(), "preview_source" | "import_source") {
        return source::handle(ctx, &req).await;
    }
    if matches!(req.method.as_str(), "list" | "get" | "play")
        && matches!(req.origin, Origin::LocalUi)
    {
        source::link_indexed(ctx).await;
    }
    // Imported lists with only song entries have no folder-backed lists to expand.
    if matches!(req.method.as_str(), "get" | "play")
        && (matches!(req.origin, Origin::LocalUi)
            || matches!(&req.origin, Origin::Engine { engine } if engine.as_str() == "dj.ai"))
        && let Some(id) = req.params["id"]
            .as_str()
            .filter(|id| id.starts_with("crate:source-"))
        && ctx.settings().get()["crates"][id]["info"]["entries"]
            .as_array()
            .is_some_and(|entries| entries.iter().all(|e| e["type"] == "Song"))
    {
        return crates::dispatch(ctx, vec![], req, None).await;
    }
    if req.method == "source_arrived" && matches!(req.origin, Origin::LocalUi) {
        return source::source_arrived(ctx, req.params);
    }
    if req.method == "source_wanted"
        && matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library")
    {
        return source::wanted(ctx);
    }
    if matches!(req.method.as_str(), "dj_plan_list" | "dj_apply_list") {
        let context = ctx.clone();
        return tokio::task::spawn_blocking(move || dj_import::dispatch(&engine, &context, req))
            .await
            .map_err(|_| failed())?;
    }
    if req.method == "backup_snapshot"
        && !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server")
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only Server can request a playlist backup.",
        ));
    }
    if req.method == "receive_partner" {
        if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
            return Err(bad());
        }
        return crates::receive(ctx, req.params);
    }
    if req.method == "share_to_circle" {
        if !matches!(req.origin, Origin::LocalUi) {
            return Err(bad());
        }
        return ask(
            ctx,
            "circles",
            "share_playlist",
            json!({"id":req.params["circle"],"playlist":req.params["playlist"]}),
        )
        .await;
    }
    if req.method == "receive_circle"
        || req.params["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("circle:"))
    {
        return circle::dispatch(ctx, req).await;
    }
    if req.method == "set_options" {
        return set_options(engine, ctx, req).await;
    }
    let roots: Vec<PathBuf> =
        parse(ask(ctx, "library", "folders", json!({"canonical":true})).await?)?;
    let context = ctx.clone();
    let roots = tokio::task::spawn_blocking(move || engine.folders(&context, roots))
        .await
        .map_err(|_| failed())??;
    if req.method == "backup_snapshot" {
        return backup::snapshot(ctx, roots, req.params["source"].as_str()).await;
    }
    let audience = match &req.origin {
        Origin::Addon { id }
            if req.method == "list" || matches!(id.as_str(), "remote" | "discord") =>
        {
            Some(true)
        }
        Origin::Engine { engine } if engine.as_str() == "server" => {
            Some(req.params["partner_public"] == true)
        }
        Origin::Engine { engine }
            if matches!(engine.as_str(), "remote" | "discord" | "circles") =>
        {
            Some(true)
        }
        _ => None,
    };
    if req.method == "create_crate"
        || req.params["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("crate:"))
    {
        return crates::dispatch(ctx, roots, req, audience).await;
    }
    let listing = req.method == "list";
    let extra = if listing {
        let mut lists = crates::summaries(ctx, &req.params)?;
        if matches!(req.origin, Origin::LocalUi) {
            lists.extend(circle::summaries(ctx, &req.params)?);
        }
        lists
    } else {
        vec![]
    };
    if matches!(req.method.as_str(), "get" | "play") {
        return indexed(ctx, roots, req.method, req.params, audience).await;
    }
    if req.method == "export"
        && let Some(id) = req.params["id"].as_str()
        && resolve(&roots, id)?.1
    {
        let mut current = indexed(ctx, roots.clone(), "get".into(), json!({"id":id}), None).await?;
        req.params["_selected_station"] = current["song_ids"].take();
    }
    let station_roots = roots.clone();
    let paths = if req.method == "dislike"
        && resolve(&roots, req.params["id"].as_str().ok_or_else(bad)?)?.1
    {
        HashMap::new()
    } else {
        indexed_paths(ctx, &req.method, &req.params).await?
    };
    let action = tokio::task::spawn_blocking(move || run(&req.method, req.params, roots, paths))
        .await
        .map_err(|_| failed())??;
    let action = match action {
        Action::Reply(mut v) if listing => {
            v.as_array_mut().ok_or_else(failed)?.extend(extra);
            Action::Reply(v)
        }
        other => other,
    };
    match action {
        Action::Reply(v) if listing && audience.is_some() => {
            let mut lists: Vec<Summary> = parse(v)?;
            let ids: Vec<_> = lists.iter().map(|l| l.id.as_str()).collect();
            let allowed = project(ctx, audience.unwrap_or(true), &ids, &[])
                .await?
                .lists
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            lists.retain_mut(|l| {
                l.folder.clear();
                allowed.contains(&l.id)
            });
            Ok(json!(lists))
        }
        Action::Reply(v) => Ok(v),
        Action::Changed(id) => {
            ctx.announce("playlists.changed", Changed { id: id.clone() });
            Ok(json!(Saved { id }))
        }
        Action::Preview(query) => {
            ask(
                ctx,
                "library",
                "match",
                station::query(ctx, station_roots, query, audience).await?,
            )
            .await
        }
    }
}
#[async_trait]
impl Engine for Playlists {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "playlists".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "list",
                "get",
                "create",
                "rename",
                "delete",
                "add",
                "replace_song",
                "dislike",
                "remove",
                "move",
                "create_smart",
                "update_smart",
                "create_crate",
                "preview_source","import_source","source_arrived","source_wanted",

                "backup_snapshot",
                "copy",
                "receive_partner",
"dj_plan_list","dj_apply_list",
                "crate_add_playlist",
                "crate_add_folder",
                "crate_remove_folder",
                "crate_generate",
                "crate_reset",
                "crate_settings",
                "smart_preview",
                "import",
                "export",
                "play",
                "record_play","set_options","share_to_circle","receive_circle",
            ]
            .into_iter()
            .map(|name| {
                let mut spec = MethodSpec::local(name);

                if name == "list" {
                    spec.allowed.push(OriginKind::Addon);
                    spec.permission=Some("playlists.read".into());
                    spec.addon_doc=Some(AddonDoc{
                        params:json!({"type":"object","additionalProperties":false}),
                        reply:json!({"type":"array","items":{"type":"object","required":["id","name"]}}),
                        params_example:json!({}),
                        reply_example:json!([{"id":"example","name":"Public playlist"}]),
                    });
                }
                if name=="source_wanted"{spec.allowed=vec![OriginKind::Engine];}
                if matches!(name,"preview_source"|"import_source"){
                    spec.allowed=vec![OriginKind::Addon,OriginKind::Engine];
                    spec.permission=Some(if name=="preview_source"{"library.read"}else{"playlists.write"}.into());
                    spec.addon_doc=Some(AddonDoc{
                        params:json!({"type":"object","required":["body"],"properties":{"body":{"type":"string"}}}),
                        reply:json!({}),
                        params_example:json!({"body":"#EXTM3U"}),
                        reply_example:json!({}),
                    });
                }

                if matches!(name,"receive_partner"|"dj_plan_list"|"dj_apply_list"|"backup_snapshot"){ spec.allowed=vec![OriginKind::Engine]; }
                if name == "get" {
                    spec.allowed.push(OriginKind::Addon);
                    spec.permission=Some("playlists.read".into());
                    spec.addon_doc=Some(AddonDoc{
                        params:json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}}),
                        reply:json!({"type":"object"}),
                        params_example:json!({"id":"example"}),
                        reply_example:json!({"id":"example","song_ids":[]}),
                    });
                }
                if name == "play" {
                    spec.allowed.push(OriginKind::Companion)
                }
                if matches!(name, "get" | "list" | "play" | "record_play"|"set_options") {
                    spec.allowed.push(OriginKind::Engine)
                }
                if name=="receive_circle"{spec.allowed=vec![OriginKind::Engine];}
                spec.timeout_ms = 120000;
                spec
            })
            .collect(),
            topics: vec!["playlists.changed".into(),"playlists.notice".into()],
            module: Some("library".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec!["library".parse().unwrap(), "player".parse().unwrap()],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<()> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match dispatch(self.clone(), req, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    fn read_task(
        &self,
        req: &Request,
        ctx: &Ctx,
    ) -> Option<std::pin::Pin<Box<dyn std::future::Future<Output = Outcome> + Send>>> {
        if !matches!(req.method.as_str(), "get" | "share_to_circle") {
            return None;
        }
        let (req, ctx) = (req.clone(), ctx.clone());
        let mut engine = self.clone();
        Some(Box::pin(async move { engine.handle(req, &ctx).await }))
    }
    async fn stop(&mut self) {}
}
#[cfg(test)]
mod tests;
