//! Paired shelf. Only opaque book IDs and track indexes cross the network.
use super::*;
#[cfg(any(test, target_os = "android"))]
mod cleanup;
pub(super) mod mirror;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    time::Instant,
};
type R<T> = Result<T, ApiError>;
const CHUNK: u64 = 256 * 1024;
pub(super) fn install(db: &Connection) -> R<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS shelf_peers(peer TEXT NOT NULL,id TEXT NOT NULL,state TEXT NOT NULL,PRIMARY KEY(peer,id));UPDATE shelf_peers SET state=json_set(state,'$.offline','failed') WHERE json_extract(state,'$.offline')='downloading';
        UPDATE shelf_peers SET state=json_set(state,'$.offline','none','$.got',0)
            WHERE json_extract(state,'$.offline')='done' AND NOT EXISTS (SELECT 1 FROM books WHERE books.id=shelf_peers.id);
        CREATE TEMP VIEW IF NOT EXISTS shelf_completed AS
            SELECT id, MAX(json_extract(state,'$.got')) AS bytes FROM shelf_peers
            WHERE json_extract(state,'$.offline')='done' AND json_type(state,'$.got')='integer'
            GROUP BY id;
        CREATE TRIGGER IF NOT EXISTS shelf_offline_removed AFTER DELETE ON books BEGIN
            UPDATE shelf_peers SET state=json_set(state,'$.offline','none','$.got',0)
                WHERE id=OLD.id AND json_extract(state,'$.offline')='done';
        END;").map_err(fail)?;
    mirror::install(db)
}
// Include only the local completion status. Never return peer IDs, file paths
// or pending sync data in the book metadata.
pub(super) fn local_status(book: &mut V, bytes: Option<i64>) {
    book["here"] = json!(!cfg!(target_os = "android") || bytes.is_some_and(|n| n > 0));
    if book.get("last_device").is_none() {
        book["last_device"] = V::Null;
    }
    if let Some(n) = bytes.filter(|&n| n > 0) {
        book["offline"] = json!("done");
        book["size"] = json!(n);
        book["got"] = json!(n);
    }
}
fn id(p: &V) -> R<&str> {
    p["id"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(bad)
}
fn read_state(db: &Connection, peer: &str, id: &str) -> R<V> {
    let state: Option<String> = db
        .query_row(
            "SELECT state FROM shelf_peers WHERE peer=? AND id=?",
            rusqlite::params![peer, id],
            |r| r.get(0),
        )
        .optional()
        .map_err(fail)?;
    serde_json::from_str(state.as_deref().unwrap_or("{}")).map_err(fail)
}
fn save(db: &Connection, peer: &str, id: &str, state: &V) -> R<()> {
    db.execute(
        "INSERT OR REPLACE INTO shelf_peers VALUES(?,?,?)",
        rusqlite::params![peer, id, state.to_string()],
    )
    .map_err(fail)?;
    Ok(())
}
fn record(db: &Connection, id: &str) -> R<(V, Vec<V>)> {
    let (data, tracks): (String, String) = db
        .query_row("SELECT data,tracks FROM books WHERE id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|_| missing())?;
    let data: V = serde_json::from_str(&data).map_err(fail)?;
    if data["book"]["locked"] != false {
        return Err(missing());
    }
    Ok((data, serde_json::from_str(&tracks).map_err(fail)?))
}

// SMB directory metadata can retain the pre-close write time until the first
// open. Read the revision from the same handle used for audio, without following
// a replacement symlink on Windows.
#[cfg(any(windows, target_os = "android"))]
fn open_track(path: &Path) -> R<fs::File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(fail)
    }
    #[cfg(target_os = "android")]
    storage::open(path).map_err(fail)
}
fn description(t: &V) -> R<V> {
    let path = Path::new(t["path"].as_str().ok_or_else(bad)?);
    #[cfg(not(any(windows, target_os = "android")))]
    let meta = path.symlink_metadata().map_err(fail)?;
    #[cfg(any(windows, target_os = "android"))]
    let meta = open_track(path)?.metadata().map_err(fail)?;
    describe(t, path, meta)
}
fn describe(t: &V, path: &Path, meta: std::fs::Metadata) -> R<V> {
    let ext = amp_pcm::audio_name(path)
        .extension()
        .and_then(|s| s.to_str())
        .ok_or_else(bad)?
        .to_ascii_lowercase();
    if !meta.is_file()
        || !path.is_absolute()
        || !matches!(
            ext.as_str(),
            "mp3" | "aac" | "wav" | "flac" | "m4a" | "m4b" | "ogg" | "opus"
        )
    {
        return Err(bad());
    }
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    Ok(json!({"start":t["start"],"length":meta.len(),"ext":ext,"stamp":stamp}))
}
pub(super) fn read_track(db: &Connection, p: &V) -> R<V> {
    let (_, tracks) = record(db, id(p)?)?;
    read_chunk(db, &tracks, p)
}
fn read_chunk(db: &Connection, tracks: &[V], p: &V) -> R<V> {
    let track = tracks
        .get(p["track"].as_u64().ok_or_else(bad)? as usize)
        .ok_or_else(bad)?;
    let path = Path::new(track["path"].as_str().ok_or_else(bad)?);
    #[cfg(any(windows, target_os = "android"))]
    let mut file = open_track(path)?;
    #[cfg(any(windows, target_os = "android"))]
    let info = describe(track, path, file.metadata().map_err(fail)?)?;
    #[cfg(not(any(windows, target_os = "android")))]
    let info = description(track)?;
    let len = info["length"].as_u64().ok_or_else(bad)?;
    let offset = p["offset"].as_u64().filter(|n| *n < len).ok_or_else(bad)?;
    if let Some(v) = p.get("expected")
        && v != &info
    {
        return Err(bad());
    }
    let mut data = vec![0; (len - offset).min(CHUNK) as usize];
    #[cfg(not(any(windows, target_os = "android")))]
    let mut file = storage::open(path).map_err(fail)?;
    if let Some(dir) = db
        .path()
        .and_then(|s| Path::new(s).parent())
        .filter(|p| p.is_absolute())
    {
        amp_media_cache::read(
            &dir.join("cache/books"),
            amp_media_cache::Media::Book,
            path,
            &mut file,
            offset,
            &mut data,
        )
        .map_err(fail)?;
    } else {
        file.seek(SeekFrom::Start(offset)).map_err(fail)?;
        file.read_exact(&mut data).map_err(fail)?;
    }
    Ok(json!({"offset":offset,"length":len,"data":STANDARD.encode(data)}))
}
fn safe_book(book: &V, state: &V) -> V {
    let mut out = json!({});
    for key in [
        "id",
        "title",
        "author",
        "series",
        "series_index",
        "kind",
        "duration",
        "files",
        "chapters",
        "locked",
        "speed",
        "added",
        "narrator",
    ] {
        out[key] = book[key].clone();
    }
    out["rating"] = json!(book["rating"].as_str().unwrap_or("unrated"));
    out["rating_source"] = json!(book["rating_source"].as_str().unwrap_or("default"));
    out["position"] = json!(state["position"].as_f64().unwrap_or_default());
    out["last_played"] = state["updated"].clone();
    out["last_device"] = state["last_device"].clone();
    out["finished"] = json!(state["finished"] == true);
    out["cover"] = json!(
        book["cover"]
            .as_str()
            .filter(|s| s.starts_with("data:image/") && s.len() <= 32768)
    );
    out
}
fn permits(book: &mut V, tracks: &[V], key: &str, p: &V) -> bool {
    let limits = &p["_limits"];
    let overrides = &p["_ratings"];
    let mut rating = overrides[format!("book:{key}")].as_str().or_else(|| {
        book["series"]
            .as_str()
            .and_then(|s| overrides[format!("series:{s}")].as_str())
    });
    if rating.is_none() {
        rating = book["author"]
            .as_str()
            .and_then(|author| overrides[format!("author:{author}")].as_str());
    }
    if rating.is_none() && overrides.as_object().is_some_and(|r| !r.is_empty()) {
        rating = tracks
            .iter()
            .filter_map(|t| t["path"].as_str())
            .find_map(|path| {
                Path::new(path)
                    .ancestors()
                    .skip(1)
                    .find_map(|folder| overrides[format!("folder:{}", folder.display())].as_str())
            });
    }
    if let Some(r) = rating {
        book["rating"] = json!(r);
        book["rating_source"] = json!("admin");
    } else if matches!(book["rating"].as_str(), None | Some("unrated"))
        && let Some(r) = overrides[format!("genius:{key}")].as_str()
        && matches!(r, "all" | "teen" | "explicit" | "adult")
    {
        book["rating"] = json!(r);
        book["rating_source"] = json!("genius");
    }
    if limits.is_null() || limits["admin"] == true {
        return true;
    }
    let rank = |name: &str| {
        ["all", "teen", "explicit", "adult"]
            .iter()
            .position(|v| *v == name)
    };
    let Some(max) = limits["max_rating"].as_str().and_then(rank) else {
        return false;
    };
    let value = match book["rating"].as_str().unwrap_or("unrated") {
        "unrated" if limits["allow_unrated"] == true => {
            limits["unrated_as"].as_str().and_then(rank)
        }
        r => rank(r),
    };
    value.is_some_and(|v| v <= max)
}
// Page by stable book IDs, not by unrated results (which shrink as ratings arrive).
pub(super) fn advisory_candidates(db: &Connection, p: &V) -> R<V> {
    let limit = p["limit"]
        .as_i64()
        .filter(|n| (1..=500).contains(n))
        .ok_or_else(bad)?;
    let offset = p["offset"]
        .as_i64()
        .filter(|&n| n >= 0 && n <= i64::MAX - limit)
        .ok_or_else(bad)?;
    let mut stmt = db
        .prepare_cached(
            "SELECT id FROM books WHERE id NOT IN (SELECT id FROM shelf_completed)
         AND id NOT IN (SELECT id FROM shelf_revoked) ORDER BY id LIMIT ? OFFSET ?",
        )
        .map_err(fail)?;
    let mut rows = stmt.query([limit + 1, offset]).map_err(fail)?;
    let mut items = Vec::new();
    let mut next = None;
    let mut count = 0;
    while let Some(row) = rows.next().map_err(fail)? {
        if count == limit {
            next = Some(offset + limit);
            break;
        }
        count += 1;
        let key = row.get::<_, String>(0).map_err(fail)?;
        let Ok((mut data, tracks)) = record(db, &key) else {
            continue;
        };
        let book = &mut data["book"];
        if shelf::validate(book, &key).is_err()
            || book["kind"] != "audiobook"
            || (book["visibility"] != "public" && p["include_private"] != true)
            || !permits(book, &tracks, &key, p)
            || !matches!(book["rating"].as_str(), None | Some("unrated"))
            || book["rating_source"] == "admin"
        {
            continue;
        }
        let Some(author) = book["author"].as_str().filter(|v| !v.trim().is_empty()) else {
            continue;
        };
        items.push(json!({"id":key,"title":book["title"],"creator":author}));
    }
    Ok(json!({"items":items,"next":next}))
}
fn shared_row(db: &Connection, key: &str, p: &V, peer: &str, view: Option<&str>) -> R<Option<V>> {
    let Ok((mut data, tracks)) = record(db, key) else {
        return Ok(None);
    };
    if shelf::validate(&data["book"], key).is_err() || !permits(&mut data["book"], &tracks, key, p)
    {
        return Ok(None);
    }
    let state = read_state(db, peer, key)?;
    let mut book = safe_book(&data["book"], &state);
    if view == p["profile"].as_str() {
        book["marks"] = state["marks"].clone();
    }
    if let Some(owner) = view {
        book["owner"] = json!(owner);
        book["name"] = book["title"].clone();
        book["count"] = json!(tracks.len());
        book["can_copy"] = json!(true);
    }
    book["id"] = json!(key);
    book["size"] = json!(
        tracks
            .iter()
            // Avoid touching every file on the NAS when browsing scanned books.
            // Legacy records have no size hint. Detail and read still check live metadata.
            .try_fold(0u64, |total, t| total.checked_add(t["bytes"].as_u64()?))
            .unwrap_or_default()
    );
    Ok(Some(book))
}
pub(super) fn share(db: &Connection, p: &V) -> R<V> {
    let op = p["op"].as_str().ok_or_else(bad)?;
    let op = op.strip_prefix("rated_").unwrap_or(op);
    let device = p["device"].as_str().ok_or_else(bad)?;
    // Server stamps both identities after authorizing the requested view.
    let profile = p["profile"].as_str();
    let view = p["view_profile"].as_str().or(profile);
    if (!p["as_profile"].is_null() && p["as_profile"].as_str() != view)
        || (op == "progress"
            && (view != profile
                || (p.get("expected_owner").is_some() && p["expected_owner"].as_str() != profile)))
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only your own progress can be changed.",
        ));
    }
    let owner = view.map(|id| format!("profile:{id}"));
    let peer = owner.as_deref().unwrap_or(device);
    if op == "list" && p["catalog_api"] == 1 {
        return mirror::changes(db, p, peer, view);
    }
    if op == "list" {
        let offset = i64::try_from(p["offset"].as_u64().unwrap_or_default()).map_err(|_| bad())?;
        if offset > 100000 {
            return Err(bad());
        }
        let mut query = db
            .prepare("SELECT id FROM books WHERE typeof(id)='text' AND length(id)=64 AND id NOT GLOB '*[^a-fA-F0-9]*' ORDER BY id LIMIT 13 OFFSET ?")
            .map_err(fail)?;
        let rows = query
            .query_map([offset], |r| r.get::<_, String>(0))
            .map_err(fail)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(fail)?;
        let mut books = vec![];
        for key in rows.iter().take(12) {
            if let Some(book) = shared_row(db, key, p, peer, view)? {
                books.push(book)
            }
        }
        return Ok(
            json!({"books":books,"view_profile":view,"next":(rows.len()>12).then_some(offset+12)}),
        );
    }
    let key = id(p)?;
    let (mut data, tracks) = record(db, key)?;
    if !permits(&mut data["book"], &tracks, key, p) {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Not allowed for this profile",
        ));
    }
    if op == "read" {
        return read_chunk(db, &tracks, p);
    }
    let mut state = read_state(db, peer, key)?;
    if op == "progress" {
        let position = p["position"]
            .as_f64()
            .filter(|t| *t >= 0. && Some(*t) <= data["book"]["duration"].as_f64())
            .ok_or_else(bad)?;
        let updated = p["updated"]
            .as_u64()
            .filter(|v| *v <= now() + 300)
            .ok_or_else(bad)?;
        if updated >= state["updated"].as_u64().unwrap_or_default() {
            let mut marks = if p["marks"].is_null() {
                state["marks"].as_array().cloned().unwrap_or_default()
            } else {
                vec![]
            };
            if let Some(values) = p["marks"].as_array() {
                for mark in values.iter().take(500) {
                    if let (Some(at), Some(key)) = (mark["at"].as_f64(), mark["id"].as_str())
                        && key.len() <= 64
                        && at >= 0.
                        && Some(at) <= data["book"]["duration"].as_f64()
                    {
                        let mut item = json!({"id":key,"at":at});
                        if profile.is_some()
                            && let Some(note) = mark["note"].as_str()
                        {
                            if note.len() > 4096 {
                                return Err(bad());
                            }
                            item["note"] = json!(note);
                        }
                        marks.push(item);
                    }
                }
            }
            state = json!({"position":position,"updated":updated,"last_device":p["_device_name"],"marks":marks,"finished":p["finished"]==true});
            save(db, peer, key, &state)?;
        }
        return Ok(state);
    }
    if op != "detail" {
        return Err(bad());
    }
    let tracks = tracks.iter().map(description).collect::<R<Vec<_>>>()?;
    let book = safe_book(&data["book"], &state);
    if view != profile {
        state["marks"] = json!([]);
    }
    let chapters = data["chapters"]
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .map(|c| json!({"index":c["index"],"title":c["title"],"start":c["start"],"end":c["end"]}))
        .collect::<Vec<_>>();
    Ok(
        json!({"book":book,"chapters":chapters,"bookmarks":state["marks"].as_array().cloned().unwrap_or_default(),"tracks":tracks}),
    )
}

fn list_error(error: ApiError) -> ApiError {
    let message = match error.code {
        ErrorCode::NotInstalled => "The server's Bookshelf is turned off.",
        ErrorCode::Denied if !error.message.contains("library.read") => {
            "This device isn't allowed to read the server's books."
        }
        ErrorCode::Timeout => "The server didn't answer. Try again.",
        ErrorCode::BadParams => "The server sent a book list this version can't read.",
        _ => return error,
    };
    ApiError::new(error.code, message)
}

// A malformed continuation must not silently publish a partial shelf or
// repeatedly request the same unscoped page. Legacy peers use offsets only.
fn continuation(page: &V, offset: u64) -> R<Option<u64>> {
    if !page["books"].is_array()
        || (!page["more"].is_null() && !page["more"].is_boolean())
        || (page["more"] == true
            && (page["scope"].as_str().is_none_or(str::is_empty) || !page["next"].is_null()))
    {
        return Err(bad());
    }
    if page["next"].is_null() {
        return Ok(None);
    }
    page["next"]
        .as_u64()
        .filter(|next| *next > offset && *next <= 100000)
        .map(Some)
        .ok_or_else(bad)
}

async fn remote(c: &Ctx, p: V) -> R<V> {
    match c.ask("server", "bookshelf", p).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
fn check_space(total: u64, saved: u64, available: u64) -> R<()> {
    if total.checked_sub(saved).ok_or_else(bad)? > available {
        return Err(ApiError::new(
            ErrorCode::Failed,
            "Not enough space for this audiobook. Free some space and retry.",
        ));
    }
    Ok(())
}
async fn download(c: &Ctx, server: &str, key: &str, saved: &mut Option<u64>) -> R<()> {
    let mut data = remote(c, json!({"op":"detail","source":server,"id":key})).await?;
    if id(&data["book"])? != key {
        return Err(bad());
    }
    let db = open(c)?;
    let tracks = data["tracks"].take();
    let list = tracks.as_array().ok_or_else(bad)?;
    if list.is_empty() {
        return Err(bad());
    }
    let root = c.data_dir().join("bookshelf").join(key);
    fs::create_dir_all(&root).map_err(fail)?;
    if root.canonicalize().map_err(fail)?
        != c.data_dir()
            .canonicalize()
            .map_err(fail)?
            .join("bookshelf")
            .join(key)
    {
        return Err(bad());
    }
    let mut total = 0u64;
    for track in list {
        total = total
            .checked_add(
                track["length"]
                    .as_u64()
                    .filter(|s| *s > 0)
                    .ok_or_else(bad)?,
            )
            .filter(|s| *s <= 128 * 1024 * 1024 * 1024)
            .ok_or_else(bad)?;
    }
    let mut got = 0;
    let mut targets = Vec::with_capacity(list.len());
    for (i, track) in list.iter().enumerate() {
        let ext = track["ext"]
            .as_str()
            .filter(|e| {
                matches!(
                    *e,
                    "mp3" | "aac" | "wav" | "flac" | "m4a" | "m4b" | "ogg" | "opus"
                )
            })
            .ok_or_else(bad)?;
        let revision = format!("{:x}", Sha256::digest(format!("{server}:{track}")));
        let path = root.join(format!("{i}-{revision}.{ext}"));
        let len = track["length"].as_u64().ok_or_else(bad)?;
        let offset = match path.symlink_metadata() {
            Ok(m) if m.is_file() && m.len() <= len => m.len(),
            Ok(_) => return Err(bad()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(fail(e)),
        };
        got += offset;
        targets.push((path, len, offset));
    }
    *saved = Some(got);
    check_space(total, got, fs2::available_space(&root).map_err(fail)?)?;
    let mut progress = Instant::now();
    let mut local = vec![];
    for (i, (track, (path, len, mut offset))) in list.iter().zip(targets).enumerate() {
        if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
            return Err(bad());
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(fail)?;
        if file.metadata().map_err(fail)?.len() != offset {
            return Err(bad());
        }
        while offset < len {
            let mobile = c.settings().get()["download_on_mobile_data"] == true;
            let chunk=remote(c,json!({"op":"read","source":server,"id":key,"track":i,"expected":track,"offset":offset,"mobile":mobile})).await?;
            if chunk["length"] != len || chunk["offset"] != offset {
                return Err(bad());
            }
            let bytes = STANDARD
                .decode(chunk["data"].as_str().ok_or_else(bad)?)
                .map_err(fail)?;
            if bytes.len() as u64 != (len - offset).min(CHUNK) {
                return Err(bad());
            }
            file.write_all(&bytes).map_err(fail)?;
            offset += bytes.len() as u64;
            got += bytes.len() as u64;
            *saved = Some(got);
            if progress.elapsed().as_millis() >= 500 && got < total {
                progress = Instant::now();
                let mut state = read_state(&db, server, key)?;
                state["got"] = json!(got);
                save(&db, server, key, &state)?;
                c.announce(
                    "bookshelf.download",
                    json!({"id":key,"state":"downloading","got":got,"size":total}),
                );
            }
        }
        file.sync_all().map_err(fail)?;
        local.push(json!({"path":path,"start":track["start"]}));
    }
    let tx = db.unchecked_transaction().map_err(fail)?;
    let mut state = read_state(&tx, server, key)?;

    if let Some(history) = state.as_object_mut().and_then(|s| s.remove("history")) {
        if history["book"]["last_played"].as_u64().unwrap_or_default()
            >= data["book"]["last_played"].as_u64().unwrap_or_default()
        {
            for field in ["position", "last_played", "finished", "speed"] {
                if let Some(value) = history["book"].get(field) {
                    data["book"][field] = value.clone();
                }
            }
        }
        if let Some(old) = history["bookmarks"].as_array() {
            let mut marks = old.clone();
            for mark in data["bookmarks"].as_array().into_iter().flatten() {
                if let Some(local) = marks.iter_mut().find(|m| m["id"] == mark["id"]) {
                    local["at"] = mark["at"].clone();
                } else {
                    marks.push(mark.clone());
                }
            }
            data["bookmarks"] = json!(marks);
        }
        if let Some(chapters) = history.get("chapters") {
            data["chapters"] = chapters.clone();
        }
    }

    let inserted = tx
        .execute(
            "INSERT OR IGNORE INTO books VALUES(?,?,?)",
            rusqlite::params![key, data.to_string(), json!(local).to_string()],
        )
        .map_err(fail)?;
    if inserted == 0 {
        return Err(bad());
    }
    state["got"] = json!(got);
    state["offline"] = json!("done");
    save(&tx, server, key, &state)?;
    tx.commit().map_err(fail)?;
    c.announce(
        "bookshelf.download",
        json!({"id":key,"state":"done","got":got,"size":total}),
    );
    c.announce("bookshelf.changed", json!({"id":key}));
    Ok(())
}

#[derive(Default)]
pub(super) struct Client {
    #[cfg(any(test, target_os = "android"))]
    cleanup: cleanup::Cleanup,
    source: String,
    sync: tokio::task::JoinSet<R<bool>>,
    sync_error: Option<ApiError>,
    unpaired: bool,
    queue: std::sync::Arc<tokio::sync::Mutex<()>>,
    tasks: tokio::task::JoinSet<()>,
}
impl Client {
    // A borrowed view never flushes offline edits or overwrites the viewer's cache.
    async fn pull(c: &Ctx) -> R<bool> {
        let mut db = open(c)?;
        let mut pull = mirror::Pull::open(&db)?;
        // Keep acknowledged writes visible until their replacement catalog is published.
        // A failed pull must not erase the only locally available playback position.
        let mut acknowledged = Vec::new();
        // Progress can be waiting even when the server has no metadata changes.
        if !pull.source.is_empty() {
            let pending = db.prepare("SELECT state FROM shelf_peers WHERE peer=? AND json_type(state,'$.pending')='object'").map_err(fail)?
                .query_map([&pull.source],|r|r.get::<_,String>(0)).map_err(fail)?.collect::<Result<Vec<_>,_>>().map_err(fail)?;
            for s in pending {
                let state: V = serde_json::from_str(&s).map_err(fail)?;
                let change = &state["pending"];
                let key = id(change)?;
                // A removed or restricted book must not block the independently
                // authorized catalog. Keep its pending position for its owner.
                match remote(c, change.clone()).await {
                    Err(e) if matches!(e.code, ErrorCode::Denied | ErrorCode::NotFound) => continue,
                    Err(e) => return Err(e),
                    Ok(_) => {}
                }
                acknowledged.push((pull.source.clone(), key.to_owned(), s));
            }
        }
        let mut offset = 0;
        loop {
            let query = pull.request(offset);
            // A busy server can miss one page deadline while indexing. Retry only this read.
            let page = match remote(c, query.clone()).await {
                Err(e) if matches!(e.code, ErrorCode::Busy | ErrorCode::Timeout) => {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    remote(c, query).await
                }
                result => result,
            }
            .map_err(list_error)?;
            if page.is_null() {
                mirror::clear(&db)?;
                return Ok(false);
            }
            let next = continuation(&page, offset).map_err(list_error)?;
            let source = page["source"]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(bad)
                .map_err(list_error)?;
            pull.accept(&db, &page, source).map_err(list_error)?;
            for mut book in page["books"].as_array().ok_or_else(bad)?.clone() {
                let key = id(&book).map_err(list_error)?.to_owned();
                let mut state = read_state(&db, source, &key)?;
                // Never submit another owner's offline changes after a device is reassigned.
                if state["owner"] != book["owner"]
                    && (state["offline"] == "done" || state["pending"].is_object())
                    && state.get("owner").is_some()
                {
                    book["offline"] = json!("none");
                    book.as_object_mut().ok_or_else(bad)?.remove("marks");
                    mirror::Pull::stage(&db, &book).map_err(list_error)?;
                    continue;
                }
                if !state.as_object().is_none_or(|o| o.is_empty())
                    && state["owner"] != book["owner"]
                    && book["owner"].is_string()
                {
                    state["owner"] = book["owner"].clone();
                    save(&db, source, &key, &state)?;
                }
                let marks = book
                    .as_object_mut()
                    .ok_or_else(bad)?
                    .remove("marks")
                    .unwrap_or(V::Null);
                if state["offline"] == "done"
                    && let Ok((mut data, _)) = record(&db, &key)
                {
                    let remote_time = book["last_played"].as_u64().unwrap_or_default();
                    if remote_time > data["book"]["last_played"].as_u64().unwrap_or_default()
                        && remote_time > state["pending"]["updated"].as_u64().unwrap_or_default()
                    {
                        for k in ["position", "last_played", "last_device", "finished"] {
                            data["book"][k] = book[k].clone();
                        }
                        if let Some(marks) = marks.as_array() {
                            let old = data["bookmarks"].as_array().cloned().unwrap_or_default();
                            let mut merged = Vec::new();
                            for m in marks {
                                let mut local=old.iter().find(|v|v["id"]==m["id"]).cloned().unwrap_or_else(||json!({"id":m["id"],"note":"","quote":"","created":remote_time}));
                                local["at"] = m["at"].clone();
                                if m["note"].is_string() {
                                    local["note"] = m["note"].clone();
                                }
                                merged.push(local);
                            }
                            data["bookmarks"] = json!(merged);
                        }
                        db.execute(
                            "UPDATE books SET data=? WHERE id=?",
                            rusqlite::params![data.to_string(), key],
                        )
                        .map_err(fail)?;
                    }
                }
                book["offline"] = json!(state["offline"].as_str().unwrap_or("none"));
                book["got"] = json!(state["got"].as_u64().unwrap_or_default());
                mirror::Pull::stage(&db, &book).map_err(list_error)?;
            }
            if page["more"] == true {
                continue;
            }
            let Some(next) = next else {
                pull.publish(&mut db, page["name"].as_str().unwrap_or("Server"))?;
                for (peer, key, previous) in acknowledged {
                    db.execute("UPDATE shelf_peers SET state=json_remove(state,'$.pending') WHERE peer=? AND id=? AND state=?",
                        (&peer,key,previous)).map_err(fail)?;
                }
                return Ok(true);
            };
            offset = next;
        }
    }
    #[cfg(test)]
    async fn list(&mut self, c: &Ctx) -> R<V> {
        Self::pull(c).await?;
        let db = open(c)?;
        mirror::install(&db)?;
        self.source = mirror::source(&db)?.unwrap_or_default();
        mirror::read(&db, &json!({}))
    }
    // Android may restart the service while the screen still has a catalog.
    async fn ensure_catalog(&mut self, c: &Ctx) -> R<()> {
        if let Some(src) = mirror::source(&open(c)?)? {
            self.source = src;
        } else {
            if !self.sync.is_empty() || !Self::pull(c).await? {
                return Err(missing());
            }
            self.source = mirror::source(&open(c)?)?.ok_or_else(missing)?;
        }
        Ok(())
    }

    pub(super) async fn enqueue(&mut self, c: &Ctx, p: &V, series: bool) -> R<V> {
        if series && p["series"].as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err(bad());
        }
        // A series may have gained titles since the last handshake.
        while self.sync.try_join_next().is_some() {}
        if series && self.sync.is_empty() && !Self::pull(c).await? {
            return Err(missing());
        }
        self.ensure_catalog(c).await?;
        while self.tasks.try_join_next().is_some() {}
        let db = open(c)?;
        let mut queued = 0;
        let mut q = db
            .prepare(if series {
                "SELECT data FROM shelf_mirror WHERE json_extract(data,'$.series')=?"
            } else {
                "SELECT data FROM shelf_mirror WHERE id=?"
            })
            .map_err(fail)?;
        let value = if series {
            p["series"].as_str().ok_or_else(bad)?
        } else {
            id(p)?
        };
        for raw in q
            .query_map([value], |r| r.get::<_, String>(0))
            .map_err(fail)?
        {
            let book: V = serde_json::from_str(&raw.map_err(fail)?).map_err(fail)?;
            let book = &book;
            let key = id(book)?;
            let mut state = read_state(&db, &self.source, key)?;
            if matches!(state["offline"].as_str(), Some("done" | "downloading")) {
                continue;
            }
            state["owner"] = book["owner"].clone();
            state["offline"] = json!("downloading");
            save(&db, &self.source, key, &state)?;
            let key = key.to_string();
            let server = self.source.clone();
            let c = c.clone();
            let queue = self.queue.clone();
            let size = book["size"].clone();
            self.tasks.spawn(async move {
                let _guard = queue.lock().await;
                let mut saved = None;
                if let Err(error) = download(&c, &server, &key, &mut saved).await
                    && let Ok(db) = open(&c)
                    && let Ok(mut state) = read_state(&db, &server, &key)
                {
                    state["offline"] = json!("failed");
                    if let Some(got) = saved { state["got"] = json!(got); }
                    let _ = save(&db, &server, &key, &state);
                    c.announce("bookshelf.download", json!({"id":key,"state":"failed","size":size,"got":state["got"].as_u64().unwrap_or_default(),"message":error.message}));
                }
            });
            queued += 1;
        }
        if queued == 0 {
            return Err(missing());
        }
        Ok(json!({"queued":queued}))
    }
    pub(super) async fn play(&mut self, c: &Ctx, p: &V) -> R<V> {
        let key = id(p)?;
        self.ensure_catalog(c).await?;
        let mut data = remote(c, json!({"op":"detail","source":self.source,"id":key})).await?;
        if id(&data["book"])? != key {
            return Err(bad());
        }
        let tracks = data["tracks"].as_array_mut().ok_or_else(bad)?;
        for (i, track) in tracks.iter_mut().enumerate() {
            track["path"] = json!(format!("bookstream:{}:{key}:{i}", self.source));
        }
        let book = &mut data["book"];
        // A previous position may still be queued while the server is reconnecting.
        // Resolve only this pairing's progress, even for identical book IDs.
        let state = read_state(&open(c)?, &self.source, key)?;
        let pending = &state["pending"];
        if pending["updated"]
            .as_u64()
            .is_some_and(|updated| updated >= book["last_played"].as_u64().unwrap_or_default())
            && pending["position"].as_f64().is_some_and(|position| {
                position >= 0. && Some(position) <= book["duration"].as_f64()
            })
        {
            book["position"] = pending["position"].clone();
            book["last_played"] = pending["updated"].clone();
        }
        let seconds = Bookshelf::resume_seconds(book, p, now())?;
        Ok(
            json!({"book":{"source":format!("book:{key}"),"title":book["title"],"duration":book["duration"],"seconds":seconds,"speed":1.0,"tracks":data["tracks"],"chapters":data["chapters"]}}),
        )
    }
}

impl Client {
    pub(super) fn progress(&mut self, db: &Connection, c: &Ctx, p: &V) -> R<()> {
        let key = id(p)?;
        while self.tasks.try_join_next().is_some() {}
        let saved:Option<String>=db.query_row("SELECT peer FROM shelf_peers WHERE id=? AND json_extract(state,'$.offline')='done' LIMIT 1",[key],|r|r.get(0)).optional().map_err(fail)?;
        let source = if let Some(source) = saved {
            source
        } else if mirror::contains(db, key) {
            mirror::source(db)?.ok_or_else(missing)?
        } else {
            return Ok(());
        };
        let (position, marks, finished) = if let Ok((data, _)) = record(db, key) {
            let marks = data["bookmarks"]
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .map(|m| json!({"id":m["id"],"at":m["at"],"note":m["note"]}))
                .collect::<Vec<_>>();
            (
                data["book"]["position"].clone(),
                json!(marks),
                data["book"]["finished"] == true,
            )
        } else if p.get("position").is_some() {
            (p["position"].clone(), V::Null, false)
        } else {
            let raw: String = db
                .query_row("SELECT data FROM shelf_mirror WHERE id=?", [key], |r| {
                    r.get(0)
                })
                .map_err(fail)?;
            let row: V = serde_json::from_str(&raw).map_err(fail)?;
            let state = read_state(db, &source, key)?;
            let previous = if state["owner"] == row["owner"] && state["pending"].is_object() {
                &state["pending"]
            } else {
                &row
            };
            (
                json!(previous["position"].as_f64().unwrap_or_default()),
                previous["marks"].clone(),
                p["finished"] == true,
            )
        };
        if position.as_f64().is_none() {
            return Err(bad());
        }
        let mut state = read_state(db, &source, key)?;
        if state["owner"].is_null() {
            state["owner"] = json!(
                db.query_row(
                    "SELECT json_extract(data,'$.owner') FROM shelf_mirror WHERE id=?",
                    [key],
                    |r| r.get::<_, Option<String>>(0)
                )
                .optional()
                .map_err(fail)?
                .flatten()
            );
        }
        let change = json!({"op":"progress","expected_owner":state["owner"],"source":source,"id":key,"position":position,"updated":now(),"marks":marks,"finished":finished});
        state["pending"] = change.clone();
        save(db, &source, key, &state)?;
        let c = c.clone();
        self.tasks.spawn(async move {
            let _ = remote(&c, change).await;
        });
        Ok(())
    }
}

impl Client {
    pub(super) fn invalidate(&mut self, db: &Connection) -> R<V> {
        self.sync.abort_all();
        self.sync = Default::default();
        self.source.clear();
        self.sync_error = None;
        self.unpaired = false;
        mirror::clear(db)?;
        Ok(V::Null)
    }
    pub(super) fn sync(&mut self, db: &Connection, c: &Ctx, p: &V) -> R<V> {
        if let Some(token) = p["profile"].as_str() {
            let old: Option<String> = db
                .query_row("SELECT token FROM shelf_authority WHERE id=1", [], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(fail)?;
            if old.as_deref() != Some(token) {
                self.invalidate(db)?;
                db.execute(
                    "INSERT OR REPLACE INTO shelf_authority VALUES(1,?)",
                    [token],
                )
                .map_err(fail)?;
            }
        }
        while self.sync.try_join_next().is_some() {}
        if self.sync.is_empty() {
            self.unpaired = false;
            self.sync_error = None;
            let c = c.clone();
            self.sync.spawn(async move {
                let result = Self::pull(&c).await;
                if matches!(&result, Err(e) if e.code==ErrorCode::Denied) {
                    mirror::clear(&open(&c)?)?;
                }
                c.announce(
                    "bookshelf.changed",
                    json!({"catalog":true,"ok":result.is_ok()}),
                );
                result
            });
        }
        Ok(json!({"queued":true}))
    }
    pub(super) fn cached(&mut self, db: &Connection, c: &Ctx, p: &V) -> R<V> {
        while let Some(done) = self.sync.try_join_next() {
            match done.map_err(fail)? {
                Ok(false) => self.unpaired = true,
                Err(e) => self.sync_error = Some(e),
                _ => {}
            }
        }
        let mut result = mirror::read(db, p)?;
        if result.is_null() {
            if std::mem::take(&mut self.unpaired) {
                return Ok(V::Null);
            }
            if let Some(e) = self.sync_error.take() {
                return Err(e);
            }
            self.sync(db, c, &V::Null)?;
            return Ok(json!({"name":"Server","books":[],"total":0,"next":null,"syncing":true}));
        }
        result["syncing"] = json!(!self.sync.is_empty());
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    #[test]
    fn bookshelf_catalog_deadlines_cover_paged_reads() {
        let methods = Bookshelf::default().manifest().methods;
        for (name, ms) in [
            ("list", 20_000),
            ("share", 20_000),
            ("issues", 20_000),
            ("server_list", 120_000),
        ] {
            assert_eq!(
                methods.iter().find(|m| m.name == name).unwrap().timeout_ms,
                ms
            );
        }
    }

    #[tokio::test]
    async fn opening_after_pairing_retries_a_previous_unpaired_result() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let c = fake.ctx("bookshelf".parse().unwrap(), tmp.path().into());
        let mut shelf = Bookshelf::default();
        shelf.start(c.clone()).await.unwrap();
        let db = shelf.db.as_ref().unwrap();
        let client = &mut shelf.paired;
        client.unpaired = true;
        assert!(client.cached(db, &c, &json!({})).unwrap().is_null());
        fake.replies.lock().unwrap().insert(
            "server.bookshelf".into(),
            Outcome::Ok(json!({"source":"a".repeat(64),"name":"Paired","books":[]})),
        );
        assert_eq!(client.cached(db, &c, &json!({})).unwrap()["syncing"], true);
        assert!(client.sync.join_next().await.unwrap().unwrap().unwrap());
        assert_eq!(client.cached(db, &c, &json!({})).unwrap()["name"], "Paired");
        shelf.stop().await;
    }

    struct Fixture {
        db: Mutex<Connection>,
        offline: std::sync::atomic::AtomicBool,
        first_page: std::sync::atomic::AtomicBool,
        offsets: Mutex<Vec<u64>>,
        events: Mutex<Vec<V>>,
    }
    #[async_trait]
    impl Backend for Fixture {
        fn announce(&self, _: &EngineId, topic: &str, p: V) {
            if topic == "bookshelf.download" {
                self.events.lock().unwrap().push(p)
            }
        }
        async fn ask(&self, _: &EngineId, target: EngineId, m: &str, mut p: V) -> Outcome {
            assert_eq!(target.as_str(), "server");
            assert_eq!(m, "bookshelf");
            if self.offline.load(std::sync::atomic::Ordering::Relaxed) {
                return Outcome::error(ErrorCode::Failed, "Fixture offline");
            }
            if p["op"] == "list"
                && self
                    .first_page
                    .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                return Outcome::error(ErrorCode::Timeout, "Fixture timeout");
            }
            if p["op"] != "list" {
                assert_eq!(p["source"], "a".repeat(64));
            }
            p["device"] = json!("fixture");
            if p["op"] == "read" {
                let mut reads = self.offsets.lock().unwrap();
                reads.push(p["offset"].as_u64().unwrap());
                if reads.len() == 2 {
                    return Outcome::error(ErrorCode::Failed, "Fixture interruption");
                }
            }
            let mut out = match share(&self.db.lock().unwrap(), &p) {
                Ok(out) => out,
                Err(e) => return Outcome::Error(e),
            };
            if p["op"] == "list" {
                out["source"] = json!("a".repeat(64));
                out["name"] = json!("Fixture");
            }
            Outcome::Ok(out)
        }
        fn get(&self, _: &EngineId) -> V {
            json!({})
        }
        fn set(&self, _: &EngineId, _: V) -> R<()> {
            Ok(())
        }
    }

    #[test]
    fn invalid_continuations_cannot_loop_or_publish_incomplete_lists() {
        for page in [
            json!({"books":[],"more":true}),
            json!({"books":[],"next":"10"}),
            json!({"books":[],"next":10}),
            json!({"books":[],"more":"false"}),
            json!({"books":[],"more":true,"scope":"one","next":11}),
            json!({"next":11}),
        ] {
            assert_eq!(
                continuation(&page, 10).unwrap_err().code,
                ErrorCode::BadParams
            );
        }
        assert_eq!(
            continuation(&json!({"books":[],"next":11}), 10).unwrap(),
            Some(11)
        );
        assert_eq!(continuation(&json!({"books":[]}), 0).unwrap(), None);
    }

    #[test]
    fn paired_list_diagnostics_preserve_error_codes_and_permission_hints() {
        for (code, expected) in [
            (ErrorCode::Denied, "isn't allowed"),
            (ErrorCode::NotInstalled, "turned off"),
            (ErrorCode::Timeout, "didn't answer"),
            (ErrorCode::BadParams, "can't read"),
        ] {
            let error = list_error(ApiError::new(code, "Detail"));
            assert_eq!(error.code, code);
            assert!(error.message.contains(expected));
        }
        let permission = ApiError::new(ErrorCode::Denied, "Grant library.read");
        assert_eq!(list_error(permission.clone()), permission);
    }

    #[tokio::test]
    async fn server_list_returns_empty_then_one_paired_m4b() {
        let tmp = tempfile::tempdir().unwrap();
        let host = Connection::open_in_memory().unwrap();
        host.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT,tracks TEXT);")
            .unwrap();
        install(&host).unwrap();
        let fake = Arc::new(Fixture {
            db: Mutex::new(host),
            offline: Default::default(),
            first_page: false.into(),
            offsets: Mutex::new(vec![]),
            events: Mutex::new(vec![]),
        });
        let c = Ctx::new(
            "bookshelf".parse().unwrap(),
            tmp.path().join("desktop"),
            fake.clone(),
        );
        let mut shelf = Bookshelf::default();
        shelf.start(c.clone()).await.unwrap();
        let request = || Request {
            id: 1,
            engine: "bookshelf".parse().unwrap(),
            method: "server_list".into(),
            params: json!({"offset":0,"limit":100,"exclude_local":true}),
            origin: Origin::LocalUi,
        };
        let Outcome::Ok(loading) = shelf.handle(request(), &c).await else {
            panic!("missing cold shelf")
        };
        assert_eq!(loading["syncing"], true);
        assert!(
            shelf
                .paired
                .sync
                .join_next()
                .await
                .unwrap()
                .unwrap()
                .unwrap()
        );
        let Outcome::Ok(empty) = shelf.handle(request(), &c).await else {
            panic!("missing empty shelf")
        };
        assert_eq!(empty["name"], "Fixture");
        assert_eq!(empty["books"], json!([]));

        let path = tmp.path().join("Generated.m4b");
        let audio = include_bytes!("../../lab/src/voice-fixture.mp4");
        fs::write(&path, audio).unwrap();
        let key = "1".repeat(64);
        let data = json!({"book":{"id":key,"locked":false,"duration":1.0,"title":"Generated","kind":"audiobook"},"chapters":[]});
        fake.db
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO books VALUES(?,?,?)",
                rusqlite::params![
                    key,
                    data.to_string(),
                    json!([{"path":path,"start":0,"bytes":audio.len()}]).to_string()
                ],
            )
            .unwrap();
        shelf
            .paired
            .sync(shelf.db.as_ref().unwrap(), &c, &json!({}))
            .unwrap();
        assert!(
            shelf
                .paired
                .sync
                .join_next()
                .await
                .unwrap()
                .unwrap()
                .unwrap()
        );
        let Outcome::Ok(page) = shelf.handle(request(), &c).await else {
            panic!("missing paired book")
        };
        assert_eq!(page["name"], "Fixture");
        assert_eq!(page["total"], 1);
        assert_eq!(page["books"][0]["title"], "Generated");
        assert!(!page.to_string().contains("Generated.m4b"));
        shelf.stop().await;
    }

    #[test]
    fn storage_limit_accounts_for_resumable_bytes() {
        assert!(check_space(100, 20, 79).is_err());
        assert!(check_space(100, 20, 80).is_ok());
        assert!(check_space(100, 100, 0).is_ok());
        assert!(check_space(100, 101, 0).is_err());
    }
    #[test]
    fn advisory_pages_preserve_privacy_and_rating_priority() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT,tracks TEXT);")
            .unwrap();
        install(&db).unwrap();
        let mut book = json!({"title":"Story","author":"Author","kind":"audiobook","visibility":"private","locked":false,"rating":"unrated"});
        for id in ["a", "b"] {
            db.execute(
                "INSERT INTO books VALUES(?,?,'[]')",
                (id, json!({"book":book}).to_string()),
            )
            .unwrap();
        }
        let mut p = json!({"offset":0,"limit":1});
        assert_eq!(
            advisory_candidates(&db, &p).unwrap(),
            json!({"items":[],"next":1})
        );
        p["include_private"] = json!(true);
        p["_ratings"] = json!({"genius:a":"adult"});
        assert_eq!(
            advisory_candidates(&db, &p).unwrap(),
            json!({"items":[],"next":1})
        );
        p["offset"] = json!(1);
        assert_eq!(
            advisory_candidates(&db, &p).unwrap(),
            json!({"items":[{"id":"b","title":"Story","creator":"Author"}],"next":null})
        );
        p["_limits"] = json!({"max_rating":"teen"});
        assert!(!permits(&mut book, &[], "a", &p));
        assert_eq!(book["rating_source"], "genius");
        p["_ratings"]["book:a"] = json!("all");
        assert!(permits(&mut book, &[], "a", &p));
        assert_eq!(book["rating_source"], "admin");
        book["rating"] = json!("explicit");
        p["_ratings"] = json!({"genius:a":"all"});
        assert!(!permits(&mut book, &[], "a", &p));
        assert_eq!(book["rating"], "explicit");
    }

    #[test]
    fn paired_stream_seeks_and_rechecks_revision_and_access() {
        let tmp = tempfile::tempdir().unwrap();
        let host = Connection::open(tmp.path().join("server.db")).unwrap();
        host.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT,tracks TEXT);")
            .unwrap();
        install(&host).unwrap();
        let key = "e".repeat(64);
        let mut wav = b"RIFF\x24\x00\x08\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\x08\0".to_vec();
        for sample in 0..262144_u32 {
            wav.extend_from_slice(&((sample ^ (sample >> 9)) as i16).to_le_bytes());
        }
        let path = tmp.path().join("seek.wav");
        fs::write(&path, &wav).unwrap();
        host.execute(
            "INSERT INTO books VALUES(?,?,?)",
            rusqlite::params![
                key,
                json!({"book":{"id":key,"title":"Seek","rating":"adult","duration":32.768,"locked":false},"chapters":[]}).to_string(),
                json!([{"path":path,"start":0}]).to_string()
            ],
        ).unwrap();
        let mut req = json!({"device":"test","profile":"reader","op":"detail","id":key,"_limits":{"max_rating":"adult"}});
        let detail = share(&host, &req).unwrap();
        assert!(!detail.to_string().contains("seek.wav"));
        req["op"] = json!("read");
        req["track"] = json!(0);
        req["expected"] = detail["tracks"][0].clone();
        for offset in [CHUNK + 73, 0, wav.len() as u64 - 9] {
            req["offset"] = json!(offset);
            let packet = share(&host, &req).unwrap();
            assert_eq!(packet["offset"], offset);
            assert_eq!(packet["length"], wav.len());
            let bytes = STANDARD.decode(packet["data"].as_str().unwrap()).unwrap();
            assert_eq!(
                bytes,
                wav[offset as usize..wav.len().min((offset + CHUNK) as usize)]
            );
        }
        req["_limits"]["max_rating"] = json!("all");
        assert_eq!(share(&host, &req).unwrap_err().code, ErrorCode::Denied);
        req["_limits"]["max_rating"] = json!("adult");
        req["offset"] = json!(wav.len());
        assert!(share(&host, &req).is_err());
        req["offset"] = json!(0);
        fs::write(path, &wav[..1024]).unwrap();
        assert!(share(&host, &req).is_err());
    }

    #[tokio::test]
    async fn interrupted_download_resumes_and_plays_from_phone() {
        let tmp = tempfile::tempdir().unwrap();
        let host = Connection::open_in_memory().unwrap();
        host.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT,tracks TEXT);")
            .unwrap();
        install(&host).unwrap();
        let key = "1".repeat(64);
        let mut wav=b"RIFF\x24\x00\x08\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\x08\0".to_vec();
        wav.resize(524332, 0);
        let path = tmp.path().join("audio.wav");
        // Give the generated source a stable revision even on SMB volumes that
        // defer publishing the last write timestamp until the handle closes.
        {
            let mut file = fs::File::create(&path).unwrap();
            file.write_all(&wav).unwrap();
            file.sync_all().unwrap();
            file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
                .unwrap();
        }
        let data = json!({"book":{"id":key,"locked":false,"duration":32.768,"title":"Fixture","series":"Generated"},"chapters":[{"index":0,"title":"First","start":0,"end":32.768}]});
        host.execute(
            "INSERT INTO books VALUES(?,?,?)",
            rusqlite::params![
                key,
                data.to_string(),
                json!([{"path":path,"start":0}]).to_string()
            ],
        )
        .unwrap();
        host.execute(
            "INSERT INTO books VALUES('invalid',?, '[]')",
            [json!({"book":{"title":"Broken","locked":false}}).to_string()],
        )
        .unwrap();
        let fake = Arc::new(Fixture {
            db: Mutex::new(host),
            offline: Default::default(),
            first_page: true.into(),
            offsets: Mutex::new(vec![]),
            events: Mutex::new(vec![]),
        });
        let c = Ctx::new(
            "bookshelf".parse().unwrap(),
            tmp.path().join("phone"),
            fake.clone(),
        );
        let mut shelf = Bookshelf::default();
        shelf.start(c.clone()).await.unwrap();
        let stream = shelf.paired.play(&c, &json!({"id":key})).await.unwrap();
        assert_eq!(
            stream["book"]["tracks"][0]["path"],
            format!("bookstream:{}:{key}:0", "a".repeat(64))
        );
        assert!(fake.offsets.lock().unwrap().is_empty());
        fake.offline
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(shelf.paired.list(&c).await.is_err());
        shelf
            .call("set_position", json!({"id":key,"position":9.0}), &c)
            .unwrap();
        shelf.paired.tasks.join_next().await.unwrap().unwrap();
        for finished in [true, false] {
            shelf
                .call("set_finished", json!({"id":key,"finished":finished}), &c)
                .unwrap();
            shelf.paired.tasks.join_next().await.unwrap().unwrap();
            let page =
                mirror::read(shelf.db.as_ref().unwrap(), &json!({"exclude_local":true})).unwrap();
            assert_eq!(page["books"][0]["finished"], finished);
            assert_eq!(page["books"][0]["position"], 9.);
        }
        fake.offline
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let going = mirror::read(
            shelf.db.as_ref().unwrap(),
            &json!({"status":"going","exclude_local":true}),
        )
        .unwrap();
        assert_eq!(going["books"][0]["position"], 9.);
        // A warm service still has a live catalog and has not retried the pending write.
        let warm = shelf.paired.play(&c, &json!({"id":key})).await.unwrap();
        assert_eq!(warm["book"]["seconds"], 9.);
        let chapter = shelf
            .paired
            .play(&c, &json!({"id":key,"from":17.}))
            .await
            .unwrap();
        assert_eq!(chapter["book"]["seconds"], 17.);
        for invalid in [-1., 32.768] {
            assert!(
                shelf
                    .paired
                    .play(&c, &json!({"id":key,"from":invalid}))
                    .await
                    .is_err()
            );
        }
        shelf.stop().await;
        shelf.start(c.clone()).await.unwrap();
        let resumed = shelf.paired.play(&c, &json!({"id":key})).await.unwrap();
        assert_eq!(resumed["book"]["seconds"], 9.0);
        let page = shelf.paired.list(&c).await.unwrap();
        assert_eq!(page["books"].as_array().unwrap().len(), 1);
        assert_eq!(page["books"][0]["size"], 0); // Legacy row, no stored byte count.
        assert_eq!(page["books"][0]["offline"], "none");
        let server = "a".repeat(64);
        shelf.stop().await;
        shelf.start(c.clone()).await.unwrap();
        assert_eq!(
            shelf
                .paired
                .enqueue(&c, &json!({"id":key}), false)
                .await
                .unwrap()["queued"],
            1
        );
        shelf.paired.tasks.join_next().await.unwrap().unwrap();
        assert_eq!(
            fake.events.lock().unwrap().last().unwrap()["state"],
            "failed"
        );
        assert!(record(shelf.db.as_ref().unwrap(), &key).is_err());
        assert_eq!(fake.events.lock().unwrap().last().unwrap()["got"], CHUNK);
        shelf.stop().await;
        shelf.start(c.clone()).await.unwrap();
        let listing = shelf.paired.list(&c).await.unwrap();
        assert_eq!(listing["books"][0]["offline"], "failed");
        assert_eq!(listing["books"][0]["got"], CHUNK);
        assert_eq!(
            shelf
                .paired
                .enqueue(&c, &json!({"series":"Generated"}), true)
                .await
                .unwrap()["queued"],
            1
        );
        shelf.paired.tasks.join_next().await.unwrap().unwrap();
        assert_eq!(
            &*fake.offsets.lock().unwrap(),
            &[0, CHUNK, CHUNK, CHUNK * 2]
        );
        assert_eq!(fake.events.lock().unwrap().last().unwrap()["state"], "done");
        let params = shelf.play_params(json!({"id":key}), &c, now()).unwrap();
        let audio = params["book"]["tracks"][0]["path"].as_str().unwrap();
        assert_eq!(fs::read(audio).unwrap(), wav);
        assert!(lofty::read_from_path(audio).is_ok());
        // Simulate an older installation which exposed the cache as a chosen music root.
        let folder = Path::new(audio).parent().unwrap();
        folders::add(shelf.db.as_ref().unwrap(), &c, folder).unwrap();
        shelf.stop().await;
        shelf.start(c.clone()).await.unwrap();
        assert_eq!(shelf.call("folders", json!({}), &c).unwrap(), json!([]));
        assert_eq!(
            shelf.paired.list(&c).await.unwrap()["books"][0]["offline"],
            "done"
        );
        shelf.call("remove", json!({"id":key}), &c).unwrap();
        let page = shelf.paired.list(&c).await.unwrap();
        assert_eq!(page["books"][0]["offline"], "none");
        let db = shelf.db.as_ref().unwrap();
        let removed = "9".repeat(64);
        let source = "a".repeat(64);
        for owner in [V::Null, json!("previous-profile")] {
            let pending = json!({"op":"progress","source":source,"id":removed,"expected_owner":owner,"position":2});
            save(db, &source, &removed, &json!({"pending":pending})).unwrap();
            let page = shelf.paired.list(&c).await.unwrap();
            assert_eq!(page["books"][0]["id"], key);
            assert_eq!(
                read_state(db, &source, &removed).unwrap()["pending"],
                pending
            );
        }
        save(db, &source, &removed, &json!({})).unwrap();
        assert_eq!(page["books"][0]["got"], 0);
        assert_eq!(fs::read(audio).unwrap(), wav);
        download(&c, &server, &key, &mut None).await.unwrap();
        assert_eq!(
            shelf.paired.list(&c).await.unwrap()["books"][0]["offline"],
            "done"
        );
        assert_eq!(fake.offsets.lock().unwrap().len(), 4);
        for n in ["2", "3"] {
            let mut next = data.clone();
            let next_id = n.repeat(64);
            next["book"]["id"] = json!(next_id);
            fake.db
                .lock()
                .unwrap()
                .execute(
                    "INSERT INTO books VALUES(?,?,?)",
                    rusqlite::params![
                        next_id,
                        next.to_string(),
                        json!([{"path":path,"start":0}]).to_string()
                    ],
                )
                .unwrap();
        }
        shelf.stop().await;
        shelf.start(c.clone()).await.unwrap();
        assert!(
            shelf
                .paired
                .enqueue(&c, &json!({"series":" "}), true)
                .await
                .is_err()
        );
        assert_eq!(
            shelf
                .paired
                .enqueue(&c, &json!({"series":"Generated"}), true)
                .await
                .unwrap()["queued"],
            2
        );
        while let Some(result) = shelf.paired.tasks.join_next().await {
            result.unwrap();
        }
        shelf.stop().await;
        shelf.start(c.clone()).await.unwrap();
        let listing = shelf.paired.list(&c).await.unwrap();
        let books = listing["books"].as_array().unwrap();
        assert_eq!(books.len(), 3);
        assert!(
            books
                .iter()
                .all(|b| b["offline"] == "done" && b["got"] == wav.len())
        );
        fake.offline
            .store(true, std::sync::atomic::Ordering::Relaxed);
        shelf.stop().await;
        let mut shelf = Bookshelf::default();
        shelf.start(c.clone()).await.unwrap();
        assert!(shelf.paired.list(&c).await.is_err());
        let list = shelf.call("list", json!({}), &c).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 3);
        for row in list.as_array().unwrap() {
            let p = json!({"id":row["id"]});
            let detail = shelf.call("get", p.clone(), &c).unwrap();
            for b in [row, &detail["book"]] {
                assert_eq!(b["offline"], "done");
                assert_eq!(b["got"], wav.len());
                assert_eq!(b["size"], wav.len());
                assert!(!b.to_string().contains(&server));
            }
            let params = shelf.play_params(p, &c, now()).unwrap();
            assert_eq!(
                fs::read(params["book"]["tracks"][0]["path"].as_str().unwrap()).unwrap(),
                wav
            );
            // Android's separate Player process reads local audio by opaque ID.
            let read = shelf
                .call(
                    "read_track",
                    json!({"id":row["id"],"track":0,"offset":CHUNK*2}),
                    &c,
                )
                .unwrap();
            assert_eq!(
                STANDARD.decode(read["data"].as_str().unwrap()).unwrap(),
                &wav[(CHUNK * 2) as usize..]
            );
        }
        assert_eq!(fake.offsets.lock().unwrap().len(), 10);

        fake.offline
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let db = open(&c).unwrap();
        let (mut metadata, tracks) = record(&db, &key).unwrap();
        let managed = PathBuf::from(tracks[0]["path"].as_str().unwrap());
        metadata["bookmarks"] = json!([{"id":"test","at":1.2,"note":"private fixture"}]);
        metadata["book"]["position"] = json!(11);
        metadata["book"]["last_played"] = json!(now() + 100);
        db.execute(
            "UPDATE books SET data=? WHERE id=?",
            rusqlite::params![metadata.to_string(), key],
        )
        .unwrap();
        let preview = shelf
            .paired
            .cleanup(&c, "cleanup_preview", &json!({"id":key}))
            .unwrap();
        shelf.paired.tasks.join_next().await.unwrap().unwrap();
        let mut confirm = json!({"id":key,"job":preview["job"]});
        assert_eq!(
            shelf
                .paired
                .cleanup(&c, "cleanup_status", &confirm)
                .unwrap()["state"],
            "ready"
        );
        assert!(
            shelf
                .paired
                .cleanup(&c, "cleanup_remove", &confirm)
                .is_err()
        );
        confirm["confirm"] = json!(true);
        let mut damaged = wav.clone();
        damaged[100] ^= 1;
        fs::write(&managed, &damaged).unwrap();
        shelf
            .paired
            .cleanup(&c, "cleanup_remove", &confirm)
            .unwrap();
        shelf.paired.tasks.join_next().await.unwrap().unwrap();
        assert_eq!(
            shelf
                .paired
                .cleanup(&c, "cleanup_status", &confirm)
                .unwrap()["state"],
            "failed"
        );
        assert!(managed.is_file());
        fs::write(&managed, &wav).unwrap();
        let preview = shelf
            .paired
            .cleanup(&c, "cleanup_preview", &json!({"id":key}))
            .unwrap();
        shelf.paired.tasks.join_next().await.unwrap().unwrap();
        assert!(
            shelf
                .paired
                .cleanup(&c, "cleanup_remove", &confirm)
                .is_err()
        );
        confirm["job"] = preview["job"].clone();
        shelf
            .paired
            .cleanup(&c, "cleanup_remove", &confirm)
            .unwrap();
        shelf.paired.tasks.join_next().await.unwrap().unwrap();
        assert_eq!(
            shelf
                .paired
                .cleanup(&c, "cleanup_status", &confirm)
                .unwrap()["state"],
            "removed"
        );
        assert!(!managed.exists());
        assert_eq!(fs::read(path).unwrap(), wav);
        let state = read_state(&db, &server, &key).unwrap();
        assert_eq!(state["offline"], "none");
        assert_eq!(state["history"]["bookmarks"][0]["note"], "private fixture");
        download(&c, &server, &key, &mut None).await.unwrap();
        let (restored, _) = record(&db, &key).unwrap();
        assert_eq!(restored["bookmarks"][0]["note"], "private fixture");
        assert_eq!(restored["book"]["position"], 11);

        shelf.stop().await;
    }
}
