fn same_drive(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((a.metadata(),b.metadata()),(Ok(a),Ok(b)) if a.dev()==b.dev())
    }
    #[cfg(not(unix))]
    {
        a.components().next() == b.components().next()
    }
}
mod analysis;
mod basic_cues;
mod books;
mod browse;
mod catalog;
mod cleanup;
mod client_backup;
mod cue_review;
mod dj_preview;
mod filters;
mod journal;
mod lab_parts;
mod layout;
mod metadata;
mod moves;
mod network;
mod offline;
mod organize;
mod paired;
mod ratings;
mod scan_cache;
mod scans;
mod schedule;
mod stations;
mod tag_policy;
pub use scans::set_scan_logger;
mod inbox;
mod partner_folders;
mod search;
mod uploads;
mod visibility;
pub mod wire;
use amp_engine_sdk::*;
use amp_library_data as data;
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    io::Cursor,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use wire::*;

#[cfg(test)]
#[ctor::ctor]
fn isolate() {
    data::test_profile::isolate();
    data::coordination::set_profile(std::env::var_os("AMP_DEVICE_CONFIG_DIR").unwrap().into())
        .unwrap();
}

fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the library parameters.")
}
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "The library operation failed. Check folder access.",
    )
}
fn missing() -> ApiError {
    ApiError::new(
        ErrorCode::NotFound,
        "The requested library item was not found.",
    )
}
fn parse<T: DeserializeOwned>(value: Value) -> Result<T, ApiError> {
    serde_json::from_value(value).map_err(|_| bad())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Location {
    art: Option<std::sync::Arc<str>>,
    folder: PathBuf,
    root: PathBuf,
    relative: PathBuf,
    id: String,
    size: u64,
    modified: Option<SystemTime>,
}
struct Index {
    label: Option<String>,
    privacy: visibility::Policy,
    skipped: std::collections::HashSet<String>,
    docs: Vec<amp_search::Doc>,
    library: data::Library,
    locations: Vec<Location>,
    ids: HashMap<String, usize>,
}
impl Default for Index {
    fn default() -> Self {
        Self {
            library: data::Library {
                tracks: vec![],
                tree: data::Folder {
                    name: String::new(),
                    folders: vec![],
                    tracks: vec![],
                },
            },
            label: None,
            locations: vec![],
            skipped: Default::default(),
            docs: vec![],
            ids: HashMap::new(),
            privacy: Default::default(),
        }
    }
}
impl Index {
    fn device_label(&self) -> &str {
        self.label
            .as_deref()
            .unwrap_or(if cfg!(target_os = "android") {
                "This phone"
            } else {
                "This PC"
            })
    }
    fn lookup_members(&self, method: &str, p: Value) -> Result<Value, ApiError> {
        let folder: Option<PathBuf> = parse(p["folder"].clone())?;
        let rows = self
            .locations
            .iter()
            .zip(&self.library.tracks)
            .filter(|(loc, _)| folder.as_ref().is_none_or(|f| f == &loc.folder));
        if method == "ids_for_paths" {
            let paths: Vec<PathBuf> = parse(p["paths"].clone())?;
            let mut ids = HashMap::new();
            for (loc, t) in rows {
                if folder.is_some() {
                    ids.insert(t.path.clone(), &loc.id);
                }
                ids.insert(loc.root.join(&loc.relative), &loc.id);
            }
            return Ok(
                json!({"ids":paths.iter().map(|path|ids.get(path).copied().or_else(||{let full=folder.as_ref().map_or_else(||path.clone(),|root|root.join(path));let id=data::song_registry::legacy_id(&full.to_string_lossy());self.ids.get_key_value(&id).map(|(id,_)|id)})).collect::<Vec<_>>()}),
            );
        }
        let rule: data::show::SmartPlaylist = if p["rule"].is_null() {
            parse(json!({"id":"query","name":"Query","style":"steady","filters":p["filters"]}))?
        } else {
            parse(p["rule"].clone())?
        };
        if rule.filters.len() > 64 || rule.filters.iter().any(|f| f.validate().is_err()) {
            return Err(bad());
        }
        let limit = parse::<Option<usize>>(p["limit"].clone())?.unwrap_or(usize::MAX);
        let offset = parse::<Option<usize>>(p["offset"].clone())?.unwrap_or_default();
        let sort = parse::<Option<String>>(p["sort"].clone())?;
        if sort.as_deref().is_some_and(|s| s != "energy_then_bpm") {
            return Err(bad());
        }
        let mut matched = Vec::new();
        for (loc, t) in rows {
            if self.skipped.contains(&loc.id) {
                continue;
            }
            let (energy, bpm) = if sort.is_some() {
                let (Some(e), Some(b)) = (data::show::energy(&t.preparation), t.preparation.bpm)
                else {
                    continue;
                };
                if !e.is_finite() || !b.is_finite() || b <= 0. {
                    continue;
                }
                (e, b)
            } else {
                (0., 0.)
            };
            if data::show::eligible(&rule, t) {
                matched.push((energy, bpm, &loc.id));
            }
        }
        if sort.is_some() {
            matched.sort_unstable_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(a.1.total_cmp(&b.1))
                    .then(a.2.cmp(b.2))
            });
        }
        let total = matched.len();
        let song_ids = matched
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(_, _, id)| id)
            .collect::<Vec<_>>();
        Ok(json!({"song_ids":song_ids,"total":total}))
    }

    fn remove_at(&mut self, i: usize) -> (data::Track, Location) {
        let loc = self.locations.swap_remove(i);
        let track = self.library.tracks.swap_remove(i);
        self.docs.swap_remove(i);
        self.ids.remove(&loc.id);
        if let Some(other) = self.locations.get(i) {
            self.ids.insert(other.id.clone(), i);
        }
        (track, loc)
    }
    fn insert(&mut self, track: data::Track, location: Location) {
        if self.ids.contains_key(&location.id) {
            return;
        }
        self.ids.insert(location.id.clone(), self.locations.len());
        self.locations.push(location);
        self.docs.push(search::document(&track));
        self.library.tracks.push(track);
    }
    fn row(&self, i: usize) -> SongRow {
        let loc = &self.locations[i];
        let track = &self.library.tracks[i];
        let p = &track.preparation;
        let artist = search::track_columns::cell(track, "artist");
        let (rating, rating_source) = self.rating(i);
        SongRow {
            media_kind: Some(data::media_kind::kind(&track.path, p).id().into()),
            album: filters::field(track, "album"),
            genre: filters::field(track, "genre"),
            year: filters::field(track, "year"),
            rating: rating.into(),
            rating_source: rating_source.into(),
            visibility: self.privacy.songs.get(&loc.id).copied(),
            skip: self.skipped.contains(&loc.id),
            artist: (!artist.trim().is_empty()).then_some(artist),
            bpm: p.bpm,
            key: camelot(p),
            energy: data::show::energy(p),
            cues: if p.extensions.contains_key("genius") || p.analysis.is_some() {
                basic_cues::pads(p).len()
                    + p.manual_cues
                        .iter()
                        .chain(&p.cues)
                        .filter(|c| !matches!(c.number, Some(1..=7)))
                        .count()
            } else {
                p.cues.len() + p.manual_cues.len()
            },
            cues_yours: !p.manual_cues.is_empty()
                || p.cues
                    .iter()
                    .any(|c| c.extensions.get("manual") == Some(&Value::Bool(true))),
            analysis: analysis::state(p),
            analysis_error: p
                .extensions
                .get("analysis_error")
                .and_then(Value::as_str)
                .map(str::to_owned),
            analysis_error_code: p
                .extensions
                .get("analysis_error_code")
                .and_then(Value::as_str)
                .map(str::to_owned),
            on: vec![self.device_label().to_owned()],
            art: loc.art.as_deref().map(str::to_owned),
            matched: Match::Exact,
            id: loc.id.clone(),
            title: track.title.clone(),
            path: loc.root.join(&loc.relative).to_string_lossy().into_owned(),
            size: loc.size,
        }
    }
    fn lookup(&self, id: &str) -> Result<usize, ApiError> {
        self.ids.get(id).copied().ok_or_else(missing)
    }
    fn replace(&mut self, folder: &Path, tracks: Vec<(data::Track, Location)>) -> Changed {
        let old = std::mem::take(self);
        self.label = old.label;
        self.privacy = old.privacy;
        self.skipped = old.skipped;
        let mut previous = HashMap::new();
        for (track, loc) in old.library.tracks.into_iter().zip(old.locations) {
            if loc.folder == folder {
                previous.insert(loc.id.clone(), (track, loc));
            } else {
                self.insert(track, loc)
            }
        }
        let mut change = Changed {
            added: vec![],
            changed: vec![],
            removed: vec![],
        };
        for (track, loc) in tracks {
            if self.ids.contains_key(&loc.id) {
                continue;
            }
            match previous.remove(&loc.id) {
                None => change.added.push(loc.id.clone()),
                Some((t, l))
                    if t.preparation != track.preparation
                        || l.size != loc.size
                        || l.modified != loc.modified
                        || l.relative != loc.relative =>
                {
                    change.changed.push(loc.id.clone())
                }
                _ => {}
            }
            self.insert(track, loc);
        }
        change.removed.extend(previous.into_keys());
        change
    }
}
fn camelot(p: &data::Preparation) -> Option<String> {
    for key in [p.harmonic_key.as_deref(), p.key.as_deref()]
        .into_iter()
        .flatten()
    {
        let key = key.trim().to_ascii_uppercase();
        if let Some(n) = key
            .strip_suffix(['A', 'B'])
            .and_then(|s| s.parse::<u8>().ok())
            && (1..=12).contains(&n)
        {
            return Some(format!("{n}{}", key.as_bytes()[key.len() - 1] as char));
        }
    }
    None
}
#[derive(Default)]
pub struct LibraryEngine {
    dj_job: Option<dj_preview::Job>,
    overrides: tag_policy::Tags,
    organize_plan: Option<organize::Plan>,
    auto_sorted: usize,
    sort_status: Option<tokio::sync::watch::Receiver<Value>>,
    sort_task: Option<tokio::task::JoinHandle<()>>,
    offline: offline::Offline,
    backup: client_backup::Worker,
    inbox: tokio::task::JoinSet<()>,
    paired: paired::Paired,
    catalog_preview: Option<String>,
    catalog_denied: bool,
    catalog_scope: String,
    active_tracks: Vec<String>,
    station_history: std::collections::VecDeque<String>,
    generation: u64,
    copy_generation: u64,
    pending: Option<tokio::sync::mpsc::Receiver<paired::Paired>>,
    comparison: Option<tokio::task::JoinHandle<()>>,
    refresh: Option<tokio::task::JoinHandle<()>>,
    events: Option<tokio::sync::broadcast::Receiver<Announcement>>,
    book_listener: tokio::task::JoinSet<()>,
    book_roots: books::Roots,
    books: HashMap<String, (data::Track, Location)>,
    analysis_locks: HashMap<String, data::coordination::Lock>,
    scans: scans::Queue,
    scan_cache: scan_cache::Cache,
    cached_pages: catalog::PageIndex,
    shared_order: Option<ratings::Order>,
    folders: BTreeMap<PathBuf, String>,
    index: Index,
    last_scan: Option<u64>,
}
impl LibraryEngine {
    fn record_metadata(&mut self, i: usize, previous_rating: &str) {
        self.cache_track(i);
        if previous_rating != self.index.rating(i).0 {
            // An edit can change visibility through album, artist or explicit tags.
            self.shared_order = None;
        } else if let Some(order) = &mut self.shared_order {
            order.changes.record(i);
        }
    }

    fn dj_refresh(&mut self, i: usize, ctx: &Ctx) -> Result<(), ApiError> {
        let previous_rating = self.index.rating(i).0.to_owned();
        let l = &self.index.locations[i];
        let id = l.id.clone();
        let track = &mut self.index.library.tracks[i];
        let path = l.root.join(&l.relative);
        track.preparation = data::preparation::load(&path).map_err(|_| failed())?;
        data::genres::read_embedded(&path, &mut track.preparation);
        track.title = track
            .preparation
            .extensions
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        self.overrides.overlay(&id, track);
        self.index.docs[i] = search::document(track);
        self.record_metadata(i, &previous_rating);
        ctx.announce(
            "library.changed",
            Changed {
                added: vec![],
                removed: vec![],
                changed: vec![id],
            },
        );
        Ok(())
    }
    fn stats(&self) -> Value {
        self.visible_stats(false, None)
    }
    fn visible_stats(&self, shared: bool, limits: Option<ratings::Limits>) -> Value {
        let mut folders = std::collections::HashSet::new();
        let (mut songs, mut total_size, mut analysed, mut waiting) = (0, 0, 0, 0);
        for (i, (loc, track)) in self
            .index
            .locations
            .iter()
            .zip(&self.index.library.tracks)
            .enumerate()
        {
            if shared {
                if !self.index.privacy.shared(loc) || !self.index.permits(i, limits) {
                    continue;
                }
                folders.insert(&loc.folder);
            }
            songs += 1;
            total_size += loc.size;
            match analysis::state(&track.preparation) {
                Analysis::Done | Analysis::Yours | Analysis::NewCues => analysed += 1,
                Analysis::Waiting => waiting += 1,
                _ => {}
            }
        }
        let mut devices = usize::from(!shared || songs > 0);
        if !shared {
            let (extra, bytes) = self.paired.totals(&self.index);
            songs += extra;
            total_size = total_size.saturating_add(bytes);
            devices += usize::from(!self.paired.source.is_empty());
        }
        json!(Stats {
            devices,
            analysed: (analysed > 0).then_some(analysed),
            waiting,
            folders: if shared {
                folders.len()
            } else {
                self.folders.len()
            },
            songs,
            total_size,
            last_scan: if shared { None } else { self.last_scan }
        })
    }
    fn save(&self, ctx: &Ctx) -> Result<(), ApiError> {
        let mut settings = ctx.settings().get();
        settings["folders"] = json!(self.folders.values().collect::<Vec<_>>());
        ctx.settings().set(settings)
    }
    fn folder(&self, path: &str) -> Result<PathBuf, ApiError> {
        self.folders
            .iter()
            .find(|(_, v)| v.as_str() == path)
            .map(|(k, _)| k.clone())
            .or_else(|| {
                Path::new(path)
                    .canonicalize()
                    .ok()
                    .filter(|p| self.folders.contains_key(p))
            })
            .ok_or_else(missing)
    }
    async fn run(&mut self, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        if matches!(req.method.as_str(), "stem_source" | "register_stems") {
            return lab_parts::run(&self.index, ctx, &req);
        }
        if matches!(
            req.method.as_str(),
            "download_playlist"
                | "download_batch_resolved"
                | "download"
                | "downloads"
                | "remove_download"
                | "download_path"
                | "download_finished"
        ) {
            return self.offline(&req, ctx);
        }
        if req.method == "source_matches"
            && matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="playlists")
        {
            if let Some(rows) = req.params.get("relink") {
                let links = self.source_relinks(rows)?;
                if let Some(source) = req.params["backup_source"].as_str() {
                    return client_backup::aliases(
                        &self.index,
                        &ctx.data_dir().join("client-backup.sqlite3"),
                        source,
                        links,
                    );
                }
                return Ok(links);
            }
            let mut matches = self.source_matches(ctx, &req.params)?;
            inbox::server_versions(ctx, &req.params["rows"], &mut matches).await;
            return Ok(matches);
        }
        if req.method == "wanted" && matches!(req.origin, Origin::LocalUi) {
            return match ctx.ask("playlists", "source_wanted", json!({})).await {
                Outcome::Ok(v) => Ok(v),
                Outcome::Error(e) => Err(e),
            };
        }
        if matches!(
            req.method.as_str(),
            "cleanup_candidates" | "cleanup_preview" | "cleanup_remove"
        ) && matches!(&req.origin, Origin::LocalUi)
        {
            return self.cleanup(req, ctx).await;
        }
        if req.method == "receive_download" && matches!(req.origin, Origin::LocalUi) {
            return self.receive_download(ctx, req.params).await;
        }
        if req.method == "inbox_update"
            && matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library")
        {
            return self.inbox_update(ctx, req.params).await;
        }
        if matches!(
            req.method.as_str(),
            "backup_item" | "backup_match" | "backup_status" | "backup_apply" | "backup_page"
        ) {
            return self.backup_method(ctx, req).await;
        }
        if matches!(req.method.as_str(), "register_upload" | "forget_upload") {
            if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Only Server manages incoming songs.",
                ));
            }
            return self.upload_change(ctx, &req.method, &req.params);
        }
        let limits = ratings::limits(&req)?;
        if matches!(
            req.method.as_str(),
            "book_ratings" | "advisory_candidates" | "apply_advisories"
        ) {
            if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
                return Err(ratings::denied());
            }
            if req.method != "book_ratings" {
                return self.advisories(ctx, &req.method, req.params);
            }
            return Ok(json!(
                self.index
                    .privacy
                    .ratings
                    .iter()
                    .filter(|(k, _)| k.starts_with("book:")
                        || k.starts_with("series:")
                        || k.starts_with("folder:"))
                    .chain(self.index.privacy.genius_books.iter())
                    .collect::<std::collections::HashMap<_, _>>()
            ));
        }
        if req.method == "has_songs" {
            let assist = req.params["assist"] == true;
            if !matches!(&req.origin, Origin::Engine{engine} if engine.as_str()=="server" || (assist && engine.as_str()=="genius"))
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Only Server may check shared songs.",
                ));
            }
            let ids = req.params["ids"]
                .as_array()
                .filter(|ids| ids.len() <= 2000)
                .ok_or_else(bad)?;
            let mut present = Vec::with_capacity(ids.len());
            for id in ids {
                let id = id
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 512)
                    .ok_or_else(bad)?;
                present.push(self.index.lookup(id).is_ok_and(|i| {
                    self.index.privacy.shared(&self.index.locations[i])
                        && self.index.permits(i, limits)
                        && (!assist
                            || (network::network(&self.index.locations[i].root.to_string_lossy())
                                && matches!(
                                    analysis::state(&self.index.library.tracks[i].preparation),
                                    Analysis::Waiting | Analysis::Running
                                )))
                }));
            }
            return Ok(json!(present));
        }
        if matches!(req.method.as_str(), "apply_analysis" | "undo_analysis") {
            if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="genius") {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Only Genius can publish analysis.",
                ));
            }
            if req.method == "undo_analysis"
                && let Some(v) = self.undo_sorted(ctx).await?
            {
                return Ok(v);
            }
            if req.params["write_tags"] == true || req.params["organize"] == true {
                self.guard_sort()?
            }
            if req.method == "apply_analysis" {
                let id = req.params["id"].as_str().ok_or_else(bad)?.to_owned();
                if req.params["checkout"] == true {
                    return self.checkout(&id, ctx).await;
                }
                if req.params["interrupt"] == true
                    && !self.analysis_locks.contains_key(&id)
                    && let Ok(i) = self.index.lookup(&id)
                    && network::network(&self.index.locations[i].root.to_string_lossy())
                {
                    return Ok(Value::Null);
                }
                if matches!(req.params["state"].as_str(), Some("failed" | "waiting")) {
                    let _checkout = self.analysis_locks.remove(&id);
                    return self.analysis_request(&req.method, req.params, ctx).await;
                }
                if req.params["checkin"] == true {
                    self.analysis_locks.remove(&id);
                    return Ok(json!(true));
                }
            }
            return self.analysis_request(&req.method, req.params, ctx).await;
        }
        if matches!(
            req.method.as_str(),
            "add_folder" | "remove_folder" | "rescan" | "set_home" | "home"
        ) && matches!(&req.origin,Origin::Engine{engine} if engine.as_str()!="server")
        {
            return Err(ApiError::new(ErrorCode::Denied, "Access was denied."));
        }
        self.pump(ctx);
        let p = req.params;
        if matches!(
            req.method.as_str(),
            "features" | "set_rating" | "ratings_summary" | "unrated"
        ) {
            return self.ratings(ctx, &req.method, p).await;
        }
        if matches!(req.method.as_str(), "tag_proposals" | "tag_apply")
            && matches!(req.origin, Origin::LocalUi)
        {
            return self.proposals(ctx, &req.method, p);
        }
        if req.method == "organize_step"
            && matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library")
        {
            return self.sort_step(ctx, &p).await;
        }
        if req.method == "possible_duplicates" && matches!(req.origin, Origin::LocalUi) {
            return Ok(organize::duplicates(&self.index));
        }
        if req.method == "song_versions" && matches!(req.origin, Origin::LocalUi) {
            return self
                .paired
                .versions(&self.index, p["id"].as_str().ok_or_else(bad)?);
        }
        if req.method == "organize_status" && matches!(req.origin, Origin::LocalUi) {
            let sort = self.sort_status.as_ref().map(|rx| rx.borrow().clone());
            let mut result =
                json!({"sort":sort,"stats":self.stats(),"auto_sorted":self.auto_sorted});
            if p["include_bulk"] == true {
                result["bulk_job"] = json!(moves::bulk_job(&ctx.data_dir())?);
            }
            return Ok(result);
        }
        if req.method == "organize_undo" && matches!(req.origin, Origin::LocalUi) {
            let job = p["job"].as_str().ok_or_else(bad)?;
            if moves::bulk_job(&ctx.data_dir())?.as_deref() != Some(job) {
                return Err(missing());
            }
            return self.undo_job(ctx, Some(job)).await?.ok_or_else(missing);
        }
        if req.method == "organize_run" && matches!(req.origin, Origin::LocalUi) {
            return self.run_sort(ctx, &p);
        }
        if matches!(
            req.method.as_str(),
            "organize_plan"
                | "set_organize_rules"
                | "add_folder"
                | "remove_folder"
                | "set_home"
                | "rescan"
        ) {
            self.guard_sort()?;
        }
        if matches!(
            req.method.as_str(),
            "organize_rules" | "set_organize_rules" | "organize_preview" | "organize_plan"
        ) && matches!(req.origin, Origin::LocalUi)
        {
            return self.organize(ctx, &req.method, p).await;
        }
        match req.method.as_str() {
            "cue_suggestions"
            | "cue_suggestions_summary"
            | "cue_suggestion_answer"
            | "cue_suggestion_undo"
                if matches!(req.origin, Origin::LocalUi) =>
            {
                self.review(ctx, &req.method, p)
            }
            "cue_learning" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="genius") => {
                self.review(ctx, &req.method, p)
            }
            "cue_share" | "cue_receive" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server") => {
                self.review(ctx, &req.method, p)
            }
            "set_cues" | "add_cue" if !matches!(req.origin, Origin::LocalUi) => Err(ApiError::new(
                ErrorCode::Denied,
                "Only the local editor can change saved cues.",
            )),
            "dj_scan" | "dj_sources" | "dj_import_plan"
                if matches!(req.origin, Origin::LocalUi) =>
            {
                self.dj_preview(&req.method, p).await
            }
            "dj_import" | "dj_conflicts" | "dj_resolve" | "dj_import_undo"
                if matches!(req.origin, Origin::LocalUi) =>
            {
                self.dj_write(ctx, &req.method, p).await
            }
            "spoken_review" if matches!(req.origin, Origin::LocalUi) => self.spoken_review(&p),
            "book_roots" if matches!(req.origin, Origin::Engine{ref engine} if engine.as_str()=="library") => {
                self.apply_roots(ctx, parse(p)?)
            }
            "connect_share" => tokio::task::spawn_blocking(move || network::connect(p))
                .await
                .map_err(|_| failed())?,
            "find_music" => {
                browse::find_music(
                    self.folders.clone(),
                    ctx.data_dir(),
                    self.book_roots.clone(),
                )
                .await
            }
            "browse" => {
                browse::browse(
                    parse(p)?,
                    self.book_roots.clone(),
                    self.folders.clone(),
                    ctx,
                )
                .await
            }
            "scan_apply" if matches!(req.origin,Origin::Engine{ref engine} if engine.as_str()=="library") => {
                Ok(Value::Null)
            }
            "attach_catalog" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server") => {
                self.attach(ctx, p)
            }
            "publish_copies" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library") => {
                self.apply_copies(p, ctx)
            }
            "publish_catalog" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library") =>
            {
                if let Some(active) = p.get("active") {
                    self.active_tracks = parse(active.clone())?;
                    if let Some(song) = p["played"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 512)
                    {
                        self.station_history.retain(|id| id != song);
                        self.station_history.push_front(song.to_owned());
                        self.station_history.truncate(128);
                    }
                    let changed = self.paired.release(&self.active_tracks);
                    if !changed.is_empty() {
                        ctx.announce(
                            "library.changed",
                            json!({"changed":changed,"added":[],"removed":[]}),
                        );
                    }
                    return Ok(Value::Null);
                }
                if p["generation"] != self.generation {
                    return Ok(Value::Null);
                }
                if p["failed"] == true {
                    if p["denied"] == true {
                        self.catalog_denied = true;
                    }
                    if self.catalog_preview.is_some() || self.catalog_denied {
                        self.replace_catalog(ctx, Default::default());
                    }
                } else if let Some(rows) = p.get("patch") {
                    if self.catalog_denied
                        || self.catalog_preview.is_some()
                        || p["source"] != self.paired.source
                    {
                        return Err(ratings::denied());
                    }
                    let ids = self
                        .paired
                        .update(parse(rows.clone())?, &self.active_tracks)?;
                    if !ids.is_empty() {
                        ctx.announce(
                            "library.changed",
                            json!({"changed":ids,"added":[],"removed":[]}),
                        );
                    }
                    return Ok(Value::Bool(true));
                } else if let Some(rows) = p.get("preview") {
                    if self.paired.is_empty() || self.catalog_preview.is_some() {
                        let source = catalog::source(ctx).await?;
                        if p["source"] != source {
                            return Ok(Value::Null);
                        }
                        let offset: usize = parse(p["offset"].clone())?;
                        let revision: String = parse(p["revision"].clone())?;
                        if offset == 0 {
                            let preview = paired::Paired::preview(
                                source,
                                parse(p["name"].clone())?,
                                parse(rows.clone())?,
                            )?;
                            self.replace_catalog(ctx, preview);
                            self.catalog_preview = Some(revision);
                        } else if self.catalog_preview.as_ref() == Some(&revision)
                            && self.paired.source == source
                            && self.paired.len() == offset
                        {
                            self.paired.append(parse(rows.clone())?)?;
                            // Refresh on page two, then coalesce notifications for large libraries.
                            if offset <= 100 || offset / 1000 != self.paired.len() / 1000 {
                                ctx.announce(
                                    "library.changed",
                                    json!({"added":[],"removed":[],"changed":[],"catalog_append":true}),
                                );
                            }
                        }
                    }
                } else if let Some(rx) = self.pending.as_mut()
                    && let Ok(remote) = rx.try_recv()
                    && !(self.catalog_denied && p["offline"] == true)
                    && catalog::source(ctx).await.is_ok_and(|s| s == remote.source)
                {
                    self.replace_catalog(ctx, remote);
                }
                Ok(Value::Null)
            }
            "scans" => Ok(self.jobs()),
            "scan_cancel" => {
                let cancel: ScanCancel = parse(p)?;
                self.cancel_scan(Some(&cancel.job), None);
                Ok(Value::Null)
            }
            "folders"
                if p["canonical"] == true
                    && matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="playlists") =>
            {
                Ok(json!(self.folders.keys().collect::<Vec<_>>()))
            }
            "match" | "ids_for_paths" => {
                if !matches!(&req.origin,Origin::Engine{engine} if matches!(engine.as_str(),"playlists"|"dj.ai"))
                {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Playlists and DJ AI may use this lookup.",
                    ));
                }
                if req.method == "match" && !p["rule"]["station"].is_null() {
                    return self.station_matches(&p, limits);
                }
                self.index.lookup_members(&req.method, p)
            }
            "home" => {
                let settings = ctx.settings().get();
                let home = settings["home"]
                    .as_str()
                    .or_else(|| settings["folders"][0].as_str());
                let same_drive_as = self
                    .folders
                    .values()
                    .filter(|folder| {
                        home.is_some_and(|h| same_drive(Path::new(h), Path::new(folder)))
                    })
                    .collect::<Vec<_>>();
                Ok(json!({"path": home,"free_bytes":null,"same_drive_as":same_drive_as}))
            }
            "set_home" => {
                let path = p["path"]
                    .as_str()
                    .filter(|s| Path::new(s).is_absolute())
                    .ok_or_else(bad)?;
                let path = network::mapped(path.to_owned());
                let dir = Path::new(&path);
                if !dir.is_dir() {
                    return Err(missing());
                }
                let unwritable =
                    |_| ApiError::new(ErrorCode::Failed, "AMP Verse can't write there.");
                tempfile::NamedTempFile::new_in(dir)
                    .map_err(unwritable)?
                    .close()
                    .map_err(unwritable)?;
                let mut settings = ctx.settings().get();
                settings["home"] = json!(path);
                ctx.settings().set(settings)?;
                Ok(Value::Null)
            }
            "station_genres" => Ok(json!(self.station_genres(limits))),
            "folders" => Ok(json!(self.folders.values().collect::<Vec<_>>())),
            "folder_visibility" => Ok(json!(FolderVisibilities {
                folders: self
                    .folders
                    .iter()
                    .map(|(key, path)| FolderVisibility {
                        path: path.clone(),
                        visibility: self.index.privacy.folders.get(key).copied(),
                    })
                    .collect(),
            })),
            "stats" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server") => {
                Ok(self.visible_stats(true, limits))
            }
            "stats" => {
                let mut stats = self.stats();
                if matches!(req.origin, Origin::LocalUi) {
                    let mut names = vec![self.index.device_label()];
                    if !self.paired.source.is_empty() {
                        names.push(&self.paired.name);
                    }
                    stats["device_names"] = json!(names);
                }
                Ok(stats)
            }
            "sync_catalog" => {
                let (source, result) = match self.sync_now(ctx).await {
                    Err(e) if e.code == ErrorCode::Denied => {
                        // Clear the old view immediately, but retain the watcher when
                        // this device is still paired. A parent may restore its access.
                        let name = if self.paired.name.is_empty() {
                            "Server".to_owned()
                        } else {
                            self.paired.name.clone()
                        };
                        self.attach(ctx, json!({}))?;
                        self.catalog_denied = true;
                        if catalog::source(ctx).await.is_ok() {
                            self.watch_catalog(ctx, name, None, false);
                        }
                        return Err(e);
                    }
                    result => result?,
                };
                self.cached_pages = Default::default();
                // A completed sync supersedes the attached catalog, including songs
                // reclassified by the server as books since the last connection.
                {
                    let name = if self.paired.source == source {
                        self.paired.name.clone()
                    } else {
                        "Server".into()
                    };
                    let dir = ctx.data_dir();
                    let remote = tokio::task::spawn_blocking(move || {
                        paired::Paired::load(dir, source, name)
                    })
                    .await
                    .map_err(|_| failed())??;
                    if catalog::source(ctx).await? != remote.source {
                        return Err(ApiError::new(
                            ErrorCode::Denied,
                            "The paired server changed.",
                        ));
                    }
                    if let Some(job) = self.refresh.take() {
                        job.abort();
                    }
                    self.generation = self.generation.wrapping_add(1);
                    self.pending = None;
                    if result["revision"]
                        .as_str()
                        .is_some_and(|rev| rev.contains("-profile-") || rev.contains("-m"))
                    {
                        self.watch_catalog(
                            ctx,
                            remote.name.clone(),
                            Some((remote.source.clone(), result.clone())),
                            false,
                        );
                    }
                    self.replace_catalog(ctx, remote);
                }
                let mut result = result;
                result.as_object_mut().unwrap().remove("base");
                Ok(result)
            }
            "cached_catalog" if self.catalog_denied => Err(ApiError::new(
                ErrorCode::Denied,
                "Catalog access was denied.",
            )),
            "cached_catalog" => {
                self.cached_pages
                    .read(ctx, parse(p)?, &self.catalog_scope)
                    .await
            }
            "add_folder" => {
                let AddFolder { path, scan } = parse(p)?;
                if !Path::new(&path).is_absolute() {
                    return Err(bad());
                }
                let path = network::mapped(path);
                let folder = Path::new(&path)
                    .canonicalize()
                    .map_err(|e| network::error(&path, e, |_| missing()))?;
                if network::network(&path) {
                    std::fs::read_dir(&folder)
                        .map_err(|e| network::error(&path, e, |_| missing()))?;
                }
                if !folder.is_dir() {
                    return Err(bad());
                }
                // Startup keeps paths offline-safe. Windows canonicalization adds a verbatim
                // prefix, so compare normalized spellings but retain the saved privacy key.
                let key = PathBuf::from(browse::display(&folder));
                let mut folder = folder;
                for saved in self.folders.keys() {
                    let existing = PathBuf::from(browse::display(saved));
                    if key == existing {
                        folder = saved.clone();
                        break;
                    }
                    if key.starts_with(&existing) || existing.starts_with(&key) {
                        return Err(bad());
                    }
                }
                if !self.folders.contains_key(&folder) {
                    self.folders.insert(folder.clone(), path.clone());
                    if let Err(e) = self.save(ctx) {
                        self.folders.remove(&folder);
                        return Err(e);
                    }
                }
                let name = self.folders[&folder].clone();
                let job = if scan.unwrap_or(true) {
                    self.enqueue(vec![folder], ctx)["job"]
                        .as_str()
                        .map(String::from)
                } else {
                    None
                };
                Ok(json!(FolderAdded { folder: name, job }))
            }
            "remove_folder" => {
                let FolderParams { path } = parse(p)?;
                let folder = self.folder(&path)?;
                let previous = self.folders.remove(&folder).unwrap();
                if let Err(e) = self.save(ctx) {
                    self.folders.insert(folder, previous);
                    return Err(e);
                }
                self.shared_order = None;
                self.books.retain(|_, (_, loc)| loc.folder != folder);
                self.cancel_scan(None, Some(&folder));
                self.scan_cache.forget(&folder);
                ctx.announce("library.changed", self.index.replace(&folder, vec![]));
                Ok(Value::Null)
            }
            "scheduled_scan" if matches!(&req.origin, Origin::Engine { engine } if engine.as_str()=="library") => {
                self.scheduled_scan(ctx, jiff::Zoned::now().datetime())
            }
            "scan_schedule" | "set_scan_schedule" if matches!(req.origin, Origin::LocalUi) => {
                Self::scan_schedule(ctx, (req.method == "set_scan_schedule").then_some(p)).await
            }
            "rescan" => {
                let Rescan { folder } = parse(p)?;
                let roots = match folder {
                    Some(f) => vec![self.folder(&f)?],
                    None => self.folders.keys().cloned().collect(),
                };
                // Only an explicit single-folder request needs a synchronous
                // credential prompt. One unreachable share must not block the others.
                if let [root] = roots.as_slice()
                    && (network::network(&self.folders[root]) || cfg!(windows))
                {
                    std::fs::read_dir(root).map_err(|e| {
                        scans::warn(root, &e);
                        network::scan_error(&self.folders[root], e)
                    })?;
                }
                Ok(self.enqueue(roots, ctx))
            }
            "default_visibility" => Ok(json!(self.index.privacy.default)),
            "playlist_visibility" => {
                let id = p["playlist"]
                    .as_str()
                    .filter(|v| !v.trim().is_empty() && v.len() <= 256)
                    .ok_or_else(bad)?;
                let policy = &self.index.privacy;
                Ok(
                    json!({"visibility":policy.playlists.get(id).copied().unwrap_or(policy.default)}),
                )
            }
            "playlist_access" => {
                if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="playlists") {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Playlists may project shared items.",
                    ));
                }
                self.playlist_access(p)
            }
            "visibility_summary" => Ok(self.visibility_summary()),
            "set_default_visibility" => self.change_visibility(ctx, "set_visibility_default", p),
            "visibility_default" => Ok(json!({"visibility":self.index.privacy.default})),
            "set_visibility" | "set_visibility_default" => {
                self.change_visibility(ctx, &req.method, p)
            }
            "circle_matches" => {
                if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="playlists") {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Playlists can match circle references.",
                    ));
                }
                self.circle_matches(p)
            }
            "circle_tracks" => {
                if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="circles") {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Circles can request circle metadata.",
                    ));
                }
                self.circle_tracks(p)
            }
            "partner_summary" | "partner_catalog" | "circle_catalog" => {
                if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Server can request shared tracks.",
                    ));
                }
                if req.method == "partner_summary" && p.get("folder_peer").is_some() {
                    self.partner_folders(ctx, &p)
                } else if req.method == "partner_summary" {
                    self.partner_summary(p)
                } else {
                    self.audience_page(req.method == "circle_catalog", p)
                }
            }
            "share_catalog" => {
                if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Server can request shared tracks.",
                    ));
                }
                let ShareCatalog {
                    offset,
                    revision: expected,
                    digest,
                } = parse(p)?;
                // Appends preserve existing indices. Continue the earlier snapshot
                // until a fresh request picks up newly scanned tracks.
                let scanning = self.scans.running();
                let len = self.index.locations.len();
                if (expected.is_none() || digest.as_deref() == Some(catalog::DELTA))
                    && self.shared_order.as_ref().is_some_and(
                        |ratings::Order { id, len: n, .. }| {
                            *n != len || id.starts_with(catalog::SCANNING) != scanning
                        },
                    )
                {
                    self.shared_order = None;
                }
                let ratings::Order {
                    id: revision,
                    rows,
                    filtered,
                    changes,
                    ..
                } = self.shared_order.get_or_insert_with(|| {
                    use std::hash::{BuildHasher, RandomState};
                    // Opaque generation identifier, never used for authorization.
                    let prefix = if scanning { catalog::SCANNING } else { "" };
                    let generation = format!("{prefix}{}", RandomState::new().hash_one(0_u64));
                    ratings::Order {
                        id: generation,
                        changes: Default::default(),
                        filtered: HashMap::new(),
                        rows: (0..len)
                            .filter(|&i| self.index.privacy.shared(&self.index.locations[i]))
                            .collect(),
                        len,
                    }
                });
                let mut revision = revision.clone();
                let rows = if let Some(limit) = limits {
                    revision.push_str(&format!(
                        "-profile-{}-{}-{}-{}",
                        limit.max_rating, limit.unrated_as, limit.allow_unrated, limit.admin
                    ));
                    filtered.entry(limit).or_insert_with(|| {
                        rows.iter()
                            .copied()
                            .filter(|&i| self.index.permits(i, limits))
                            .collect()
                    })
                } else {
                    rows
                };
                let total = rows.len();
                let delta = digest.as_deref() == Some(catalog::DELTA);
                let patch = changes.select(&mut revision, expected.as_deref(), delta, rows)?;
                let selected = patch.as_deref().unwrap_or(rows);
                let start = if delta { 0 } else { offset };
                let mut songs = Vec::new();
                let mut bytes = 0;
                for &i in selected.iter().skip(start).take(100) {
                    let row = self.index.row(i);
                    let source = &self.index.library.tracks[i];
                    let track = CatalogTrack {
                        sonic: stations::descriptor(source.preparation.extensions.get("sonic")),
                        filename: source
                            .path
                            .to_string_lossy()
                            .rsplit(['/', '\\'])
                            .next()
                            .map(str::to_owned),
                        track_number: filters::field(source, "track"),
                        dj_pads: basic_cues::pads(&self.index.library.tracks[i].preparation),
                        // Use the sidecar generation already in memory. No file reads or beat grids on the wire.
                        analysis_revision: self.index.library.tracks[i]
                            .preparation
                            .extensions
                            .get("_amp_sync")
                            .and_then(|sync| sync["revision"].as_u64())
                            .map(|n| n.to_string()),
                        rating: Some(row.rating),
                        rating_source: Some(row.rating_source),
                        skip: row.skip,
                        id: row.id,
                        title: row.title,
                        artist: row.artist,
                        analysis: Some(row.analysis),
                        album: row.album,
                        genre: row.genre,
                        year: row.year,
                        album_artist: filters::field(&self.index.library.tracks[i], "album_artist"),
                        comment: filters::field(&self.index.library.tracks[i], "comment"),
                        grouping: filters::field(&self.index.library.tracks[i], "grouping"),
                        size: row.size,
                        bpm: row.bpm,
                        key: row.key,
                        energy: row.energy,
                    };
                    bytes += serde_json::to_vec(&track).map_err(|_| failed())?.len();
                    if bytes > 512 * 1024 {
                        break;
                    }
                    songs.push(track);
                }
                if delta && songs.len() != selected.len() {
                    return Err(ApiError::new(ErrorCode::Busy, "Refresh the catalog."));
                }
                if !delta && songs.is_empty() && offset < total {
                    return Err(failed());
                }
                let next = if delta { total } else { offset + songs.len() };
                let reused_digest = if let Some(candidate) = digest
                    && candidate == catalog::digest(&songs)?
                {
                    songs.clear();
                    Some(candidate)
                } else {
                    None
                };
                Ok(json!(CatalogPage {
                    reused_digest,
                    revision,
                    total,
                    songs,
                    next_offset: (next < total).then_some(next)
                }))
            }
            "skipped" => {
                if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="player") {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Player can check queue skips.",
                    ));
                }
                let mut ids: Vec<String> = parse(p["ids"].clone())?;
                ids.retain(|id| {
                    self.index.skipped.contains(id) || self.paired.track(id).is_some_and(|t| t.skip)
                });
                Ok(json!(ids))
            }
            "set_skip" => {
                let SetSkip { ids, skip } = parse(p)?;
                if ids.is_empty() || ids.len() > 20000 {
                    return Err(bad());
                }
                let mut next = self.index.skipped.clone();
                let mut changed = Vec::new();
                for id in ids {
                    self.index.lookup(&id)?;
                    if if skip {
                        next.insert(id.clone())
                    } else {
                        next.remove(&id)
                    } {
                        changed.push(id);
                    }
                }
                if !changed.is_empty() {
                    let mut settings = ctx.settings().get();
                    settings["skipped"] = json!(next);
                    ctx.settings().set(settings)?;
                    self.index.skipped = next;
                    if let Some(order) = &mut self.shared_order {
                        for id in &changed {
                            order.changes.record(self.index.lookup(id)?);
                        }
                    }
                    ctx.announce(
                        "library.changed",
                        json!({"ids":changed,"changed":changed,"added":[],"removed":[]}),
                    );
                }
                Ok(json!({"changed":changed.len()}))
            }
            "songs_by_ids" => {
                if !matches!(req.origin, Origin::LocalUi)
                    && !matches!(&req.origin, Origin::Engine { engine } if engine.as_str() == "playlists")
                {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "This song lookup is private.",
                    ));
                }
                let ids = p["ids"]
                    .as_array()
                    .filter(|a| a.len() <= 2000)
                    .ok_or_else(bad)?;
                let mut songs = Vec::with_capacity(ids.len());
                let mut missing = Vec::new();
                for id in ids {
                    let id = id.as_str().ok_or_else(bad)?;
                    if let Some(row) = self.paired.row_by_id(id) {
                        songs.push(row);
                    } else if let Some(&i) = self.index.ids.get(id) {
                        songs.push(self.index.row(i));
                    } else {
                        missing.push(id);
                    }
                }
                Ok(json!({"songs":songs,"missing":missing}))
            }
            "auto_page" => {
                // Project only this page. Sorting the entire library for every page
                // turns a cold car connection into an O(n² log n) operation.
                let Songs { offset, limit, .. } = parse(p)?;
                if !(1..=1000).contains(&limit) {
                    return Err(bad());
                }
                let total = self.index.library.tracks.len();
                let mut songs = Vec::with_capacity(limit);
                for i in offset..offset.saturating_add(limit).min(total) {
                    let row = json!(self.index.row(i));
                    let album = search::track_columns::cell(&self.index.library.tracks[i], "album");
                    songs.push(json!({
                        "id":row["id"], "title":row["title"], "artist":row["artist"],
                        "album":album, "skip":row["skip"]==true
                    }));
                }
                Ok(json!({"songs":songs,"total":total}))
            }
            "songs" if !self.paired.source.is_empty() && matches!(req.origin, Origin::LocalUi) => {
                self.paired.songs(&self.index, parse(p)?)
            }
            "songs" => {
                let Songs {
                    filters,
                    device,
                    skip,
                    query,
                    sort,
                    offset,
                    limit,
                } = parse(p)?;
                if !(1..=1000).contains(&limit) {
                    return Err(bad());
                }
                if device
                    .as_deref()
                    .is_some_and(|d| d != self.index.device_label())
                {
                    return Ok(json!({"songs":[],"total":0,"did_you_mean":null}));
                }
                let (mut rows, did_you_mean) = search::indices(
                    &self.index.library,
                    &self.index.docs,
                    &query.unwrap_or_default(),
                    &sort.unwrap_or_default(),
                );
                let guest = matches!(&req.origin,Origin::Engine{engine}|Origin::Addon{id:engine} if matches!(engine.as_str(),"remote"|"discord"));
                let shared = guest
                    || matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server");
                if guest {
                    rows.retain(|(i, _)| {
                        self.index.privacy.level(&self.index.locations[*i]) == Visibility::Public
                    });
                } else if shared {
                    rows.retain(|(i, _)| self.index.privacy.shared(&self.index.locations[*i]));
                }
                rows.retain(|(i, _)| self.index.permits(*i, limits));
                if filters.active() {
                    rows.retain(|(i, _)| filters.local(&self.index.library.tracks[*i]));
                }
                if let Some(skip) = skip {
                    rows.retain(|(i, _)| {
                        self.index.skipped.contains(&self.index.locations[*i].id) == skip
                    });
                }
                Ok(json!(Page {
                    did_you_mean: if shared { None } else { did_you_mean },
                    total: rows.len(),
                    songs: rows
                        .into_iter()
                        .skip(offset)
                        .take(limit)
                        .map(|(i, score)| {
                            let mut row = self.index.row(i);
                            if shared {
                                row.path.clear();
                            }
                            if score.fuzzy() {
                                row.matched = Match::Fuzzy;
                            }
                            row
                        })
                        .collect()
                }))
            }
            "song" | "partner_song" => {
                let partner = req.method == "partner_song";
                if partner
                    && !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server")
                {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Server can request a partner song.",
                    ));
                }
                let stream = !partner
                    && p["_stream"] == true
                    && matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server");
                let controller = p["controller"] == true
                    && matches!(&req.origin,Origin::Engine{engine}|Origin::Addon{id:engine} if engine.as_str()=="remote");
                let SongParams { id } = parse(p)?;
                // Audio editors can only open verified local copies in the active paired catalog.
                let editor = matches!(&req.origin, Origin::Addon {id} | Origin::Engine {engine:id} if matches!(id.as_str(), "lab" | "dj"));
                let planner =
                    matches!(&req.origin, Origin::Engine { engine } if engine.as_str() == "dj.ai");
                if (matches!(req.origin, Origin::LocalUi) || editor || planner)
                    && let Some(mut row) = self.paired.song(&id)
                {
                    if editor && self.catalog_denied {
                        return Err(ratings::denied());
                    }
                    if editor && let Some(path) = self.offline.saved_path(ctx, &id) {
                        row["path"] = json!(path);
                    }
                    return Ok(row);
                }
                let i = self.index.lookup(&id)?;
                let l = &self.index.locations[i];
                if !self.index.permits(i, limits) {
                    return Err(ratings::denied());
                }
                if partner && self.index.privacy.level(l) != Visibility::Public {
                    return Err(missing());
                }
                if matches!(&req.origin,Origin::Engine{engine}|Origin::Addon{id:engine} if matches!(engine.as_str(),"remote"|"discord"))
                {
                    if !self.index.privacy.shared(l)
                        || (!controller && self.index.privacy.level(l) != Visibility::Public)
                    {
                        return Err(missing());
                    }
                    let row = self.index.row(i);
                    return Ok(json!({"id":row.id,"title":row.title,"tags":{"artist":row.artist}}));
                }
                // Server uses song for both paired-device existence checks and streaming.
                if matches!(&req.origin, Origin::Engine{engine} if engine.as_str()=="server")
                    && !self.index.privacy.shared(l)
                {
                    return Err(missing());
                }
                if stream {
                    return Ok(json!({"id":l.id,"title":self.index.library.tracks[i].title,
                        "artist":search::track_columns::cell(&self.index.library.tracks[i], "artist"),
                        "path":l.root.join(&l.relative),"size":l.size}));
                }
                let mut result = if matches!(req.origin, Origin::LocalUi) {
                    metadata::indexed(&self.index.library.tracks[i].preparation)
                } else {
                    metadata::read(&l.root, &l.relative).map_err(|_| failed())?
                };
                let row = self.index.row(i);
                result["id"] = json!(row.id);
                result["title"] = json!(row.title);
                result["rating"] = json!(row.rating);
                result["rating_source"] = json!(row.rating_source);
                result["analysis_error"] = json!(row.analysis_error);
                result["analysis_error_code"] = json!(row.analysis_error_code);
                result["path"] = json!(row.path);
                result["size"] = json!(row.size);
                self.overrides.detail(&id, &mut result);
                if matches!(&req.origin,Origin::Engine{engine:id}|Origin::Addon{id} if id.as_str()=="dj")
                {
                    result["lab_stems"] = json!(lab_parts::saved(ctx, l));
                }
                Ok(result)
            }
            "artwork" => {
                let Artwork { id, size } = parse(p)?;
                let i = self.index.lookup(&id)?;
                if !self.index.permits(i, limits) {
                    return Err(ratings::denied());
                }
                if matches!(&req.origin,Origin::Engine{engine}|Origin::Addon{id:engine} if matches!(engine.as_str(),"server"|"remote"|"discord"))
                    && !self.index.privacy.shared(&self.index.locations[i])
                {
                    return Err(missing());
                }
                if !(1..=1024).contains(&size) {
                    return Err(bad());
                }
                let track = &self.index.library.tracks[i];
                let key = track
                    .preparation
                    .extensions
                    .get("artwork_id")
                    .and_then(Value::as_str)
                    .ok_or_else(missing)?;
                let bytes = data::artwork::read(&self.index.locations[i].root, key)
                    .map_err(|_| failed())?
                    .ok_or_else(missing)?;
                thumbnail(bytes, size)
            }
            "set_tags" => {
                let SetTags { id, tags, filename } = parse(p)?;
                let i = self.index.lookup(&id)?;
                let renamed = if let Some(filename) = filename {
                    if !matches!(req.origin, Origin::LocalUi) {
                        return Err(bad());
                    }
                    metadata::apply_tags(&mut data::Preparation::default(), &tags)
                        .map_err(|_| bad())?;
                    self.rename_local(ctx, i, &filename).await?
                } else {
                    None
                };
                if tags != json!({}) {
                    let l = &self.index.locations[i];
                    if metadata::set_tags(&l.root, &l.relative, tags.clone()).is_err() {
                        if let Some(job) = renamed
                            && self
                                .undo_job(ctx, Some(&job))
                                .await
                                .ok()
                                .flatten()
                                .is_none_or(|r| r["undone"] != 1)
                        {
                            return Err(ApiError::new(
                                ErrorCode::Failed,
                                "Tags could not be saved. Check the renamed file before retrying.",
                            ));
                        }
                        return Err(bad());
                    }
                    self.overrides.update(ctx, &id, &tags, true)?;
                }
                self.dj_refresh(i, ctx)?;
                Ok(Value::Null)
            }
            "set_cues" | "add_cue" => {
                let SetCues { id, cues } = parse(p)?;
                let i = self.index.lookup(&id)?;
                let l = &self.index.locations[i];
                let write = if req.method == "add_cue" {
                    metadata::add_cue
                } else {
                    metadata::set_cues
                };
                write(&l.root, &l.relative, cues).map_err(|_| bad())?;
                self.dj_refresh(i, ctx)?;
                Ok(Value::Null)
            }
            _ => Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Unknown library method.",
            )),
        }
    }
}
fn thumbnail(bytes: Vec<u8>, size: u32) -> Result<Value, ApiError> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(failed());
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| failed())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| failed())?.thumbnail(size, size);
    let mut out = Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|_| failed())?;
    Ok(json!(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(out.into_inner())
    )))
}
fn addon_doc(name: &str) -> Option<AddonDoc> {
    use schemars::schema_for;
    let (params, reply, params_example, reply_example) = match name {
        "stats" => (
            json!({"type":"object","additionalProperties":false}),
            json!(schema_for!(Stats)),
            json!({}),
            json!({"devices":0,"analysed":0,"waiting":1,"folders":1,"songs":1,"total_size":16044,"last_scan":null}),
        ),
        "songs" => (
            json!(schema_for!(Songs)),
            json!(schema_for!(Page)),
            json!({"offset":0,"limit":10}),
            json!({"did_you_mean":null,"total":1,"songs":[{"artist":null,"bpm":null,"key":null,"energy":null,"cues":0,"cues_yours":false,"analysis":"waiting","on":[],"art":null,"match":"exact","id":"example","title":"Example","path":"Example.wav","size":16044}]}),
        ),
        "song" => (
            json!(schema_for!(SongParams)),
            json!(schema_for!(Song)),
            json!({"id":"example"}),
            json!({"id":"example","title":"Example","path":"Example.wav","size":16044,"tags":{},"cues":[],"preparation":{"bpm":null,"key":null,"cue_in":0,"cue_out":null}}),
        ),
        "artwork" => (
            json!(schema_for!(Artwork)),
            json!({"type":"string","pattern":"^data:image/png;base64,"}),
            json!({"id":"example","size":64}),
            json!(
                "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
            ),
        ),
        _ => return None,
    };
    Some(AddonDoc {
        params,
        reply,
        params_example,
        reply_example,
    })
}

#[async_trait]
impl Engine for LibraryEngine {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "library".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "features",
                "set_rating",
                "ratings_summary",
                "unrated",
                "stem_source",
                "register_stems",
                "cue_suggestions",
                "cue_suggestions_summary",
                "cue_suggestion_answer",
                "cue_suggestion_undo",
                "cue_learning",
                "cue_share",
                "cue_receive",
                "dj_scan",
                "dj_sources",
                "dj_import_plan",
                "dj_import",
                "dj_conflicts",
                "dj_resolve",
                "dj_import_undo",
                "possible_duplicates",
                "song_versions",
                "organize_status",
                "organize_run",
                "organize_undo",
                "organize_step",
                "tag_proposals",
                "tag_apply",
                "organize_rules",
                "set_organize_rules",
                "spoken_review",
                "organize_preview",
                "organize_plan",
                "source_matches",
                "wanted",
                "receive_download",
                "backup_status",
                "backup_page",
                "backup_apply",
                "backup_match",
                "backup_item",
                "cleanup_candidates",
                "cleanup_preview",
                "cleanup_remove",
                "inbox_update",
                "connect_share",
                "home",
                "set_home",
                "find_music",
                "browse",
                "add_folder",
                "remove_folder",
                "folders",
                "station_genres",
                "folder_visibility",
                "match",
                "ids_for_paths",
                "rescan",
                "scan_cancel",
                "scheduled_scan",
                "scan_schedule",
                "set_scan_schedule",
                "scans",
                "book_roots",
                "scan_apply",
                "skipped",
                "set_skip",
                "songs",
                "songs_by_ids",
                "auto_page",
                "partner_song",
                "partner_summary",
                "partner_catalog",
                "circle_catalog",
                "circle_tracks",
                "circle_matches",
                "share_catalog",
                "song",
                "default_visibility",
                "playlist_visibility",
                "set_default_visibility",
                "playlist_access",
                "visibility_summary",
                "visibility_default",
                "set_visibility",
                "set_visibility_default",
                "set_tags",
                "set_cues",
                "add_cue",
                "artwork",
                "stats",
                "download_playlist",
                "download_batch_resolved",
                "download",
                "downloads",
                "remove_download",
                "download_path",
                "download_finished",
                "attach_catalog",
                "publish_copies",
                "publish_catalog",
                "sync_catalog",
                "cached_catalog",
                "register_upload",
                "forget_upload",
                "book_ratings",
                "advisory_candidates",
                "apply_advisories",
                "has_songs",
                "apply_analysis",
                "undo_analysis",
            ]
            .into_iter()
            .map(|name| {
                let mut spec = MethodSpec::local(name);
                if matches!(name, "stem_source" | "register_stems") {
                    spec.allowed = vec![OriginKind::Engine, OriginKind::Addon];
                    spec.permission = Some("library.read".into());
                    spec.addon_doc = Some(AddonDoc {
                        params: json!({"type":"object","required":["id"]}),
                        reply: json!({"type":"object"}),
                        params_example: json!({"id":"example"}),
                        reply_example: json!({}),
                    });
                }
                if let Some(doc) = addon_doc(name) {
                    spec.allowed.push(OriginKind::Addon);
                    spec.permission = Some("library.read".into());
                    spec.addon_doc = Some(doc);
                }
                if matches!(
                    name,
                    "song"
                        | "stats"
                        | "songs_by_ids"
                        | "folders"
                        | "songs"
                        | "artwork"
                        | "home"
                        | "set_home"
                        | "add_folder"
                        | "remove_folder"
                        | "rescan"
                ) {
                    spec.allowed.push(OriginKind::Engine);
                }
                if matches!(name, "apply_analysis" | "undo_analysis") {
                    spec.allowed = vec![OriginKind::Engine];
                    spec.timeout_ms = 120_000;
                }
                if matches!(
                    name,
                    "cue_learning"
                        | "cue_share"
                        | "cue_receive"
                        | "download_path"
                        | "download_batch_resolved"
                        | "download_finished"
                        | "attach_catalog"
                        | "publish_copies"
                        | "publish_catalog"
                        | "book_roots"
                        | "book_ratings"
                        | "advisory_candidates"
                        | "apply_advisories"
                        | "has_songs"
                        | "source_matches"
                        | "register_upload"
                        | "forget_upload"
                        | "skipped"
                        | "playlist_access"
                        | "partner_song"
                        | "partner_summary"
                        | "partner_catalog"
                        | "circle_catalog"
                        | "circle_tracks"
                        | "circle_matches"
                        | "share_catalog"
                        | "scan_apply"
                        | "match"
                        | "ids_for_paths"
                ) {
                    spec.allowed = vec![OriginKind::Engine];
                }
                if name == "organize_step" {
                    spec.allowed = vec![OriginKind::Engine];
                    spec.timeout_ms = 600000;
                }
                if matches!(
                    name,
                    "inbox_update"
                        | "scheduled_scan"
                        | "backup_item"
                        | "backup_match"
                        | "backup_apply"
                        | "backup_page"
                ) {
                    spec.allowed = vec![OriginKind::Engine];
                    spec.timeout_ms = 120000;
                }
                if matches!(
                    name,
                    "organize_preview" | "organize_plan" | "organize_undo" | "set_organize_rules"
                ) {
                    spec.timeout_ms = 300000;
                }
                if matches!(
                    name,
                    "receive_download" | "cleanup_preview" | "cleanup_remove"
                ) {
                    spec.timeout_ms = 120000;
                }
                if name.starts_with("dj_") {
                    spec.timeout_ms = 600000;
                    spec.allowed = vec![OriginKind::LocalUi];
                }
                if name == "find_music" {
                    spec.timeout_ms = 60_000;
                }
                if name == "sync_catalog" {
                    spec.timeout_ms = 300_000
                }
                spec
            })
            .collect(),
            topics: vec![
                "library.dj_import".into(),
                "library.cue_suggestions".into(),
                "library.organize".into(),
                "library.scan".into(),
                "library.changed".into(),
                "library.catalog".into(),
                "library.download".into(),
                "library.backup".into(),
                "library.playlist_download".into(),
            ],
            module: Some("library".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        #[cfg(not(test))]
        data::coordination::set_profile(ctx.data_dir()).map_err(|_| failed())?;
        self.offline = offline::Offline::load(&ctx);
        self.listen_checkouts(&ctx);
        self.start_books(&ctx).await?;
        self.overrides = tag_policy::Tags::load(&ctx)?;
        self.index.privacy = visibility::Policy::load(&ctx)?;
        let settings = ctx.settings().get();
        if let Some(ids) = settings.get("skipped") {
            self.index.skipped = parse(ids.clone())?;
        }
        if let Some(paths) = settings.get("folders") {
            let mut changed = false;
            for path in parse::<Vec<String>>(paths.clone())? {
                let original = path.clone();
                let path = network::mapped(path);
                #[cfg(windows)]
                network::reconnect(&path);
                let root = PathBuf::from(&path);
                if !root.is_absolute() {
                    return Err(bad());
                }
                changed |= original != path;
                self.folders.insert(root, path);
            }
            if changed {
                self.save(&ctx)?;
            }
        }
        self.restore_scan(&ctx).await;
        self.start_schedule(&ctx);
        self.start_inbox(&ctx);
        self.backup.start(ctx);
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match self.run(req, ctx).await {
            Ok(value) => Outcome::Ok(value),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        if let Some(t) = self.sort_task.take() {
            t.abort()
        }
        self.inbox.abort_all();
        self.backup.stop();
        self.offline.stop();
        if let Some(task) = self.comparison.take() {
            task.abort()
        }
        if let Some(job) = self.refresh.take() {
            job.abort()
        }
        self.book_listener.abort_all();
        self.analysis_locks.clear();
        self.scans = Default::default();
    }
}
#[cfg(test)]
mod tests;
