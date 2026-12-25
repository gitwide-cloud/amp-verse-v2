//! DJ import changes only preparation fields, never the audio or source export.
use super::*;
use data::preparation;
use std::fs;

// Carry forward only decisions for the exact values the user has seen.
// Unanswered entries also guard a previously occupied slot that is now empty.
pub(super) type Answers = HashMap<String, HashMap<String, Value>>;
fn reviewed(previous: &Answers, conflicts: &[Value], replies: &[Value]) -> R<Answers> {
    let mut review = previous.clone();
    let mut incoming = HashMap::new();
    for item in replies {
        let key = (
            item["song"].as_str().ok_or_else(bad)?,
            item["field"].as_str().ok_or_else(bad)?,
        );
        if !matches!(item["choice"].as_str(), Some("keep_mine" | "replace"))
            || incoming.insert(key, item).is_some()
        {
            return Err(bad());
        }
    }
    for item in conflicts {
        let song = item["song"].as_str().ok_or_else(bad)?;
        let field = item["field"].as_str().ok_or_else(bad)?;
        let mut choice = item.clone();
        if let Some(reply) = incoming.get(&(song, field))
            && reply.get("mine") == item.get("mine")
            && reply.get("theirs") == item.get("theirs")
        {
            choice["choice"] = reply["choice"].clone();
        }
        review
            .entry(song.to_owned())
            .or_default()
            .insert(field.to_owned(), choice);
    }
    Ok(review)
}

fn manual_field(current: &Value, field: &str) -> bool {
    let manual = |key: &str| {
        current["genius"][key]["source"] == "manual" || current[format!("{key}_source")] == "manual"
    };
    manual(field)
        || match field {
            "bpm" | "beat_offset" => {
                manual("grid")
                    || current["grid_reviewed"] == true
                    || current[data::beat_timeline::FIELD]["reviewed"] == true
            }
            "harmonic_key" => manual("key"),
            _ => false,
        }
}

fn desired(
    row: &Value,
    include: &Value,
    current: &Value,
    choices: &Answers,
    policy: &str,
    conflicts: &mut Vec<Value>,
) -> R<Value> {
    let mut result = current.clone();
    let song = &row["id"];
    let source = format!("import:{}", row["app"].as_str().ok_or_else(bad)?);
    let mut accept = |field: &str, mine: &Value, theirs: &Value| {
        if mine == theirs {
            return false;
        }
        let decision = choices
            .get(song.as_str().unwrap_or_default())
            .and_then(|answers| answers.get(field));
        if policy == "replace"
            || ((mine.is_null() || mine == "")
                && decision.is_none()
                && !manual_field(current, field))
        {
            return true;
        }
        if policy == "ask" {
            if let Some(c) = decision
                && c["mine"] == *mine
                && c["theirs"] == *theirs
                && c["choice"].is_string()
            {
                return c["choice"] == "replace";
            }
            conflicts.push(json!({"song":song,"field":field,"mine":mine,"theirs":theirs}));
        }
        false
    };
    for (flag, field, value) in [
        ("bpm_key", "bpm", &row["bpm"]),
        ("bpm_key", "harmonic_key", &row["key"]),
        ("grids", "beat_offset", &row["grids"][0]),
        ("colors", "dj_color", &row["color"]),
        ("tags", "title", &row["title"]),
        ("tags", "artist", &row["artist"]),
    ] {
        if include[flag] == true
            && !value.is_null()
            && value != ""
            && accept(field, &current[field], value)
        {
            result[field] = value.clone();
            result[format!("{field}_source")] = json!(source);
            if field == "beat_offset" {
                result["dj_grid"] = row["grids"].clone();
            }
        }
    }
    for marker in row["cues"].as_array().ok_or_else(bad)? {
        let is_loop = marker["kind"] == "loop";
        if include[if is_loop { "loops" } else { "cues" }] != true {
            continue;
        }
        let number = marker["slot"].as_u64().filter(|n| (1..=128).contains(n));
        let position = marker["position"].as_f64().ok_or_else(bad)?;
        let id = format!(
            "{}:{}:{}",
            source,
            marker["kind"].as_str().ok_or_else(bad)?,
            number.map_or_else(|| format!("at-{position}"), |n| n.to_string())
        );
        let mut cue = json!({"id":id,"number":number,"label":marker["name"].as_str().unwrap_or(""),"seconds":position,"kind":if is_loop{"loop"}else{"hot_cue"},"import_kind":marker["kind"],"length":marker["length"],"set_by":source,"locked":true});
        if include["colors"] == true {
            cue["color"] = marker["color"].clone();
        }
        let matches = |c: &Value| c["id"] == id || number.is_some_and(|n| c["number"] == n);
        let manual = result["manual_cues"]
            .as_array()
            .unwrap()
            .iter()
            .position(matches);
        let auto = result["cues"].as_array().unwrap().iter().position(matches);
        if let Some(i) = manual.or(auto) {
            let mine = &result[if manual.is_some() {
                "manual_cues"
            } else {
                "cues"
            }][i];
            if number.is_none() {
                cue["number"] = mine["number"].clone();
            }
            if include["colors"] != true && mine.get("color").is_some() {
                cue["color"] = mine["color"].clone();
            }
            if !accept(&id, mine, &cue) {
                continue;
            }
            if manual.is_some() {
                result["manual_cues"][i] = cue;
                continue;
            }
            result["cues"].as_array_mut().unwrap().remove(i);
        } else if !accept(&id, &Value::Null, &cue) {
            continue;
        }
        result["manual_cues"].as_array_mut().unwrap().push(cue);
    }
    let mut p: data::Preparation = serde_json::from_value(result).map_err(|_| bad())?;
    preparation::assign_numbers(&mut p);
    if p.manual_cues.len() > 128 {
        return Err(bad());
    }
    p.validate().map_err(|_| bad())?;
    serde_json::to_value(p).map_err(|_| failed())
}

pub(crate) fn record(row: &Value, before: &Value, after: &Value) -> Value {
    let mut fields = json!({});
    for (name, v) in after.as_object().unwrap() {
        if before.get(name) != Some(v) {
            fields[name] =
                json!({"exists":before.get(name).is_some(),"before":before[name],"after":v});
        }
    }
    json!({"id":row["id"],"path":row["path"],"stamp":row["stamp"],"fields":fields})
}

impl LibraryEngine {
    pub(crate) fn dj_current(&self, row: &Value) -> R<(usize, Value, Option<Vec<u8>>)> {
        let i = self.index.lookup(row["id"].as_str().ok_or_else(bad)?)?;
        let loc = &self.index.locations[i];
        let path = loc.root.join(&loc.relative);
        let meta = plain(&path)?;
        if row["stamp"] != json!([loc.size, loc.modified])
            || row["path"] != json!(path)
            || meta.len() != loc.size
            || meta.modified().ok() != loc.modified
        {
            return Err(missing());
        }
        let audio = data::resolve(&loc.root, &loc.relative).map_err(|_| missing())?;
        data::storage::register(&loc.root);
        let (p, rev) = preparation::load_with_revision(&audio).map_err(|_| failed())?;
        Ok((i, serde_json::to_value(p).map_err(|_| failed())?, rev))
    }

    pub(crate) fn dj_apply(&mut self, ctx: &Ctx, item: &Value, undo: bool) -> R<()> {
        let (i, mut value, rev) = self.dj_current(item)?;
        let mut changed = false;
        for (name, delta) in item["fields"].as_object().ok_or_else(bad)? {
            if undo {
                if value[name] == delta["before"] {
                    continue;
                }
                if value[name] != delta["after"] {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "This song changed after import. Later edits were kept.",
                    ));
                }
                if delta["exists"] == true {
                    value[name] = delta["before"].clone()
                } else {
                    value.as_object_mut().unwrap().remove(name);
                }
            } else {
                if value[name] == delta["after"] {
                    continue;
                }
                if value[name] != delta["before"] {
                    return Err(failed());
                }
                value[name] = delta["after"].clone();
            }
            changed = true;
        }
        if !changed {
            return Ok(());
        }
        let mut p: data::Preparation = serde_json::from_value(value).map_err(|_| bad())?;
        p.schema_version = Some(1);
        p.validate().map_err(|_| bad())?;
        let loc = &self.index.locations[i];
        preparation::save_if_unchanged(&loc.root, &loc.relative, &p, rev.as_deref())
            .map_err(|_| failed())?;
        self.dj_refresh(i, ctx)?;
        Ok(())
    }

    fn collection_requests(&self, j: &Job, include: &Value) -> R<Vec<Value>> {
        use sha2::{Digest, Sha256};
        let mut out = vec![];
        let mut keys = std::collections::HashSet::new();
        for list in &j.lists {
            let kind = list["kind"].as_str().ok_or_else(bad)?;
            if include[kind] != true {
                continue;
            }
            let mut req = list.clone();
            let name = list.get("_source_name").unwrap_or(&list["name"]);
            let mut identity = json!([j.source, kind, name]);
            if let Some(n) = list["_ordinal"].as_u64().filter(|&n| n > 1) {
                identity.as_array_mut().ok_or_else(bad)?.push(json!(n));
            }
            if let Some(fields) = req.as_object_mut() {
                fields.remove("_source_name");
                fields.remove("_ordinal");
            }
            let key = format!("{:x}", Sha256::digest(identity.to_string().as_bytes()));
            if !keys.insert(key.clone()) {
                return Err(ApiError::new(
                    ErrorCode::BadParams,
                    "Two DJ lists have the same name. Rename one before importing.",
                ));
            }
            req["key"] = json!(key);
            let mut tracks = Vec::new();
            for id in list["ids"].as_array().ok_or_else(bad)? {
                let i = self.index.lookup(id.as_str().ok_or_else(bad)?)?;
                let loc = &self.index.locations[i];
                if kind == "playlists" {
                    if !req["root"].is_null() && req["root"] != json!(loc.root) {
                        return Err(ApiError::new(
                            ErrorCode::BadParams,
                            "This playlist spans music folders. Import a single-folder playlist or a crate.",
                        ));
                    }
                    req["root"] = json!(loc.root);
                    tracks.push(&loc.relative);
                }
            }
            if req["empty_playlist"] == true
                && !self
                    .folders
                    .contains_key(&parse::<PathBuf>(req["root"].clone())?)
            {
                return Err(missing());
            }
            req["tracks"] = json!(tracks);
            out.push(req);
        }
        Ok(out)
    }
    pub(crate) async fn dj_write(&mut self, ctx: &Ctx, method: &str, p: Value) -> R<Value> {
        if self.scans.running() {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Wait for the Library scan to finish.",
            ));
        }
        let id = p["job"]
            .as_str()
            .filter(|id| id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'))
            .ok_or_else(bad)?;
        let dir = ctx.data_dir().join("dj-imports");
        let path = dir.join(format!("{id}.json"));
        let undo = method == "dj_import_undo";
        let completed = path.with_extension("done");
        let announce = |done: usize, total: usize, state: &str| {
            ctx.announce(
                "library.dj_import",
                json!({"job":id,"done":done,"total":total,"state":state}),
            )
        };
        let items: Vec<Value> = if undo {
            serde_json::from_slice(&fs::read(&path).map_err(|_| missing())?)
                .map_err(|_| failed())?
        } else {
            let j = self
                .dj_job
                .as_ref()
                .filter(|j| j.id == id)
                .ok_or_else(missing)?;
            if method == "dj_conflicts" {
                return Ok(json!(j.conflicts));
            }
            if !matches!(j.result, Some(Ok(_))) {
                return Err(bad());
            }
            if path.try_exists().map_err(|_| failed())? {
                if !completed.try_exists().map_err(|_| failed())? {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "A previous import stopped early. Undo it before retrying.",
                    ));
                }
                return Ok(json!({"job":id,"state":"already_imported"}));
            }
            let (options, choices) = if method == "dj_resolve" {
                let (options, previous) = j.pending.as_ref().ok_or_else(bad)?;
                (
                    options,
                    reviewed(
                        previous,
                        &j.conflicts,
                        p["choices"].as_array().ok_or_else(bad)?,
                    )?,
                )
            } else {
                (&p, Answers::new())
            };
            let policy = options["on_conflict"].as_str().unwrap_or("keep_mine");
            if !matches!(policy, "keep_mine" | "replace" | "ask") || !options["include"].is_object()
            {
                return Err(bad());
            }
            let include = &options["include"];
            let collections = self.collection_requests(j, include)?;
            let mut conflicts = Vec::new();
            let mut items = Vec::new();
            if ["cues", "loops", "grids", "bpm_key", "colors", "tags"]
                .iter()
                .any(|k| include[*k] == true)
            {
                for row in &j.rows {
                    let (_, before, _) = self.dj_current(row)?;
                    let after = desired(row, include, &before, &choices, policy, &mut conflicts)?;
                    if after != before {
                        items.push(record(row, &before, &after));
                    }
                }
            }
            let options = options.clone();
            let j = self.dj_job.as_mut().unwrap();
            j.conflicts = conflicts;
            if !j.conflicts.is_empty() {
                j.pending = Some((options, choices));
                announce(0, items.len(), "conflicts");
                return Ok(json!({"job":id,"state":"conflicts"}));
            }
            j.pending = None;
            for collection in collections {
                match ctx.ask("playlists", "dj_plan_list", collection).await {
                    Outcome::Ok(list) if list.is_object() => items.push(json!({"list":list})),
                    Outcome::Ok(Value::Null) => {}
                    Outcome::Ok(_) => return Err(failed()),
                    Outcome::Error(e) => return Err(e),
                }
            }
            fs::create_dir_all(dir).map_err(|_| failed())?;
            data::coordination::atomic_write(&path, &items).map_err(|_| failed())?;
            items
        };
        let total = items.len();
        for (i, item) in items.iter().enumerate() {
            let result = if let Some(list) = item.get("list") {
                let mut args = list.clone();
                args["undo"] = json!(undo);
                if args["kind"] == "playlists"
                    && !self
                        .folders
                        .contains_key(&parse::<PathBuf>(args["root"].clone())?)
                {
                    return Err(missing());
                }
                match ctx.ask("playlists", "dj_apply_list", args).await {
                    Outcome::Ok(_) => Ok(()),
                    Outcome::Error(e) => Err(e),
                }
            } else {
                self.dj_apply(ctx, item, undo).and_then(|_| {
                    if item["fields"]["manual_cues"].is_object() {
                        let id = item["id"].as_str().ok_or_else(bad)?;
                        let i = self.index.lookup(id)?;
                        cue_review::track_imports(
                            ctx,
                            id,
                            &self.index.library.tracks[i].preparation,
                        )?;
                    }
                    Ok(())
                })
            };
            if let Err(e) = result {
                announce(i, total, "failed");
                return Err(e);
            }
            if i % 50 == 0 {
                announce(i + 1, total, if undo { "undoing" } else { "importing" });
            }
        }
        if undo {
            if completed.try_exists().map_err(|_| failed())? {
                fs::remove_file(completed).map_err(|_| failed())?
            }
            fs::remove_file(path).map_err(|_| failed())?
        } else {
            data::coordination::atomic_write(&completed, &true).map_err(|_| failed())?;
        }
        announce(total, total, if undo { "undone" } else { "done" });
        Ok(if undo { json!({}) } else { json!({"job":id}) })
    }
}

#[cfg(test)]
pub(super) fn assert_roundtrip(row: &Value) {
    let include = json!({"cues":true,"loops":true,"grids":true,"bpm_key":true,"colors":true});
    let first = serde_json::to_value(data::Preparation::default()).unwrap();
    let mut conflicts = vec![];
    let after = desired(
        row,
        &include,
        &first,
        &Answers::new(),
        "ask",
        &mut conflicts,
    )
    .unwrap();
    assert!(conflicts.is_empty());
    for (i, marker) in row["cues"].as_array().unwrap().iter().enumerate() {
        let c = &after["manual_cues"][i];
        assert_eq!(c["seconds"], marker["position"]);
        assert_eq!(c["label"], marker["name"]);
        assert_eq!(c["color"], marker["color"]);
        assert_eq!(c["length"], marker["length"]);
        assert_eq!(c["locked"], true);
    }
    assert_eq!(after["beat_offset"], row["grids"][0]);
    // Reimport over an accepted suggestion and a manually corrected Genius grid.
    let mut mine = after.clone();
    mine["manual_cues"][0]["id"] = json!("review-personal");
    mine["manual_cues"][0]["set_by"] = json!("user");
    mine["manual_cues"][0]["label"] = json!("My choice");
    mine["bpm"] = json!(105.);
    mine["harmonic_key"] = json!("2A");
    mine["beat_offset"] = Value::Null;
    mine["genius"] = json!({"grid":{"source":"manual","value":{"bpm":105.}},"key":{"source":"manual","value":"2A"}});
    assert_eq!(
        desired(
            row,
            &include,
            &mine,
            &Answers::new(),
            "keep_mine",
            &mut conflicts
        )
        .unwrap(),
        mine
    );
    assert!(conflicts.is_empty());
    assert_eq!(
        desired(row, &include, &mine, &Answers::new(), "ask", &mut conflicts).unwrap(),
        mine
    );
    assert!(conflicts.iter().any(|c| c["field"] == "beat_offset"));
    let mut answer = conflicts
        .iter()
        .find(|c| c["mine"]["label"] == "My choice")
        .unwrap()
        .clone();
    answer["choice"] = json!("replace");
    let first_round = reviewed(&Answers::new(), &conflicts, &[answer]).unwrap();
    conflicts.clear();
    let proposed = desired(row, &include, &mine, &first_round, "ask", &mut conflicts).unwrap();
    assert_eq!(proposed["manual_cues"][0], after["manual_cues"][0]);
    let mut rest = conflicts.clone();
    for item in &mut rest {
        item["choice"] = json!("keep_mine")
    }
    let second_round = reviewed(&first_round, &conflicts, &rest).unwrap();
    conflicts.clear();
    let agreed = desired(row, &include, &mine, &second_round, "ask", &mut conflicts).unwrap();
    assert_eq!(agreed, proposed);
    assert_eq!(agreed["genius"], mine["genius"]);
    assert_eq!(agreed["beat_offset"], Value::Null);
    assert!(conflicts.is_empty());
    mine["manual_cues"].as_array_mut().unwrap().remove(0);
    let changed = desired(row, &include, &mine, &second_round, "ask", &mut conflicts).unwrap();
    assert_eq!(changed["manual_cues"], mine["manual_cues"]);
    assert!(
        conflicts
            .iter()
            .any(|c| c["mine"].is_null() && c["theirs"]["kind"] == "hot_cue")
    );
    conflicts.clear();
    assert_eq!(
        after,
        desired(
            row,
            &include,
            &after,
            &Answers::new(),
            "ask",
            &mut conflicts
        )
        .unwrap()
    );
    assert!(conflicts.is_empty());
}
