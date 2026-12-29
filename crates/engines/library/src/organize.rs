//! Host-only sorting. Dry runs retain a single immutable plan and never edit audio.
use super::*;
use layout::{KINDS, error};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
type R<T> = Result<T, ApiError>;
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Move {
    pub id: String,
    #[serde(default)]
    pub copy: bool,
    pub root: PathBuf,
    pub from: PathBuf,
    pub destination: PathBuf,
    pub to: PathBuf,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Plan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bulk: Option<HashMap<String, Edit>>,
    pub job: String,
    pub moves: Vec<Move>,
    pub kind: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Edit {
    pub before: Value,
    pub after: Value,
    pub raw: Value,
}
#[derive(Default)]
struct Summary {
    moves: Vec<Move>,
    conflicts: usize,
    unchanged: usize,
    unknown: usize,
    skipped: usize,
    reserved: HashSet<String>,
    examples: Vec<Value>,
}

fn folder(raw: &str) -> R<PathBuf> {
    let raw = network::mapped(raw.into());
    let path = Path::new(&raw);
    if !path.is_absolute() || !path.is_dir() {
        return Err(error("Choose an existing folder or mounted share."));
    }
    path.canonicalize().map_err(|_| missing())
}

pub(super) fn kind(track: &data::Track) -> &'static str {
    let ext = track
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let category = track
        .preparation
        .extensions
        .get("media_kind")
        .and_then(Value::as_str);
    if matches!(ext.as_str(), "mp4" | "m4v" | "mkv" | "webm" | "mov")
        || matches!(category, Some("video" | "music_video"))
    {
        "videos"
    } else if matches!(category, Some("mix" | "mixes" | "dj_mix")) {
        "mixes"
    } else {
        "music"
    }
}
pub(super) fn tags(track: &data::Track) -> Value {
    let p = &track.preparation;
    let mut tags = json!({});
    for key in [
        "artist",
        "album_artist",
        "album",
        "track",
        "disc",
        "year",
        "version",
        "genre",
    ] {
        let field = match key {
            "track" => "track_number",
            "disc" => "disc_number",
            other => other,
        };
        if let Some(v) = p.extensions.get(field).or_else(|| p.extensions.get(key)) {
            tags[key] = v.clone()
        } else {
            tags[key] = json!(search::track_columns::cell(track, key));
        }
    }
    tags["title"] = json!(track.title);
    if tags["genre"].is_null() {
        tags["genre"] = json!(data::genres::values(p).first())
    }
    tags
}
fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

impl Summary {
    fn add(
        &mut self,
        mut entry: Move,
        tags: &Value,
        pattern: &str,
        group: bool,
        mode: &str,
        edits: Value,
    ) -> R<()> {
        let ext = if group {
            ""
        } else {
            entry
                .from
                .extension()
                .and_then(|s| s.to_str())
                .ok_or_else(bad)?
        };
        let bulk = mode.starts_with("bulk_");
        let mode = mode.strip_prefix("bulk_").unwrap_or(mode);
        let mut adjusted = tags.clone();
        let mut changes = Vec::new();
        if let Some(fields) = edits.as_object() {
            for (k, v) in fields {
                changes.push(json!({"field":k,"from":tags[k],"to":v}));
                adjusted[k] = v.clone()
            }
        }
        let (mut wanted, unknown) = layout::render(pattern, &adjusted, ext)?;
        if mode == "leave" || mode == "rename" {
            entry.destination = entry.root.clone();
            wanted = if mode == "leave" {
                entry.from.clone()
            } else {
                entry
                    .from
                    .with_file_name(wanted.file_name().ok_or_else(bad)?)
            };
        }
        if mode == "folders" {
            wanted.set_file_name(entry.from.file_name().ok_or_else(bad)?);
        }
        self.unknown += unknown;
        let source = entry.root.join(&entry.from);
        let target = entry.destination.join(&wanted);
        let example = |to: &Path| json!({"from":entry.from,"to":to,"from_path":source,"to_path":to,"tag_changes":changes});
        if source == target {
            if self.examples.len() < 100 {
                self.examples.push(example(&source));
            }
            if bulk && !changes.is_empty() {
                entry.to = entry.from.clone();
                self.moves.push(entry);
                return Ok(());
            }
            self.unchanged += 1;
            return Ok(());
        }
        let conflict =
            target.try_exists().map_err(|_| failed())? || self.reserved.contains(&key(&target));
        entry.to = wanted.clone();
        if conflict {
            self.conflicts += 1;
            if !group {
                entry.to = data::import_organize::free_path(&entry.destination, &wanted);
            }
            let mut count = 2;
            while self
                .reserved
                .contains(&key(&entry.destination.join(&entry.to)))
                || entry
                    .destination
                    .join(&entry.to)
                    .try_exists()
                    .map_err(|_| failed())?
            {
                let stem = wanted
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or_else(bad)?;
                entry.to = if group {
                    let folder = wanted
                        .file_name()
                        .and_then(|s| s.to_str())
                        .ok_or_else(bad)?;
                    wanted.with_file_name(format!("{folder} ({count})"))
                } else {
                    wanted.with_file_name(format!("{stem} ({count}).{ext}"))
                };
                count += 1;
            }
        }
        if entry.to.to_string_lossy().chars().count() > 240
            || entry
                .to
                .file_name()
                .is_none_or(|v| v.to_string_lossy().chars().count() > 120)
        {
            self.skipped += 1;
            return Ok(());
        }
        self.reserved
            .insert(key(&entry.destination.join(&entry.to)));
        if self.examples.len() < 100 {
            self.examples
                .push(example(&entry.destination.join(&entry.to)));
        }
        self.moves.push(entry);
        Ok(())
    }
}

impl LibraryEngine {
    fn set_rules(&mut self, ctx: &Ctx, p: Value) -> R<Value> {
        let mut settings = ctx.settings().get();
        let mut known = layout::rules(&settings);
        let mut folders = self.folders.clone();
        for (kind, patch) in p.as_object().ok_or_else(bad)? {
            if !KINDS.contains(&kind.as_str()) {
                return Err(error("Choose music, videos, mixes or books."));
            }
            for (k, v) in patch.as_object().ok_or_else(bad)? {
                match k.as_str() {
                    "root" if v.is_null() => (),
                    "root" => {
                        let path = v.as_str().ok_or_else(bad)?;
                        let root = folder(path)?;
                        if folders
                            .keys()
                            .any(|f| f != &root && (f.starts_with(&root) || root.starts_with(f)))
                        {
                            return Err(error(
                                "Use a separate root outside existing library folders.",
                            ));
                        }
                        if kind != "books" {
                            if self.book_roots.contains(&root) {
                                return Err(error("Use a music folder outside Bookshelf."));
                            }
                            folders.entry(root).or_insert_with(|| path.to_string());
                        }
                    }
                    "mode" if matches!(v.as_str(), Some("leave" | "sort" | "rename" | "copy")) => {}
                    "tags" if matches!(v.as_str(), Some("library" | "write" | "ask")) => (),
                    "artwork" if matches!(v.as_str(), Some("keep" | "add_missing" | "replace")) => {
                    }
                    "on" | "fix_case" | "strip_junk" | "fill_missing" if v.is_boolean() => (),
                    "pattern" => layout::check(v.as_str().ok_or_else(bad)?)?,
                    _ => return Err(bad()),
                }
                known[kind][k] = v.clone();
            }
            settings["organize_rules"][kind] = known[kind].clone();
        }
        settings["folders"] = json!(folders.values().collect::<Vec<_>>());
        ctx.settings().set(settings)?;
        self.folders = folders;
        self.organize_plan = None;
        Ok(known)
    }

    fn bulk_plan(&mut self, p: &Value) -> R<Value> {
        let ids: HashSet<String> = parse(p["ids"].clone())?;
        if !(1..=100).contains(&ids.len()) {
            return Err(bad());
        }
        let mut edit = p["edit"].as_object().ok_or_else(bad)?.clone();
        for (key, value) in &mut edit {
            let text = value.as_str().ok_or_else(bad)?.trim();
            if text.is_empty()
                || text.len() > 256
                || text.chars().any(char::is_control)
                || !match key.as_str() {
                    "artist" | "album" | "genre" => true,
                    "media_kind" => matches!(text, "music" | "audiobook" | "speech"),
                    _ => false,
                }
            {
                return Err(bad());
            }
            *value = json!(text);
        }
        let name = match p.get("rename") {
            Some(v) => v
                .as_str()
                .filter(|x| matches!(*x, "{artist} - {title}" | "{title}"))
                .ok_or_else(bad)?,
            None => "{title}",
        };
        let (dest, pattern, mode) = if let Some(sort) = p.get("sort") {
            let folders = sort
                .as_str()
                .filter(|x| {
                    matches!(
                        *x,
                        "{artist}/{album}" | "{artist}" | "{genre}/{artist}" | "{type}/{artist}"
                    )
                })
                .ok_or_else(bad)?;
            let root = folder(p["root"].as_str().ok_or_else(bad)?)?;
            if !self.folders.contains_key(&root) || self.book_roots.contains(&root) {
                return Err(error("Choose a Library folder."));
            }
            (
                Some(root),
                format!("{}/{name}", folders.replace("{type}", "{kind}")),
                if p.get("rename").is_some() {
                    "bulk_sort"
                } else {
                    "bulk_folders"
                },
            )
        } else {
            if p.get("root").is_some() || (edit.is_empty() && p.get("rename").is_none()) {
                return Err(bad());
            }
            (
                None,
                name.into(),
                if p.get("rename").is_some() {
                    "bulk_rename"
                } else {
                    "bulk_leave"
                },
            )
        };
        let mut summary = Summary::default();
        let mut bulk = HashMap::new();
        let mut ids = ids.into_iter().collect::<Vec<_>>();
        ids.sort();
        for id in ids {
            let i = self.index.lookup(&id)?;
            let loc = &self.index.locations[i];
            let track = &self.index.library.tracks[i];
            let destination = dest.as_ref().unwrap_or(&loc.root);
            let media = data::media_kind::kind(&track.path, &track.preparation).id();
            if loc.root != loc.folder
                || !self.folders.contains_key(&loc.root)
                || self.book_roots.contains(&loc.root)
                || !self.index.privacy.keeps_audience(loc, destination)
                || data::song_registry::registered_id(&track.preparation).is_some()
                || kind(track) != "music"
                || media == "podcast"
                || (track
                    .path
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("m4b"))
                    && edit.get("media_kind").is_some_and(|v| v != "audiobook"))
            {
                summary.skipped += 1;
                continue;
            }
            let mut prior = tags(track);
            prior["media_kind"] = json!(media);
            prior["kind"] = edit
                .get("media_kind")
                .cloned()
                .unwrap_or_else(|| json!(media));
            let mut changes = json!({});
            let before = self.overrides.current(&id);
            let mut after = before.clone();
            let mut raw = json!({});
            for (k, v) in &edit {
                if prior[k] != *v {
                    changes[k] = v.clone();
                    raw[k] = json!(track.preparation.extensions.get(k));
                    after[k] = json!({"set_by":"manual","value":v});
                }
            }
            if after != before {
                bulk.insert(id.clone(), Edit { before, after, raw });
            }
            summary.add(
                Move {
                    id,
                    copy: false,
                    root: loc.root.clone(),
                    from: loc.relative.clone(),
                    destination: destination.clone(),
                    to: PathBuf::new(),
                    bytes: loc.size,
                    modified: loc.modified,
                },
                &prior,
                &pattern,
                false,
                mode,
                changes,
            )?;
        }
        let job = data::coordination::token();
        for row in &mut summary.examples {
            row["from"] = row["from_path"].take();
            row["to"] = row["to_path"].take();
        }
        let result = json!({"bulk_edit":true,"job":job,"moves":summary.moves.len(),"examples":summary.examples,"conflicts":summary.conflicts,"unchanged":summary.unchanged,"skipped":summary.skipped});
        self.organize_plan = Some(Plan {
            bulk: Some(bulk),
            job,
            moves: summary.moves,
            kind: "music".into(),
        });
        Ok(result)
    }

    pub(super) async fn organize(&mut self, c: &Ctx, m: &str, p: Value) -> R<Value> {
        let settings = c.settings().get();
        let rules = layout::rules(&settings);
        match m {
            "organize_rules" => return Ok(rules),
            "set_organize_rules" => return self.set_rules(c, p),
            "organize_preview" | "organize_plan" => (),
            _ => return Err(bad()),
        }
        if p.get("edit").is_some() || p.get("sort").is_some() || p.get("rename").is_some() {
            if m != "organize_plan" || p["kind"] != "music" || p["scope"] != "ids" {
                return Err(bad());
            }
            return self.bulk_plan(&p);
        }
        let category = p["kind"]
            .as_str()
            .filter(|s| KINDS.contains(s))
            .ok_or_else(bad)?;
        let mut effective = rules[category].clone();
        let preview = m == "organize_preview";
        let analysed = !preview && category == "music" && p["scope"] == "analysed";
        if analysed && !matches!(p["mode"].as_str(), Some("rename" | "sort")) {
            return Err(bad());
        }
        if preview || analysed {
            for key in ["strip_junk", "fix_case", "fill_missing"] {
                if let Some(v) = p.get(key) {
                    effective[key] = json!(v.as_bool().ok_or_else(bad)?);
                }
            }
            if let Some(tags) = p.get("tags")
                && !matches!(tags.as_str(), Some("library" | "write" | "ask"))
            {
                return Err(bad());
            }
        }
        let rule = &effective;
        let mode = if preview || analysed {
            p.get("mode").unwrap_or(&rule["mode"])
        } else {
            &rule["mode"]
        };
        let mode = mode
            .as_str()
            .filter(|s| matches!(*s, "sort" | "copy" | "rename" | "leave"))
            .ok_or_else(bad)?;
        let pattern = if preview || analysed {
            p.get("pattern")
                .unwrap_or(&rule["pattern"])
                .as_str()
                .ok_or_else(bad)?
        } else {
            rule["pattern"].as_str().ok_or_else(bad)?
        };
        layout::check(pattern)?;
        let limit = if preview {
            p["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize
        } else {
            usize::MAX
        };
        let scope = if preview {
            "all"
        } else {
            p["scope"].as_str().ok_or_else(bad)?
        };
        let mut selected = None;
        let ids: HashSet<String> = match scope {
            "all" => HashSet::new(),
            "analysed" if analysed => HashSet::new(),
            "folder" => {
                selected = Some(folder(p["folder"].as_str().ok_or_else(bad)?)?);
                HashSet::new()
            }
            "ids" => parse(p["ids"].clone())?,
            _ => return Err(bad()),
        };
        let requested = if preview {
            p.get("root").unwrap_or(&rule["root"])
        } else {
            &rule["root"]
        };
        if !requested.is_null() && !requested.is_string() {
            return Err(bad());
        }
        let dest =
            if matches!(mode, "leave" | "rename") || (category == "books" && requested.is_null()) {
                None
            } else {
                requested
                    .as_str()
                    .or_else(|| settings["home"].as_str())
                    .or_else(|| settings["folders"][0].as_str())
                    .map(folder)
                    .transpose()?
            };
        let mut summary = Summary::default();
        if category == "books" {
            if !preview
                && let Some(target) = &dest
                && !self.book_roots.contains(target)
            {
                return Err(error(
                    "Add the destination folder to Bookshelf before sorting books.",
                ));
            }
            let mut offset = 0;
            loop {
                let page = match c
                    .ask("bookshelf", "organize_sources", json!({"offset":offset}))
                    .await
                {
                    Outcome::Ok(v) => v,
                    Outcome::Error(e) => return Err(e),
                };
                summary.skipped += page["skipped"].as_u64().unwrap_or_default() as usize;
                for book in page["items"].as_array().ok_or_else(bad)? {
                    let id = book["id"].as_str().ok_or_else(bad)?;
                    let root: PathBuf = parse(book["root"].clone())?;
                    if (scope == "ids" && !ids.contains(id))
                        || selected.as_ref().is_some_and(|s| s != &root)
                    {
                        continue;
                    }
                    if !preview && mode != "leave" && book["transfer"] != true {
                        summary.skipped += 1;
                        continue;
                    }
                    let entry = Move {
                        id: id.into(),
                        copy: mode == "copy",
                        destination: dest.clone().unwrap_or_else(|| root.clone()),
                        root,
                        from: parse(book["from"].clone())?,
                        to: PathBuf::new(),
                        bytes: book["bytes"].as_u64().ok_or_else(bad)?,
                        modified: None,
                    };
                    summary.add(
                        entry,
                        &book["tags"],
                        pattern,
                        book["group"] == true,
                        mode,
                        Value::Null,
                    )?;
                    if summary.moves.len() + summary.unchanged >= limit {
                        break;
                    }
                }
                let Some(next) = page["next"].as_u64() else {
                    break;
                };
                if summary.moves.len() + summary.unchanged >= limit {
                    break;
                }
                if next <= offset {
                    return Err(bad());
                }
                offset = next;
            }
        } else {
            for (loc, track) in self.index.locations.iter().zip(&self.index.library.tracks) {
                if kind(track) != category
                    || (analysed
                        && !matches!(
                            analysis::state(&track.preparation),
                            Analysis::Done | Analysis::Yours | Analysis::NewCues
                        ))
                    || (scope == "ids" && !ids.contains(&loc.id))
                    || selected.as_ref().is_some_and(|s| s != &loc.folder)
                {
                    continue;
                }
                if !self
                    .index
                    .privacy
                    .keeps_audience(loc, dest.as_deref().unwrap_or(&loc.folder))
                    || data::song_registry::registered_id(&track.preparation).is_some()
                    || !data::media_kind::is_music(&track.path, &track.preparation)
                {
                    summary.skipped += 1;
                    continue;
                }
                let entry = Move {
                    id: loc.id.clone(),
                    copy: mode == "copy",
                    root: loc.root.clone(),
                    from: loc.relative.clone(),
                    destination: dest.clone().unwrap_or_else(|| loc.root.clone()),
                    to: PathBuf::new(),
                    bytes: loc.size,
                    modified: loc.modified,
                };
                summary.add(
                    entry,
                    &tags(track),
                    pattern,
                    false,
                    mode,
                    tag_policy::changes(track, rule, &Value::Null),
                )?;
                if summary.moves.len() + summary.unchanged >= limit {
                    break;
                }
            }
        }
        if preview {
            let examples = summary.examples;
            return Ok(
                json!({"examples":examples,"conflicts":summary.conflicts,"unknown_tags":summary.unknown,"skipped":summary.skipped}),
            );
        }

        let job = data::coordination::token();
        let bytes = summary.moves.iter().map(|e| e.bytes).sum::<u64>();
        let mut result = json!({"job":job,"moves":summary.moves.len(),"bytes":bytes,"unchanged":summary.unchanged,"conflicts":summary.conflicts,"skipped":summary.skipped});
        if analysed {
            result["examples"] = summary
                .moves
                .iter()
                .take(40)
                .map(|e| json!({"from":e.root.join(&e.from),"to":e.destination.join(&e.to)}))
                .collect();
            result["unknown_tags"] = json!(summary.unknown);
        }
        self.organize_plan = Some(Plan {
            bulk: None,
            job,
            moves: summary.moves,
            kind: category.into(),
        });
        Ok(result)
    }
}

// Compare only overlapping duration windows. No audio files are opened or changed.
pub(super) fn duplicates(index: &Index) -> Value {
    use super::visibility::audio_id::{AudioId, Match, match_audio};
    let mut candidates: Vec<_> = index
        .library
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            if kind(t) != "music" {
                return None;
            }
            let ext = &t.preparation.extensions;
            let id = parse::<AudioId>(ext.get("audio_id")?.clone()).ok()?;
            let length = id.duration_ms.checked_sub(id.leading_ms)?;
            Some((length, i, id, ext.get("audio_hash").and_then(Value::as_u64)))
        })
        .collect();
    candidates.sort_unstable_by_key(|x| x.0);
    let mut pairs = vec![];
    let mut first = 0;
    for (pos, (length, i, a, hash)) in candidates.iter().enumerate() {
        let window = 3000.max(length / 50);
        while length - candidates[first].0 > window {
            first += 1;
        }
        for (_, j, b, other) in &candidates[first..pos] {
            if hash
                .zip(*other)
                .is_some_and(|(x, y)| (x ^ y).count_ones() > 16)
            {
                continue;
            }
            let reason = match match_audio(a, b) {
                Match::None => continue,
                Match::Version => "Possible duplicate",
                Match::Recording => "Related recording",
            };
            let left = index.row(*j);
            let right = index.row(*i);
            pairs.push(json!({"reason":reason,"first":left.path,"second":right.path}));
            if pairs.len() == 200 {
                return json!({"checked":candidates.len(),"pairs":pairs,"limited":true});
            }
            break;
        }
    }
    json!({"checked":candidates.len(),"pairs":pairs,"limited":false})
}
