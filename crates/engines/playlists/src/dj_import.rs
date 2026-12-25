//! Core-only DJ collection import. Never call Library back while it is waiting.
use super::*;
use data::playlist_sync_contract::{DELETED, is_deleted};
use std::fs;
const MARK: &str = "_amp_dj_import";

fn changed() -> ApiError {
    ApiError::new(
        ErrorCode::Busy,
        "This DJ collection changed in AMP Verse. Its edits were kept.",
    )
}
fn digest(value: &Value) -> String {
    data::song_registry::legacy_id(
        &value
            .to_string()
            .replace('%', "%25")
            .replace('\\', "%5C")
            .replace('/', "%2F"),
    )
}
fn snapshot(v: &Value) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    let mut d = v.clone();
    if let Some(m) = d.as_object_mut() {
        m.remove("_amp_sync");
    }
    if is_deleted(&d) { Value::Null } else { d }
}
fn checked_delta(p: &Value, current: &Value) -> Result<Option<Value>> {
    let undo = p["undo"] == true;
    let (expected, target) = if undo {
        (&p["after"], &p["before"])
    } else {
        (&p["before"], &p["after"])
    };
    if current == target {
        return Ok(None);
    }
    if current != expected {
        return Err(changed());
    }
    Ok(Some(target.clone()))
}
fn delta(p: &Value, before: Value, after: Value) -> Value {
    if before == after {
        return Value::Null;
    }
    json!({"kind":p["kind"],"key":p["key"],"root":p["root"],"before":before,"after":after})
}
fn crate_list(ctx: &Ctx, p: &Value, key: &str, prepare: bool) -> Result<Value> {
    let id = format!("crate:dj-{key}");
    let mut config = ctx.settings().get();
    let current = config["crates"][&id].clone();
    if prepare {
        let ids: Vec<String> = parse(p["ids"].clone())?;
        if ids.is_empty() || ids.iter().any(|s| s.is_empty() || s.starts_with("server:")) {
            return Err(bad());
        }
        let total = ids.len();
        let info = CrateInfo {
            entries: ids.into_iter().map(|id| Entry::Song { id }).collect(),
            played: Default::default(),
            play_limit: 1,
            auto_reset: AutoReset::Off,
            last_reset: None,
            remaining: total,
            total,
        };
        let summary = Summary {
            id: id.clone(),
            kind: "crate".into(),
            name: name(parse(p["name"].clone())?)?,
            smart: false,
            folder: String::new(),
        };
        let after = json!({"summary":summary,"info":info});
        if (!current.is_null() && config["dj_imports"][&id] != digest(&current))
            || (current.is_null() && !config["dj_imports"][&id].is_null())
        {
            return Err(changed());
        }
        return Ok(delta(p, current, after));
    }
    if let Some(next) = checked_delta(p, &current)? {
        if next.is_null() {
            if let Some(map) = config["crates"].as_object_mut() {
                map.remove(&id);
            }
            if let Some(map) = config["dj_imports"].as_object_mut() {
                map.remove(&id);
            }
        } else {
            config["dj_imports"][&id] = json!(digest(&next));
            config["crates"][&id] = next;
        }
        ctx.settings().set(config)?;
        ctx.announce("playlists.changed", Changed { id });
    }
    Ok(Value::Null)
}

fn playlist(engine: &Playlists, ctx: &Ctx, p: &Value, key: &str, prepare: bool) -> Result<Value> {
    let root: PathBuf = parse(p["root"].clone())?;
    if !root.is_absolute() || !root.is_dir() {
        return Err(missing());
    }
    let folder = engine.folders(ctx, vec![root])?.remove(0);
    let path = store::directory(&folder.storage)?.join(format!("dj-{key}.json"));
    store::checked(&path, false)?;
    let bytes = match data::catalog_db::read(&path).map_err(|_| failed())? {
        Some(bytes) => Some(bytes),
        None => match fs::read(&path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(failed()),
        },
    };
    let raw: Value = match bytes {
        Some(b) => serde_json::from_slice(&b).map_err(|_| failed())?,
        None => Value::Null,
    };
    let current = snapshot(&raw);
    if prepare {
        if !current.is_null() {
            let mut original = current.clone();
            let marker = original.as_object_mut().ok_or_else(changed)?.remove(MARK);
            if marker != Some(json!(digest(&original))) {
                return Err(changed());
            }
        } else if !raw.is_null() && raw[MARK] != "undone" {
            return Err(changed());
        }
        let mut list = empty(name(parse(p["name"].clone())?)?);
        list.tracks = parse(p["tracks"].clone())?;
        if list.tracks.is_empty() && p["empty_playlist"] != true {
            return Err(bad());
        }
        let mut after = list.import_document(&folder).map_err(save_error)?;
        after[MARK] = json!(digest(&after));
        return Ok(delta(p, current, after));
    }
    if let Some(mut next) = checked_delta(p, &current)? {
        if next.is_null() {
            next = json!({"version":1,"name":current["name"],"tracks":[],(DELETED):{"at":coordination::now().map_err(|_|failed())?},(MARK):"undone"});
        } else {
            let tracks: Vec<PathBuf> = parse(next["tracks"].clone())?;
            for t in tracks {
                data::resolve(&folder, &t).map_err(|_| missing())?;
            }
        }
        if let Some(sync) = raw.get("_amp_sync") {
            next["_amp_sync"] = sync.clone();
        }
        folder.prepare()?;
        let library = coordination::library_id(&folder.storage).map_err(|_| failed())?;
        coordination::save_document(&path, &next, &library).map_err(|_| changed())?;
        ctx.announce(
            "playlists.changed",
            Changed {
                id: format!("{}dj-{key}", prefix(&folder, false)),
            },
        );
    }
    Ok(Value::Null)
}
pub(super) fn dispatch(engine: &Playlists, ctx: &Ctx, req: Request) -> Result<Value> {
    if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library") {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only Library can import DJ collections.",
        ));
    }
    let prepare = req.method == "dj_plan_list";
    let p = req.params;
    let key = p["key"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(bad)?;
    match p["kind"].as_str() {
        Some("crates") => crate_list(ctx, &p, key, prepare),
        Some("playlists") => playlist(engine, ctx, &p, key, prepare),
        _ => Err(bad()),
    }
}
