//! Profile-local tag corrections. A scan replaces the underlying file metadata,
//! then reapplies corrections by stable song ID before indexing it.
use super::*;
use rusqlite::{Connection, params};
type R<T> = Result<T, ApiError>;
#[derive(Default)]
pub(super) struct Tags {
    pub(super) covers: HashMap<String, std::sync::Arc<str>>,
    rows: HashMap<String, Value>,
    pub(super) originals: HashMap<PathBuf, PathBuf>,
}
fn open(c: &Ctx) -> R<Connection> {
    std::fs::create_dir_all(c.data_dir()).map_err(|_| failed())?;
    let db = Connection::open(c.data_dir().join("library.sqlite")).map_err(|_| failed())?;
    // SMB can briefly misreport a deleted journal as a directory on the next
    // write (SQLITE_CANTOPEN_ISDIR). Truncate the rollback journal in place
    // instead of deleting and recreating it. Keep existing WAL profiles intact.
    #[cfg(windows)]
    if db
        .pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))
        .map_err(|_| failed())?
        == "delete"
    {
        db.execute_batch("PRAGMA journal_mode=TRUNCATE")
            .map_err(|_| failed())?;
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS approved_covers(song_id TEXT PRIMARY KEY,png BLOB NOT NULL,preview TEXT NOT NULL);CREATE TABLE IF NOT EXISTS sorted_copies(original TEXT PRIMARY KEY,copy TEXT NOT NULL);CREATE TABLE IF NOT EXISTS tag_overrides(song_id TEXT PRIMARY KEY,fields TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS tag_proposals(song_id TEXT,field TEXT,proposal TEXT NOT NULL,PRIMARY KEY(song_id,field));").map_err(|_|failed())?;
    Ok(db)
}
fn approved_image(url: &str) -> R<Vec<u8>> {
    let (head, payload) = url.split_once(',').ok_or_else(bad)?;
    let expected = match head {
        "data:image/png;base64" => image::ImageFormat::Png,
        "data:image/jpeg;base64" => image::ImageFormat::Jpeg,
        _ => return Err(bad()),
    };
    if payload.len() > 900 * 1024 {
        return Err(bad());
    }
    let bytes = STANDARD.decode(payload).map_err(|_| bad())?;
    if image::guess_format(&bytes).ok() != Some(expected) {
        return Err(bad());
    }
    // Decode under the same limits as library.artwork. Re-encode pixels only.
    thumbnail_png(bytes, 1024, false).map_err(|_| bad())
}
impl Tags {
    pub(super) fn image(&self, c: &Ctx, id: &str) -> R<Option<Vec<u8>>> {
        if !self.covers.contains_key(id) {
            return Ok(None);
        }
        open(c)?
            .query_row(
                "SELECT png FROM approved_covers WHERE song_id=? AND length(png)<=8388608",
                [id],
                |r| r.get(0),
            )
            .map(Some)
            .map_err(|_| failed())
    }
}
impl LibraryEngine {
    pub(super) fn apply_artwork(&mut self, c: &Ctx, p: Value) -> R<Value> {
        let input: wire::ApplyArtwork = parse(p)?;
        let id = input.id.as_str();
        if !input.approved {
            return Err(bad());
        }
        let i = self.index.lookup(id)?;
        let t = &self.index.library.tracks[i];
        let rule = &layout::rules(&c.settings().get())[organize::kind(t)];
        let existing = self.index.locations[i].art.is_some()
            || t.preparation.extensions.contains_key("artwork_id")
            || self.overrides.covers.contains_key(id);
        match rule["artwork"].as_str() {
            Some("replace") if !existing || rule["fill_missing"] != true => {}
            Some("add_missing") if !existing => {}
            _ => return Ok(json!({"changed":false})),
        }
        let bytes = approved_image(&input.data_url)?;
        let preview = thumbnail(bytes.clone(), 48)?;
        let art: std::sync::Arc<str> = preview.as_str().ok_or_else(failed)?.into();
        let changed = open(c)?
            .execute(
                "INSERT INTO approved_covers(song_id,png,preview) VALUES(?,?,?)
                 ON CONFLICT(song_id) DO UPDATE SET png=excluded.png,preview=excluded.preview
                 WHERE png<>excluded.png",
                params![id, bytes, art.as_ref()],
            )
            .map_err(|_| failed())?
            != 0;
        if changed {
            self.overrides.covers.insert(id.into(), art.clone());
            self.index.locations[i].art = Some(art);
            self.shared_order = None;
            c.announce(
                "library.changed",
                json!({"added":[],"removed":[],"changed":[id]}),
            );
        }
        Ok(json!({"changed":changed}))
    }
}
fn field(name: &str) -> &str {
    match name {
        "track" => "track_number",
        "disc" => "disc_number",
        _ => name,
    }
}
fn clean_case(v: &str) -> String {
    if v.chars().any(char::is_uppercase) && v.chars().any(char::is_lowercase) {
        return v.into();
    }
    v.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            let Some(first) = chars.next() else {
                return String::new();
            };
            format!("{}{}", first.to_uppercase(), chars.as_str().to_lowercase())
        })
        .collect::<Vec<_>>()
        .join(" ")
}
fn clean_title(v: &str, artist: &str) -> (String, String) {
    use data::import_organize::{Info, clean_title as cleaned, version};
    let version = version(&Info {
        title: v.into(),
        ..Default::default()
    })
    .label();
    let mut title = v.trim();
    while let Some((prefix, rest)) = title.split_once(" - ") {
        if prefix.eq_ignore_ascii_case(artist)
            || prefix.eq_ignore_ascii_case("audioandlyrics")
            || prefix.to_ascii_lowercase().starts_with("www.")
            || rest.starts_with(&format!("{prefix} - "))
        {
            title = rest.trim()
        } else {
            break;
        }
    }
    let mut clean = title.to_owned();
    for junk in [
        "(official video)",
        "[official video]",
        "(official music video)",
        "[lyrics]",
        "(lyrics)",
        "[320kbps]",
        "(320kbps)",
        "320 kbps",
        "320kbps",
        "192 kbps",
        "128 kbps",
    ] {
        while let Some(at) = clean.to_ascii_lowercase().find(junk) {
            clean.replace_range(at..at + junk.len(), "")
        }
    }
    let (clean, feat) = cleaned(&clean);
    let title = if feat.is_empty() {
        clean
    } else {
        format!("{clean} (feat. {})", feat.join(", "))
    };
    (title, version)
}
pub(super) fn changes(track: &data::Track, rule: &Value, incoming: &Value) -> Value {
    let prior = organize::tags(track);
    let mut next = prior.clone();
    let mut edits = json!({});
    for name in [
        "artist",
        "title",
        "album",
        "album_artist",
        "genre",
        "year",
        "track",
        "version",
        "mbid",
        "release_mbid",
        "artist_mbid",
    ] {
        let value = &incoming[name];
        if value.is_u64()
            || value.as_str().is_some_and(|v| {
                !v.trim().is_empty() && v.len() <= 4096 && !v.chars().any(char::is_control)
            })
        {
            next[name] = value.clone();
        }
    }
    if rule["strip_junk"] == true
        && let Some(v) = next["title"].as_str()
    {
        let (title, version) = clean_title(v, next["artist"].as_str().unwrap_or_default());
        if !title.is_empty() {
            next["title"] = json!(title)
        }
        if !version.is_empty() && layout::text(&next["version"]).is_empty() {
            next["version"] = json!(version)
        }
    }
    if rule["fix_case"] == true {
        for key in ["title", "artist", "album_artist"] {
            if let Some(s) = next[key].as_str() {
                next[key] = json!(clean_case(s))
            }
        }
    }
    for (key, v) in next.as_object().unwrap() {
        let has = if key == "title" {
            track.preparation.extensions.contains_key("title")
                || track
                    .preparation
                    .extensions
                    .get("embedded_tags")
                    .is_some_and(|t| !t["TrackTitle"].is_null())
        } else {
            !layout::text(&prior[key]).is_empty()
        };
        if v != &prior[key] && !(has && rule["fill_missing"] == true) && !layout::text(v).is_empty()
        {
            edits[key] = v.clone();
        }
    }
    edits
}

impl Tags {
    pub(super) fn load(c: &Ctx) -> R<Self> {
        let db = open(c)?;
        let mut stmt = db
            .prepare("SELECT song_id, fields FROM tag_overrides")
            .map_err(|_| failed())?;
        let mut out = Self::default();
        for row in stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|_| failed())?
        {
            let (id, fields) = row.map_err(|_| failed())?;
            out.rows
                .insert(id, serde_json::from_str(&fields).map_err(|_| failed())?);
        }
        let mut covers = db
            .prepare("SELECT song_id,preview FROM approved_covers WHERE length(preview)<32768")
            .map_err(|_| failed())?;
        for row in covers
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|_| failed())?
        {
            let (id, preview) = row.map_err(|_| failed())?;
            out.covers.insert(id, preview.into());
        }
        let mut aliases = db
            .prepare("SELECT original,copy FROM sorted_copies")
            .map_err(|_| failed())?;
        for row in aliases
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|_| failed())?
        {
            let (old, new) = row.map_err(|_| failed())?;
            out.originals.insert(old.into(), new.into());
        }
        Ok(out)
    }
    pub(super) fn alias(&mut self, c: &Ctx, original: PathBuf, copy: Option<PathBuf>) -> R<()> {
        let db = open(c)?;
        if let Some(path) = copy {
            db.execute(
                "INSERT OR REPLACE INTO sorted_copies VALUES(?,?)",
                params![
                    original.to_str().ok_or_else(bad)?,
                    path.to_str().ok_or_else(bad)?
                ],
            )
            .map_err(|_| failed())?;
            self.originals.insert(original, path);
        } else {
            db.execute(
                "DELETE FROM sorted_copies WHERE original=?",
                [original.to_str().ok_or_else(bad)?],
            )
            .map_err(|_| failed())?;
            self.originals.remove(&original);
        }
        Ok(())
    }
    pub(super) fn overlay(&self, id: &str, track: &mut data::Track) {
        if let Some(fields) = self.rows.get(id).and_then(Value::as_object) {
            for (key, v) in fields {
                if !v["value"].is_null() {
                    track
                        .preparation
                        .extensions
                        .insert(field(key).into(), v["value"].clone());
                    if key == "title"
                        && let Some(title) = v["value"].as_str()
                    {
                        track.title = title.into()
                    }
                }
            }
        }
    }
    pub(super) fn detail(&self, id: &str, v: &mut Value) {
        if let Some(fields) = self.rows.get(id).and_then(Value::as_object) {
            for (k, item) in fields {
                if !item["value"].is_null() {
                    v["tags"][k] = item["value"].clone()
                }
            }
        }
    }
    pub(super) fn editable(&self, id: &str, key: &str) -> bool {
        self.rows
            .get(id)
            .is_none_or(|r| r[key]["set_by"] != "manual")
    }
    pub(super) fn update(&mut self, c: &Ctx, id: &str, edits: &Value, manual: bool) -> R<()> {
        let mut fields = self.rows.get(id).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in edits.as_object().ok_or_else(bad)? {
            if manual || self.editable(id, k) {
                fields[k] = json!({"set_by":if manual{"manual"}else{"genius"},"value":v})
            }
        }
        let db = open(c)?;
        db.execute(
            "INSERT OR REPLACE INTO tag_overrides VALUES(?,?)",
            params![id, fields.to_string()],
        )
        .map_err(|_| failed())?;
        self.rows.insert(id.into(), fields);
        Ok(())
    }
}

impl LibraryEngine {
    pub(super) fn refresh_tags(&mut self, c: &Ctx, id: &str) -> R<()> {
        let i = self.index.lookup(id)?;
        let t = &mut self.index.library.tracks[i];
        self.overrides.overlay(id, t);
        self.index.docs[i] = search::document(t);
        self.shared_order = None;
        c.announce(
            "library.changed",
            json!({"added":[],"removed":[],"changed":[id]}),
        );
        Ok(())
    }

    pub(super) fn prepare_tags(&mut self, c: &Ctx, p: &mut Value) -> R<()> {
        let id = p["id"].as_str().ok_or_else(bad)?.to_owned();
        let i = self.index.lookup(&id)?;
        let track = &self.index.library.tracks[i];
        let rule = &layout::rules(&c.settings().get())[organize::kind(track)];
        let mut edits = changes(track, rule, &p["tags"]);
        edits
            .as_object_mut()
            .ok_or_else(bad)?
            .retain(|k, _| self.overrides.editable(&id, k));
        let write = rule["tags"] == "write" && rule["mode"] != "copy" && p["write_tags"] == true;
        let allow_move = (rule["mode"] == "rename" || rule["mode"] == "sort")
            && rule["on"] == true
            && rule["tags"] != "ask";
        p["organize"] = json!(allow_move && p["organize"] == true);
        p["write_tags"] = json!(write);
        if edits.as_object().is_none_or(|o| o.is_empty()) {
            p["tags"] = Value::Null;
            return Ok(());
        }
        if rule["tags"] == "ask" {
            let db = open(c)?;
            let prior = organize::tags(track);
            for (key, value) in edits.as_object().ok_or_else(bad)? {
                let source = if p["tags"].get(key).is_none() {
                    "rule"
                } else if p["fields"]["tags"]["source"] == "acoustid" {
                    "acoustid"
                } else {
                    "musicbrainz"
                };
                let proposal = json!({"id":id,"title":track.title,"field":key,"from":prior[key],"to":value,"source":source,"confidence":p["fields"]["tags"]["confidence"].as_f64().unwrap_or(1.)});
                db.execute(
                    "INSERT OR REPLACE INTO tag_proposals VALUES(?,?,?)",
                    params![id, key, proposal.to_string()],
                )
                .map_err(|_| failed())?;
            }
            p["tags"] = Value::Null;
            p["organize"] = json!(false);
        } else if write {
            p["tags"] = edits
        } else {
            self.overrides.update(c, &id, &edits, false)?;
            p["tags"] = Value::Null;
        }
        Ok(())
    }
    pub(super) fn proposals(&mut self, c: &Ctx, m: &str, p: Value) -> R<Value> {
        let db = open(c)?;
        if m == "tag_proposals" {
            let offset = p["offset"].as_i64().unwrap_or_default();
            let limit = p["limit"].as_i64().unwrap_or(50);
            if offset < 0 || !(1..=1000).contains(&limit) {
                return Err(bad());
            }
            let mut stmt = db
                .prepare(
                    "SELECT proposal FROM tag_proposals ORDER BY song_id,field LIMIT ? OFFSET ?",
                )
                .map_err(|_| failed())?;
            let rows = stmt
                .query_map([limit, offset], |r| r.get::<_, String>(0))
                .map_err(|_| failed())?;
            let mut page = Vec::<Value>::new();
            for row in rows {
                page.push(serde_json::from_str(&row.map_err(|_| failed())?).map_err(|_| failed())?)
            }
            return Ok(json!(page));
        }
        let accept = p["accept"].as_bool().ok_or_else(bad)?;
        let ids: Vec<String> = if p["all"] == true && p.get("ids").is_none() {
            db.prepare("SELECT DISTINCT song_id FROM tag_proposals")
                .map_err(|_| failed())?
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|_| failed())?
                .collect::<Result<_, _>>()
                .map_err(|_| failed())?
        } else if p["all"] != true {
            parse(p["ids"].clone())?
        } else {
            return Err(bad());
        };
        let mut count = 0;
        for id in ids {
            if accept {
                let i = self.index.lookup(&id)?;
                let prior = organize::tags(&self.index.library.tracks[i]);
                let mut edits = json!({});
                let mut stmt = db
                    .prepare("SELECT proposal FROM tag_proposals WHERE song_id=?")
                    .map_err(|_| failed())?;
                for row in stmt
                    .query_map([&id], |r| r.get::<_, String>(0))
                    .map_err(|_| failed())?
                {
                    let row: Value =
                        serde_json::from_str(&row.map_err(|_| failed())?).map_err(|_| failed())?;
                    let field = row["field"].as_str().ok_or_else(bad)?;
                    if self.overrides.editable(&id, field) && row["from"] == prior[field] {
                        edits[field] = row["to"].clone()
                    }
                }
                drop(stmt);
                self.overrides.update(c, &id, &edits, false)?;
                self.refresh_tags(c, &id)?;
            }
            count += db
                .execute("DELETE FROM tag_proposals WHERE song_id=?", [id])
                .map_err(|_| failed())?;
        }
        Ok(json!({"reviewed":count}))
    }
}

#[cfg(all(test, windows))]
#[test]
fn tag_journal_survives_rapid_commits_and_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let c = std::sync::Arc::new(FakeCore::default())
        .ctx("library".parse().unwrap(), dir.path().to_owned());
    let journal = c.data_dir().join("library.sqlite-journal");
    let mut tags = Tags::default();
    for title in ["First", "Corrected", "Accepted"] {
        tags.update(&c, "song", &json!({"title":title}), false)
            .unwrap();
        assert_eq!(std::fs::metadata(&journal).unwrap().len(), 0);
    }
    let mut db = open(&c).unwrap();
    let tx = db.transaction().unwrap();
    tx.execute("DELETE FROM tag_overrides", []).unwrap();
    tx.rollback().unwrap();
    drop(db);
    let recovered = Tags::load(&c).unwrap();
    assert_eq!(recovered.rows["song"]["title"]["value"], "Accepted");
    assert_eq!(std::fs::metadata(journal).unwrap().len(), 0);
}
