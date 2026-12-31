use super::*;
use data::{Preparation, preparation};

#[derive(serde::Deserialize)]
struct Apply {
    id: String,
    state: Analysis,
    analysis_error: Option<String>,
    analysis_error_code: Option<String>,
    #[serde(default)]
    fields: Value,
    #[serde(default)]
    restore_editor: bool,
    #[serde(default)]
    tags: Value,
    #[serde(default)]
    write_tags: bool,
    #[serde(default)]
    organize: bool,
    #[serde(skip)]
    destination: Option<PathBuf>,
}

pub(super) fn state(p: &Preparation) -> Analysis {
    p.extensions
        .get("genius_state")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or(Analysis::Waiting)
}

// A queued retry may fail after quick fields have already been published.
// Keep the last completed status distinct from the latest attempt.
fn previous(p: &Preparation) -> Option<Value> {
    p.extensions
        .get("genius_before_run")
        .filter(|s| matches!(s.as_str(), Some("done" | "yours" | "new_cues")))
        .cloned()
}
pub(super) fn reconcile_loaded(p: &mut Preparation) {
    if matches!(state(p), Analysis::Running) {
        let prior = previous(p).unwrap_or_else(|| json!("waiting"));
        p.extensions.insert("genius_state".into(), prior);
        p.extensions.remove("genius_before_run");
    }
}
pub(super) fn moved_id(p: &Preparation) -> Option<String> {
    let id = p.extensions.get("genius_song_id")?.as_str()?;
    let hash = id.strip_prefix("song_")?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
}

fn protected(p: &Preparation) -> bool {
    p.manual_override
        || p.analysis.as_ref().is_some_and(|a| a.reviewed)
        || p.extensions.get("grid_reviewed") == Some(&Value::Bool(true))
        || p.extensions
            .get(data::beat_timeline::FIELD)
            .is_some_and(|v| v["reviewed"] == true)
}

const TAGS: &[(&str, &str)] = &[
    ("artist", "artist"),
    ("title", "title"),
    ("album", "album"),
    ("album_artist", "album_artist"),
    ("track", "track_number"),
    ("version", "version"),
    ("genre", "genre"),
    ("year", "year"),
    ("mbid", "mbid"),
    ("artist_mbid", "artist_mbid"),
    ("release_mbid", "release_mbid"),
];

pub(super) fn snapshot(p: &Preparation) -> Value {
    Value::Object(
        TAGS.iter()
            .map(|(_, key)| {
                (
                    (*key).to_owned(),
                    p.extensions.get(*key).cloned().unwrap_or(Value::Null),
                )
            })
            .collect(),
    )
}

pub(super) fn restore_tags(
    source: &Path,
    root: &Path,
    relative: &Path,
    prior: &Value,
) -> Result<(), ApiError> {
    let (mut p, revision) = preparation::load_with_revision(source).map_err(|_| failed())?;
    for (_, key) in TAGS {
        if prior[*key].is_null() {
            p.extensions.remove(*key);
        } else {
            p.extensions.insert((*key).into(), prior[*key].clone());
        }
    }
    if p.source_sha256.is_some() {
        p.source_sha256 = Some(preparation::fingerprint(source).map_err(|_| failed())?);
    }
    preparation::save_if_unchanged(root, relative, &p, revision.as_deref()).map_err(|_| failed())
}

fn imported(p: &Preparation, field: &str) -> bool {
    let from = |k: &str| {
        p.extensions
            .get(&format!("{k}_source"))
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("import:"))
    };
    match field {
        "grid" => from("beat_offset") || from("bpm"),
        "beats" => from("beat_offset"),
        "key" => from("harmonic_key"),
        _ => from(field),
    }
}
fn merge(p: &mut Preparation, request: &Apply) -> Result<(), ApiError> {
    let mut saved = p
        .extensions
        .remove("genius")
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let lock = protected(p);
    if let Some(fields) = request.fields.as_object() {
        for (name, field) in fields {
            if request.restore_editor && saved[name]["editor"] == true {
                saved.as_object_mut().ok_or_else(bad)?.remove(name);
                match name.as_str() {
                    "energy" => {
                        for k in ["energy", "perceptual_energy", "energy_source"] {
                            p.extensions.remove(k);
                        }
                    }
                    "key" => p.harmonic_key = None,
                    "beat_offset" => p.beat_offset = None,
                    "bpm" => p.bpm = None,
                    _ => (),
                }
                if field.is_null() {
                    continue;
                }
            }
            let manual = field["source"] == "manual";
            if !manual
                && (imported(p, name)
                    || saved[name]["source"] == "manual"
                    || (lock
                        && matches!(
                            name.as_str(),
                            "grid" | "beat_offset" | "beats" | "bpm" | "key"
                        ))
                    || p.extensions
                        .get(&format!("{name}_source"))
                        .is_some_and(|s| s == "manual"))
            {
                continue;
            }
            let value = &field["value"];
            if value.is_null() {
                continue;
            }
            match name.as_str() {
                "grid" => {
                    if let Some(n) = value["bpm"].as_f64() {
                        p.bpm = Some(n);
                    }
                    if let Some(t) = value["beat_offset"].as_f64() {
                        p.beat_offset = Some(t);
                    }
                    if manual {
                        p.manual_override = true;
                    }
                }
                "bpm" if manual || saved["grid"]["source"] != "manual" => {
                    p.bpm = Some(value.as_f64().ok_or_else(bad)?)
                }
                "beat_offset" => p.beat_offset = Some(value.as_f64().ok_or_else(bad)?),
                "beats" if p.beat_offset.is_none() => p.beat_offset = value[0].as_f64(),
                "key" => {
                    p.harmonic_key = Some(value.as_str().ok_or_else(bad)?.to_owned());
                    if camelot(p).is_none() {
                        return Err(bad());
                    }
                }
                "sonic"
                    if !value.as_array().is_some_and(|v| {
                        v.len() == 12
                            && v.iter()
                                .all(|x| x.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)))
                    }) =>
                {
                    continue;
                }
                "audio_id" | "audio_hash" | "sonic" => {
                    p.extensions.insert(name.clone(), value.clone());
                }
                "energy" => {
                    let normalized = ((value.as_f64().ok_or_else(bad)? - 1.) / 9.).clamp(0., 1.);
                    p.extensions.insert("energy".into(), json!(normalized));
                    p.extensions
                        .insert("perceptual_energy".into(), json!(normalized));
                    p.extensions
                        .insert("energy_source".into(), field["source"].clone());
                }
                _ => (),
            }
            saved[name] = field.clone();
        }
    }
    for (name, key) in TAGS {
        if imported(p, key) {
            continue;
        }
        let value = &request.tags[*name];
        if let Some(s) = value.as_str().filter(|s| !s.is_empty()) {
            if s.len() > 4096 || s.chars().any(char::is_control) {
                return Err(bad());
            }
            p.extensions.insert((*key).into(), json!(s));
        } else if let Some(n) = value.as_u64() {
            p.extensions.insert((*key).into(), json!(n.to_string()));
        }
    }
    p.schema_version = Some(1);
    p.extensions.insert("genius".into(), saved);
    let mut next = json!(request.state);
    match request.state {
        Analysis::Running => {
            let prior = state(p);
            if matches!(prior, Analysis::Done | Analysis::Yours | Analysis::NewCues) {
                p.extensions
                    .insert("genius_before_run".into(), json!(prior));
            }
        }
        Analysis::Failed | Analysis::Waiting => {
            let prior = state(p);
            if let Some(previous) = previous(p) {
                next = previous
            } else if matches!(prior, Analysis::Done | Analysis::Yours | Analysis::NewCues) {
                next = json!(prior)
            }
            p.extensions.remove("genius_before_run");
        }
        _ => {
            p.extensions.remove("genius_before_run");
        }
    }
    if matches!(request.state, Analysis::Failed)
        || (matches!(request.state, Analysis::Waiting) && request.analysis_error_code.is_some())
    {
        let code = request.analysis_error_code.as_deref().unwrap_or("internal");
        if !matches!(
            code,
            "unreadable" | "decode" | "timeout" | "changed" | "internal"
        ) {
            return Err(bad());
        }
        let message = request
            .analysis_error
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Analysis could not finish. Try again.");
        p.extensions.insert("analysis_error".into(), json!(message));
        p.extensions
            .insert("analysis_error_code".into(), json!(code));
    } else if matches!(
        request.state,
        Analysis::Done | Analysis::Yours | Analysis::NewCues
    ) {
        p.extensions.remove("analysis_error");
        p.extensions.remove("analysis_error_code");
    }
    p.extensions.insert("genius_state".into(), next);
    p.validate().map_err(|_| bad())
}

fn apply(
    profile: &Path,
    root: &Path,
    relative: &Path,
    request: Apply,
) -> Result<PathBuf, ApiError> {
    data::storage::register(root);
    let original = root.join(relative);
    let (mut p, revision) = preparation::load_with_revision(&original).map_err(|_| failed())?;
    merge(&mut p, &request)?;
    let has_tags = request
        .tags
        .as_object()
        .is_some_and(|tags| !tags.is_empty());
    let write = request.write_tags && has_tags;
    let organize = request.destination.is_some();
    if (write || organize) && data::song_registry::registered_id(&p).is_some() {
        return Err(bad());
    }
    if write
        && let Some(hash) = &p.source_sha256
        && &preparation::fingerprint(&original).map_err(|_| failed())? != hash
    {
        return Err(ApiError::new(
            ErrorCode::Failed,
            "The file changed during analysis. Try again.",
        ));
    }
    let new = if write || organize {
        journal::apply(
            profile,
            root,
            relative,
            &request.tags,
            write,
            request.destination,
        )?
    } else {
        relative.to_owned()
    };
    let moved = new != relative;
    let mut save = || {
        let path = root.join(&new);
        if moved {
            if preparation::revision(&path).is_some() {
                return Err(failed());
            }
            p.extensions.remove("_amp_sync");
            p.extensions
                .insert("genius_song_id".into(), json!(request.id));
        }
        if write && p.source_sha256.is_some() {
            p.source_sha256 = Some(preparation::fingerprint(&path).map_err(|_| failed())?);
        }
        preparation::save_if_unchanged(
            root,
            &new,
            &p,
            if moved { None } else { revision.as_deref() },
        )
        .map_err(|_| failed())
    };
    if let Err(err) = save() {
        if moved || write {
            journal::undo(profile)?;
        }
        return Err(err);
    }
    Ok(new)
}

impl LibraryEngine {
    pub(super) async fn checkout(&mut self, id: &str, ctx: &Ctx) -> Result<Value, ApiError> {
        let i = self.index.lookup(id)?;
        let loc = &self.index.locations[i];
        let audio = loc.root.join(&loc.relative);
        // Genius dispatches one shared track at a time. Recover after a stopped worker.
        if self.analysis_locks.contains_key(id) {
            return Ok(json!({"checkout":"owned"}));
        }
        self.analysis_locks.clear();
        let claim = tokio::task::spawn_blocking(move || {
            let record = preparation::document(&audio).map_err(|_| failed())?;
            data::coordination::directory(record.parent().ok_or_else(failed)?)
                .map_err(|_| failed())?;
            let Some(lock) =
                data::coordination::Lock::try_acquire(&record.with_extension("genius"))
                    .map_err(|_| failed())?
            else {
                return Ok::<_, ApiError>(None);
            };
            let latest = preparation::load(&audio).map_err(|_| failed())?;
            Ok(Some((lock, latest)))
        })
        .await
        .map_err(|_| failed())??;
        let Some((lock, latest)) = claim else {
            return Ok(json!({"checkout":"busy"}));
        };
        let current = &mut self.index.library.tracks[i].preparation;
        if matches!(state(current), Analysis::Waiting | Analysis::Running)
            && matches!(
                state(&latest),
                Analysis::Done | Analysis::Yours | Analysis::NewCues
            )
        {
            let fields = latest.extensions.get("genius").cloned();
            *current = latest;
            self.refresh_tags(ctx, id)?;
            return Ok(json!({"checkout":"complete","fields":fields}));
        }
        self.analysis_locks.insert(id.to_owned(), lock);
        Ok(json!({"checkout":"owned"}))
    }

    pub(super) async fn analysis_request(
        &mut self,
        method: &str,
        params: Value,
        ctx: &Ctx,
    ) -> Result<Value, ApiError> {
        let profile = ctx.data_dir();
        let (i, new) = if method == "apply_analysis" {
            let raw: Apply = parse(params.clone())?;
            let i = self.index.lookup(&raw.id)?;
            let mut checked = self.index.library.tracks[i].preparation.clone();
            merge(&mut checked, &raw)?;
            // An offline volume may prevent saving the sidecar. Retain the
            // diagnostic in the local index even if the write below fails.
            if raw.analysis_error_code.is_some()
                && matches!(raw.state, Analysis::Failed | Analysis::Waiting)
                && raw
                    .fields
                    .as_object()
                    .is_none_or(|fields| fields.is_empty())
            {
                self.index.library.tracks[i].preparation = checked;
            }
            let identification = raw.tags.is_object()
                && raw
                    .fields
                    .as_object()
                    .is_none_or(|f| f.keys().all(|k| k == "tags"));
            let mut params = params;
            self.prepare_tags(ctx, &mut params)?;
            let mut request: Apply = parse(params)?;
            if request.organize && raw.tags.is_object() {
                let loc = &self.index.locations[i];
                let track = &self.index.library.tracks[i];
                let settings = ctx.settings().get();
                let rule = &layout::rules(&settings)[organize::kind(track)];
                let root = rule["root"].as_str().or_else(|| settings["home"].as_str());
                let local = root.is_none_or(|s| {
                    Path::new(&network::mapped(s.into()))
                        .canonicalize()
                        .ok()
                        .as_ref()
                        == Some(&loc.root)
                });
                if (local || rule["mode"] == "rename")
                    && self.index.privacy.shared(loc)
                    && !self.scans.running()
                {
                    let mut tags = organize::tags(track);
                    let edits = tag_policy::changes(track, rule, &raw.tags);
                    for (k, v) in edits.as_object().ok_or_else(bad)? {
                        if self.overrides.editable(&request.id, k) {
                            tags[k] = v.clone()
                        }
                    }
                    let ext = loc
                        .relative
                        .extension()
                        .and_then(|s| s.to_str())
                        .ok_or_else(bad)?;
                    let (wanted, _) =
                        layout::render(rule["pattern"].as_str().ok_or_else(bad)?, &tags, ext)?;
                    let path = if rule["mode"] == "rename" {
                        loc.relative
                            .with_file_name(wanted.file_name().ok_or_else(bad)?)
                    } else {
                        wanted
                    };
                    if path != loc.relative {
                        request.destination = Some(path)
                    }
                }
            }
            if identification && request.tags.is_null() && request.destination.is_none() {
                self.refresh_tags(ctx, &request.id)?;
                let loc = &self.index.locations[i];
                return Ok(
                    json!({"id":request.id,"path":loc.root.join(&loc.relative),"state":request.state}),
                );
            }
            let i = self.index.lookup(&request.id)?;
            let loc = &self.index.locations[i];
            let (root, rel) = (loc.root.clone(), loc.relative.clone());
            if (request.destination.is_some() || (request.write_tags && request.tags.is_object()))
                && !moves::inactive(ctx, &request.id, &root.join(&rel)).await?
            {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Wait for playback to stop before writing files.",
                ));
            }
            let new = tokio::task::spawn_blocking(move || apply(&profile, &root, &rel, request))
                .await
                .map_err(|_| failed())??;
            (i, new)
        } else {
            let (root, from, to) = tokio::task::spawn_blocking(move || journal::undo(&profile))
                .await
                .map_err(|_| failed())??;
            let i = self
                .index
                .locations
                .iter()
                .position(|l| l.root == root && l.relative == from)
                .ok_or_else(missing)?;
            (i, to)
        };
        let previous_rating = self.index.rating(i).0.to_owned();
        let loc = &mut self.index.locations[i];
        let moved = loc.relative != new;
        let path = loc.root.join(&new);
        let info = path.metadata().map_err(|_| missing())?;
        let track = &mut self.index.library.tracks[i];
        track.path = if loc.root == loc.folder {
            new.clone()
        } else {
            data::music_sources::relative(&loc.folder, &path).ok_or_else(failed)?
        };
        loc.relative = new;
        loc.size = info.len();
        loc.modified = info.modified().ok();
        track.preparation = preparation::load(&path).map_err(|_| failed())?;
        data::genres::read_embedded(&path, &mut track.preparation);
        track.title = track
            .preparation
            .extensions
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        self.overrides.overlay(&loc.id, track);
        if method == "apply_analysis" && matches!(state(&track.preparation), Analysis::Done) {
            cue_review::analyzed(ctx, &loc.id, &track.preparation)?;
        }
        self.index.docs[i] = search::document(track);
        let id = loc.id.clone();
        let state = state(&track.preparation);
        if moved {
            if method == "apply_analysis" {
                self.auto_sorted += 1;
            }
            self.cache_track(i);
            self.shared_order = None;
        } else {
            self.record_metadata(i, &previous_rating);
        }
        ctx.announce(
            "library.changed",
            Changed {
                added: vec![],
                removed: vec![],
                changed: vec![id.clone()],
            },
        );
        Ok(json!({"id":id,"path":path,"state":state}))
    }
}

#[test]
fn dj_preview_imported_fields_survive_genius_updates() {
    let mut p = Preparation {
        bpm: Some(120.),
        ..Default::default()
    };
    p.extensions
        .insert("bpm_source".into(), json!("import:mixxx"));
    p.manual_cues.push(preparation::Cue {
        id: "import:mixxx:hot:1".into(),
        seconds: 12.,
        number: Some(1),
        kind: "hot_cue".into(),
        ..Default::default()
    });
    let original = p.manual_cues.clone();
    let request=serde_json::from_value(json!({"id":"song","state":"done","fields":{"grid":{"value":{"bpm":90.}},"bpm":{"value":90.},"key":{"value":"8A"},"cues":{"value":[]}}})).unwrap();
    merge(&mut p, &request).unwrap();
    assert_eq!(p.bpm, Some(120.));
    assert_eq!(p.harmonic_key.as_deref(), Some("8A"));
    assert_eq!(p.manual_cues, original);
}

#[test]
fn sonic_is_preserved_across_deep_and_invalid_updates() {
    let mut p = Preparation::default();
    let descriptor = [0.25; 12];
    let update = |fields: Value| {
        serde_json::from_value::<Apply>(json!({"id":"song","state":"done","fields":fields}))
            .unwrap()
    };
    merge(
        &mut p,
        &update(json!({"sonic":{"source":"quick","value":descriptor}})),
    )
    .unwrap();
    for value in [
        json!([0.1]),
        json!([-1., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0.]),
        Value::Null,
    ] {
        merge(
            &mut p,
            &update(json!({"sonic":{"value":value},"energy":{"value":5.5}})),
        )
        .unwrap();
        assert_eq!(p.extensions["sonic"], json!(descriptor));
        assert_eq!(p.extensions["genius"]["sonic"]["value"], json!(descriptor));
        assert_eq!(p.extensions["energy"], json!(0.5));
    }
}
