mod exchange;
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
use wire::*;

#[derive(Default)]
pub struct Playlists {}
type Result<T> = std::result::Result<T, ApiError>;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the playlist parameters.")
}
fn missing() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "Playlist, folder or track not found.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "Could not access playlist data.")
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
fn settings(root: &Path) -> Result<Settings> {
    Settings::load(root).map_err(|_| failed())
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
        .unwrap_or_else(|| data::song_registry::legacy_id(&owner.join(rel).to_string_lossy())))
}
fn members(
    root: &Path,
    rule: &SmartPlaylist,
    lib: &data::Library,
    limit: usize,
) -> Result<Members> {
    let song_ids = lib
        .tracks
        .iter()
        .filter(|t| show::eligible(rule, t))
        .take(limit)
        .map(|t| track_id(root, t))
        .collect::<Result<_>>()?;
    Ok(Members { song_ids })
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
        id: prefix(root, smart) + id,
        name,
        smart,
        folder: root.to_string_lossy().into_owned(),
    }
}
fn list(roots: &[PathBuf]) -> Result<Vec<Summary>> {
    let mut all = vec![];
    for root in roots {
        for (id, n) in store::list(root)? {
            all.push(summary(root, false, &id, n))
        }
        for p in settings(root)?.playlists {
            all.push(summary(root, true, &p.id, p.name))
        }
    }
    all.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(all)
}
fn resolve<'a>(roots: &'a [PathBuf], id: &'a str) -> Result<(&'a Path, bool, &'a str)> {
    for root in roots {
        for smart in [true, false] {
            if let Some(key) = id.strip_prefix(&prefix(root, smart)) {
                return Ok((root, smart, key));
            }
        }
    }
    Err(missing())
}
fn detail(root: &Path, smart: bool, key: &str, lib: &data::Library) -> Result<Details> {
    if smart {
        let p = settings(root)?
            .playlists
            .into_iter()
            .find(|p| p.id == key)
            .ok_or_else(missing)?;
        let m = members(root, &p, lib, usize::MAX)?;
        return Ok(Details {
            playlist: summary(root, true, key, p.name),
            song_ids: m.song_ids,
            filters: p.filters,
        });
    }
    let p = store::load(root, key)?;

    let by_path: HashMap<_, _> = lib.tracks.iter().map(|t| (&t.path, t)).collect();
    let song_ids = p
        .tracks
        .iter()
        .map(|path| track_id(root, by_path.get(path).ok_or_else(missing)?))
        .collect::<Result<_>>()?;
    Ok(Details {
        playlist: summary(root, false, key, p.name),
        song_ids,
        filters: vec![],
    })
}
fn edit(root: &Path, key: &str, method: &str, params: Value) -> Result<()> {
    let mut p = store::load(root, key)?;
    let tracks = &mut p.tracks;
    match method {
        "rename" => p.name = name(parse::<Rename>(params)?.name)?,
        "add" => {
            let Add {
                song_ids, position, ..
            } = parse(params)?;
            let pos = position.unwrap_or(tracks.len());
            if pos > tracks.len() {
                return Err(bad());
            }
            let mut paths = HashMap::new();
            for t in scan(root)?.tracks {
                paths.insert(track_id(root, &t)?, t.path);
            }
            let add = song_ids
                .iter()
                .map(|id| paths.get(id).cloned().ok_or_else(missing))
                .collect::<Result<Vec<_>>>()?;
            tracks.splice(pos..pos, add);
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
    store::save(root, Some(key), &p)?;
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
    Play(Vec<String>),
}
fn reply(val: impl Serialize) -> Result<Action> {
    Ok(Action::Reply(json!(val)))
}
fn run(method: &str, params: Value, mut roots: Vec<PathBuf>) -> Result<Action> {
    if let Some(folder) = params.get("folder").and_then(Value::as_str) {
        let path = Path::new(folder).canonicalize().map_err(|_| missing())?;
        roots.retain(|r| r == &path);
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
    match method {
        "create" | "import" => {
            let p = if method == "import" {
                let args: Import = parse(params)?;
                exchange::import(root, Path::new(&args.path), &scan(root)?)?
            } else {
                empty(name(parse::<Create>(params)?.name)?)
            };
            let key = store::save(root, None, &p)?;
            return Ok(Action::Changed(prefix(root, false) + &key));
        }
        "create_smart" => {
            let args: CreateSmart = parse(params)?;
            let mut s = settings(root)?;
            let p = rule(name(args.name)?, args.filters)?;
            let id = prefix(root, true) + &p.id;
            s.playlists.push(p);
            s.version = s.version.max(s.required_version());
            s.save(root).map_err(|_| failed())?;
            return Ok(Action::Changed(id));
        }
        "smart_preview" => {
            let args: Preview = parse(params)?;
            return reply(members(
                root,
                &rule("Preview".into(), args.filters)?,
                &scan(root)?,
                args.limit,
            )?);
        }
        _ => {}
    }
    let id = params["id"].as_str().ok_or_else(bad)?.to_string();
    let (root, smart, key) = resolve(&roots, &id)?;
    match method {
        "get" => return reply(detail(root, smart, key, &scan(root)?)?),
        "play" => {
            let mut ids = detail(root, smart, key, &scan(root)?)?.song_ids;
            if ids.is_empty() {
                return Err(bad());
            }
            if parse::<Play>(params)?.shuffle.unwrap_or(false) {
                ids.sort_by_cached_key(|_| coordination::token())
            }
            return Ok(Action::Play(ids));
        }
        "export" => {
            let args: Export = parse(params)?;
            let p = if smart {
                let r = settings(root)?
                    .playlists
                    .into_iter()
                    .find(|p| p.id == key)
                    .ok_or_else(missing)?;
                let mut p = empty(r.name.clone());
                p.tracks = scan(root)?
                    .tracks
                    .into_iter()
                    .filter(|t| show::eligible(&r, t))
                    .map(|t| t.path)
                    .collect();
                p
            } else {
                store::load(root, key)?
            };
            exchange::export(root, Path::new(&args.path), &args.format, &p)?;
            return reply(Success { ok: true });
        }
        "record_play" => {
            let a: RecordPlay = parse(params)?;
            let lib = scan(root)?;
            if a.minute < 0.
                || a.energy.is_some_and(|e| !(1.0..=10.0).contains(&e))
                || !detail(root, smart, key, &lib)?.song_ids.contains(&a.song)
            {
                return Err(bad());
            }
            let song = lib
                .tracks
                .iter()
                .find(|t| track_id(root, t).is_ok_and(|id| id == a.song))
                .map(show::song_id)
                .ok_or_else(missing)?;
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
            if !record(root, key, &event, None)? {
                return reply(Saved { id });
            }
        }
        "delete" | "rename" if smart => {
            let mut s = settings(root)?;
            let i = s
                .playlists
                .iter()
                .position(|p| p.id == key)
                .ok_or_else(missing)?;
            if method == "delete" {
                s.playlists.remove(i);
            } else {
                s.playlists[i].name = name(parse::<Rename>(params)?.name)?
            }
            s.save(root).map_err(|_| failed())?;
        }
        "delete" => store::delete(root, key)?,
        _ if smart => return Err(bad()),
        _ => edit(root, key, method, params)?,
    }
    Ok(Action::Changed(id))
}
async fn ask(ctx: &Ctx, engine: &str, method: &str, params: Value) -> Result<Value> {
    match ctx.ask(engine, method, params).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
async fn dispatch(req: Request, ctx: &Ctx) -> Result<Value> {
    let paths: Vec<PathBuf> = parse(ask(ctx, "library", "folders", json!({})).await?)?;
    let action = tokio::task::spawn_blocking(move || {
        let roots = paths
            .into_iter()
            .filter_map(|p| p.canonicalize().ok())
            .collect();
        run(&req.method, req.params, roots)
    })
    .await
    .map_err(|_| failed())??;
    match action {
        Action::Reply(v) => Ok(v),
        Action::Changed(id) => {
            ctx.announce("playlists.changed", Changed { id: id.clone() });
            Ok(json!(Saved { id }))
        }
        Action::Play(ids) => {
            ask(ctx, "player", "set_queue", json!({"ids":ids,"start":0})).await?;
            ask(ctx, "player", "play", json!({"queue_index":0})).await?;
            Ok(json!(Members { song_ids: ids }))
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
                "remove",
                "move",
                "create_smart",
                "smart_preview",
                "import",
                "export",
                "play",
                "record_play",
            ]
            .into_iter()
            .map(|name| {
                let mut spec = MethodSpec::local(name);
                if name == "play" {
                    spec.allowed.push(OriginKind::Companion)
                }
                if matches!(name, "get" | "list" | "play" | "record_play") {
                    spec.allowed.push(OriginKind::Engine)
                }
                spec.timeout_ms = 120000;
                spec
            })
            .collect(),
            topics: vec!["playlists.changed".into()],
            module: Some("library".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec!["library".parse().unwrap(), "player".parse().unwrap()],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<()> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match dispatch(req, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {}
}
#[cfg(test)]
mod tests;
