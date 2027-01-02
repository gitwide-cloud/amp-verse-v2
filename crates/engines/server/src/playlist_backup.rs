//! Signed, media-authorized playlist snapshots. No audio bytes or client paths.
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
const CAP: usize = 16 * 1024 * 1024;
const CHUNK: usize = 256 * 1024;
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 512
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":-._".contains(&b))
}
fn label(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    id: String,
    name: String,
    kind: String,
    visibility: String,
    options: Options,
    song_ids: Vec<String>,
    public_song_ids: Vec<String>,
    filters: Vec<Rule>,
    #[serde(rename = "crate")]
    group: Option<Group>,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Options {
    #[serde(skip_serializing_if = "Option::is_none")]
    energy_style: Option<String>,
    shuffle: bool,
    repeat: String,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, tag = "type")]
enum Rule {
    Number {
        field: String,
        min: f64,
        max: f64,
    },
    Text {
        field: String,
        terms: String,
        exact: bool,
    },
    Flag {
        field: String,
        value: bool,
    },
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Group {
    entries: Vec<Entry>,
    played: std::collections::BTreeMap<String, u32>,
    play_limit: u32,
    auto_reset: String,
    last_reset: Option<i64>,
    remaining: usize,
    total: usize,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, tag = "type")]
enum Entry {
    Song { id: String },
    Playlist { id: String },
}
fn known_vibe(style: &str) -> bool {
    static VIBES: std::sync::LazyLock<Vec<Value>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../../ui/app/src/lib/vibes.json"))
            .expect("invalid DJ vibe catalogue")
    });
    VIBES.iter().any(|v| v["id"] == style)
}
impl Document {
    fn valid(&self) -> bool {
        if !id(&self.id)
            || !label(&self.name)
            || !matches!(self.kind.as_str(), "crate" | "smart" | "playlist")
            || !matches!(self.visibility.as_str(), "private" | "unlisted" | "public")
            || !matches!(self.options.repeat.as_str(), "off" | "all" | "one")
            || self
                .options
                .energy_style
                .as_deref()
                .is_some_and(|s| !known_vibe(s))
            || (self.kind == "crate") != self.group.is_some()
            || (self.kind != "smart" && !self.filters.is_empty())
            || self.song_ids.len() > 100_000
            || !self.song_ids.iter().all(|s| id(s))
            || self.filters.len() > 256
            || self.filters.iter().any(|f| match f {
                Rule::Text { field, terms, .. } => {
                    !id(field) || terms.len() > 4096 || terms.chars().any(char::is_control)
                }
                Rule::Flag { field, .. } | Rule::Number { field, .. } => !id(field),
            })
            || self.group.as_ref().is_some_and(|g| {
                g.entries.len() > 100_000
                    || !g.played.keys().all(|s| id(s))
                    || !matches!(g.auto_reset.as_str(), "Off" | "WhenFinished" | "NextDay")
                    || g.entries.iter().any(|e| match e {
                        Entry::Song { id: s } | Entry::Playlist { id: s } => !id(s),
                    })
            })
        {
            return false;
        }
        if self.visibility != "public" {
            return self.public_song_ids.is_empty();
        }
        let members = self.song_ids.iter().collect::<HashSet<_>>();
        self.public_song_ids.len() <= 100_000
            && self.public_song_ids.iter().all(|s| members.contains(s))
    }
}
fn documents(raw: &[u8]) -> Result<Vec<Document>> {
    if raw.len() > CAP {
        return Err(bad());
    }
    let docs: Vec<Document> = serde_json::from_slice(raw).map_err(|_| bad())?;
    let mut ids = HashSet::new();
    if docs.len() > 4096 || docs.iter().any(|d| !d.valid() || !ids.insert(&d.id)) {
        return Err(bad());
    }
    Ok(docs)
}
fn store(ctx: &Ctx, device: &str, create: bool) -> Result<Option<Connection>> {
    if !hex(device) {
        return Err(bad());
    }
    let root = ctx.data_dir().join("device-playlists");
    if create {
        fs::create_dir_all(&root).map_err(|_| failed())?;
    }
    if !root.exists() && !create {
        return Ok(None);
    }
    if !root
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_dir())
    {
        return Err(failed());
    }
    let file = root.join(format!("{device}.sqlite3"));
    match file.symlink_metadata() {
        Ok(m) if !m.file_type().is_file() => return Err(failed()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
        }
        Err(_) => return Err(failed()),
        _ => {}
    }
    let db = Connection::open(file).map_err(|_| failed())?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS mirrored(profile TEXT NOT NULL,id TEXT NOT NULL,base TEXT NOT NULL,body BLOB NOT NULL,PRIMARY KEY(profile,id));
        CREATE TABLE IF NOT EXISTS live_snapshot(singleton INTEGER PRIMARY KEY CHECK(singleton=1),hash TEXT NOT NULL,body BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS versions(hash TEXT PRIMARY KEY, body BLOB NOT NULL, created INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS current(singleton INTEGER PRIMARY KEY CHECK(singleton=1),hash TEXT NOT NULL,updated INTEGER NOT NULL);").map_err(|_|failed())?;
    Ok(Some(db))
}
const CURRENT_BODY: &str = "SELECT body FROM versions JOIN current USING(hash) UNION ALL SELECT body FROM live_snapshot JOIN current USING(hash) LIMIT 1";
fn save(ctx: &Ctx, device: &str, raw: &[u8]) -> Result<Value> {
    save_with_limit(ctx, device, raw, 256 * 1024 * 1024)
}
fn save_with_limit(ctx: &Ctx, device: &str, raw: &[u8], history_limit: u64) -> Result<Value> {
    let count = documents(raw)?.len();
    let key = digest(raw);
    let mut db = store(ctx, device, true)?.ok_or_else(failed)?;
    let tx = db.transaction().map_err(|_| failed())?;
    let changed = tx
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM current WHERE hash=?1)",
            [&key],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|_| failed())?;
    if changed {
        let size: u64 = tx
            .query_row(
                "SELECT COALESCE(sum(length(body)),0) FROM versions WHERE hash!=?1",
                [&key],
                |r| r.get(0),
            )
            .map_err(|_| failed())?;
        if size + raw.len() as u64 > history_limit {
            // Preserve every archived version. Only the live slot rolls over at quota.
            tx.execute("INSERT INTO live_snapshot VALUES(1,?1,?2) ON CONFLICT(singleton) DO UPDATE SET hash=excluded.hash,body=excluded.body",params![key,raw]).map_err(|_|failed())?;
        } else {
            tx.execute(
                "INSERT OR IGNORE INTO versions VALUES(?1,?2,?3)",
                params![key, raw, now()],
            )
            .map_err(|_| failed())?;
        }
        tx.execute("INSERT INTO current VALUES(1,?1,?2) ON CONFLICT(singleton) DO UPDATE SET hash=excluded.hash,updated=excluded.updated",params![key,now()]).map_err(|_|failed())?;
    }
    tx.commit().map_err(|_| failed())?;
    Ok(json!({"playlists":count,"bytes":raw.len(),"changed":changed}))
}
#[derive(Default)]
pub(super) struct Transfers(HashMap<String, (String, Vec<u8>, std::time::Instant)>);
impl Transfers {
    pub(super) fn accept(&mut self, ctx: &Ctx, owner: &str, p: &Value) -> Result<Value> {
        let key = p["hash"].as_str().filter(|s| hex(s)).ok_or_else(bad)?;
        let size = p["size"]
            .as_u64()
            .filter(|s| (2..=CAP as u64).contains(s))
            .ok_or_else(bad)? as usize;
        // A signed probe compares only this authenticated device's current snapshot.
        // Older peers can keep sending the existing chunk format unchanged.
        if p["probe"] == true {
            let unchanged = match store(ctx, owner, false)? {
                Some(db) => db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM current JOIN versions USING(hash) WHERE hash=?1 AND length(body)=?2 UNION ALL SELECT 1 FROM current JOIN live_snapshot USING(hash) WHERE hash=?1 AND length(body)=?2)",
                    params![key, size as u64],
                    |r| r.get::<_, bool>(0),
                ).map_err(|_| failed())?,
                None => false,
            };
            return Ok(json!({"unchanged":unchanged}));
        }
        let offset = p["offset"]
            .as_u64()
            .filter(|n| *n < size as u64)
            .ok_or_else(bad)? as usize;
        let data = STANDARD
            .decode(
                p["data"]
                    .as_str()
                    .filter(|s| s.len() <= CHUNK.div_ceil(3) * 4)
                    .ok_or_else(bad)?,
            )
            .map_err(|_| bad())?;
        if data.len() != CHUNK.min(size - offset) {
            return Err(bad());
        }
        self.0.retain(|_, (_, _, at)| at.elapsed().as_secs() < 120);
        if offset == 0 {
            if self.0.len() >= 4 && !self.0.contains_key(owner) {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Please retry playlist backup.",
                ));
            }
            self.0.insert(
                owner.into(),
                (key.to_owned(), vec![], std::time::Instant::now()),
            );
        }
        let (expected, raw, at) = self.0.get_mut(owner).ok_or_else(bad)?;
        if expected != key || raw.len() != offset {
            return Err(bad());
        }
        raw.extend_from_slice(&data);
        *at = std::time::Instant::now();
        if raw.len() < size {
            return Ok(json!({"offset":raw.len()}));
        }
        let (_, raw, _) = self.0.remove(owner).ok_or_else(bad)?;
        if digest(&raw) != key {
            return Err(bad());
        }
        save(ctx, owner, &raw)
    }
}

fn current(ctx: &Ctx, owner: &str) -> Result<Vec<Document>> {
    let Some(db) = store(ctx, owner, false)? else {
        return Ok(vec![]);
    };
    let body: Option<Vec<u8>> = db
        .query_row(CURRENT_BODY, [], |r| r.get(0))
        .optional()
        .map_err(|_| failed())?;
    match body {
        Some(raw) => documents(&raw),
        None => Ok(vec![]),
    }
}
mod mirror;
fn mapped(ctx: &Ctx, owner: &str, source: &str, ids: &[String]) -> Result<Vec<Option<String>>> {
    let path = ctx.data_dir().join("uploads.sqlite3");
    let mut linked = HashMap::new();
    if path.exists() {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| failed())?;
        if db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='backup_links')",[],|r|r.get::<_,bool>(0)).map_err(|_|failed())?{
            let mut stmt=db.prepare("SELECT local_id,song FROM backup_links WHERE device=?1").map_err(|_|failed())?;
            let mut rows=stmt.query([owner]).map_err(|_|failed())?;
            let keys=ids.iter().collect::<HashSet<_>>();
            while let Some(row)=rows.next().map_err(|_|failed())?{
                let key:String=row.get(0).map_err(|_|failed())?;
                if keys.contains(&key){linked.insert(key,row.get::<_,String>(1).map_err(|_|failed())?);}
            }
        }
    }
    let prefix = format!("server:{source}:");
    Ok(ids
        .iter()
        .map(|local| {
            local
                .strip_prefix(&prefix)
                .filter(|_| !source.is_empty())
                .map(str::to_owned)
                .or_else(|| linked.get(local).cloned())
        })
        .collect())
}
#[derive(Default)]
pub(super) struct HostLists {
    active: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    worker: tokio::task::JoinSet<()>,
}
impl HostLists {
    fn read(&self) -> Result<Vec<Document>> {
        let raw = self.active.lock().map_err(|_| failed())?;
        if raw.is_empty() {
            return Ok(vec![]);
        }
        documents(&raw)
    }
    pub(super) fn start(&mut self, ctx: Ctx) {
        self.worker.abort_all();
        let active = self.active.clone();
        self.worker.spawn(async move {
            loop {
                // Never ask Playlists from within an incoming profile request.
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                if let Outcome::Ok(snapshot) =
                    ctx.ask("playlists", "backup_snapshot", json!({})).await
                    && let Ok(raw) = serde_json::to_vec(&snapshot)
                    && let Ok(docs) = documents(&raw)
                    && Server::register_lists(&ctx, "host", docs, HashSet::new(), Value::Null)
                        .await
                        .is_ok()
                    && let Ok(mut slot) = active.lock()
                {
                    *slot = raw;
                } else if let Ok(mut slot) = active.lock() {
                    slot.clear();
                }
            }
        });
    }
}
// Check mapped tracks with Library even when a playlist grant is present.
// A missing mapping has no rating. Never return its metadata to a limited profile.
async fn copy_page(
    ctx: &Ctx,
    owner: &str,
    local: &[String],
    songs: &[Option<String>],
    limits: &Value,
    page: std::ops::Range<usize>,
    row: &mut Value,
) -> Result<()> {
    let unknown_allowed = limits.is_null()
        || limits["admin"] == true
        || limits["no_profiles"] == true
        || (limits["max_rating"] == "adult" && limits["allow_unrated"] == true);
    let mut revision = Sha256::new();
    let mut ids = Vec::new();
    let mut keys = Vec::new();
    let mut total = 0;
    for (locals, mapped) in local.chunks(2000).zip(songs.chunks(2000)) {
        let known = mapped.iter().flatten().collect::<Vec<_>>();
        let mask: Vec<bool> = if known.is_empty() {
            vec![]
        } else {
            parse(ok(ctx
                .ask(
                    "library",
                    "has_songs",
                    json!({"ids":known,"_limits":limits}),
                )
                .await)?)?
        };
        if mask.len() != known.len() {
            return Err(denied());
        }
        let mut permitted = mask.into_iter();
        for (track, song) in locals.iter().zip(mapped) {
            let allowed = if song.is_some() {
                permitted.next().ok_or_else(denied)?
            } else {
                unknown_allowed
            };
            if !allowed {
                continue;
            }
            revision.update(track.as_bytes());
            revision.update([0]);
            if let Some(value) = song {
                revision.update(value.as_bytes());
            }
            revision.update([0]);
            if page.contains(&total) {
                ids.push(song);
                keys.push(digest(
                    format!("{owner}\0{}\0{track}", row["id"]).as_bytes(),
                ));
            }
            total += 1;
        }
    }
    row["revision"] = json!(format!("{:x}", revision.finalize()));
    row["total"] = json!(total);
    row["song_ids"] = json!(ids);
    row["slot_keys"] = json!(keys);
    Ok(())
}
impl Server {
    pub(super) async fn send_playlists(&self, ctx: &Ctx, source: &str) -> Result<Value> {
        let docs = ok(ctx
            .ask("playlists", "backup_snapshot", json!({"source":source}))
            .await)?;
        let raw = serde_json::to_vec(&docs).map_err(|_| failed())?;
        let mut checked = documents(&raw)?;
        match self.upload_playlists(ctx, &raw).await {
            // Older servers reject the whole batch if any list has a vibe.
            Err(e)
                if e.code == ErrorCode::BadParams
                    && checked.iter().any(|d| d.options.energy_style.is_some()) =>
            {
                for d in &mut checked {
                    d.options.energy_style = None;
                }
                let legacy = serde_json::to_vec(&checked).map_err(|_| failed())?;
                self.upload_playlists(ctx, &legacy).await
            }
            result => result,
        }
    }
    async fn upload_playlists(&self, ctx: &Ctx, raw: &[u8]) -> Result<Value> {
        let hash = digest(raw);
        if let Ok(reply) = self
            .send(
                ctx,
                "playlist_backup",
                json!({"probe":true,"hash":hash,"size":raw.len()}),
            )
            .await
            && reply["unchanged"] == true
        {
            return Ok(
                json!({"bytes":raw.len(),"playlists":documents(raw)?.len(),"changed":false}),
            );
        }
        for (i, part) in raw.chunks(CHUNK).enumerate() {
            let offset = i * CHUNK;
            let ack=self.send(ctx,"playlist_backup",json!({"offset":offset,"size":raw.len(),"hash":hash,"data":STANDARD.encode(part)})).await?;
            if offset + part.len() == raw.len() {
                if ack["bytes"] != raw.len() || !ack["changed"].is_boolean() {
                    return Err(failed());
                }
                return Ok(ack);
            }
            if ack["offset"] != offset + part.len() {
                return Err(failed());
            }
        }
        Err(bad())
    }
    pub(super) async fn register_snapshot(ctx: &Ctx, device: &str) -> Result<()> {
        let has_edits = store(ctx, device, false)?
            .ok_or_else(failed)?
            .query_row("SELECT EXISTS(SELECT 1 FROM mirrored)", [], |r| {
                r.get::<_, bool>(0)
            })
            .map_err(|_| failed())?;
        let identity = if has_edits {
            profile_identity(ctx, device, &Value::Null).await?
        } else {
            Value::Null
        };
        let (docs, edits) = mirror::read(ctx, device, identity["profile"].as_str())?;
        Self::register_lists(ctx, device, docs, edits, identity["profile"].clone()).await
    }
    async fn register_lists(
        ctx: &Ctx,
        device: &str,
        docs: Vec<Document>,
        edits: HashSet<String>,
        expected_profile: Value,
    ) -> Result<()> {
        let snapshot = docs
            .into_iter()
            .map(|d| {
                json!({"id":format!("{device}:{}",d.id),"device":device,"name":d.name,
                "kind":if d.kind=="crate"{"crate"}else{"playlist"},"mirrored":edits.contains(&d.id),"mirror_version":if edits.contains(&d.id){mirror::revision(&d).ok()}else{None},"smart":d.kind=="smart","visibility":d.visibility,
                "count":if d.visibility=="public"{d.public_song_ids.len()}else{d.song_ids.len()}})
            })
            .collect::<Vec<_>>();
        match ctx.ask("icq","profile_dispatch",json!({"method":"share_register","device":device,"params":{"device":device,"snapshot":snapshot,"expected_profile":expected_profile}})).await{
            Outcome::Ok(_)=>Ok(()),
            Outcome::Error(e) if e.code==ErrorCode::NotInstalled=>Ok(()),
            Outcome::Error(e)=>Err(e),
        }
    }
    pub(super) async fn device_playlists(
        &mut self,
        ctx: &Ctx,
        viewer: Option<&str>,
        p: &Value,
    ) -> Result<Value> {
        let target = p
            .get("device")
            .map(|v| v.as_str().ok_or_else(bad))
            .transpose()?
            .or(viewer)
            .ok_or_else(bad)?;
        let wanted = p
            .get("id")
            .map(|v| v.as_str().ok_or_else(bad))
            .transpose()?;
        let offset = p["offset"].as_u64().unwrap_or(0).min(1_000_000) as usize;
        let limit = p["limit"].as_u64().unwrap_or(100).clamp(1, 200) as usize;
        // Resolve the viewer even for their own legacy snapshots. The original
        // device ID proves ownership, not the current profile's content limit.
        let limits = match viewer {
            Some(v) => profile_limits(ctx, v).await?,
            None => Value::Null,
        };
        let restricted =
            !limits.is_null() && limits["admin"] != true && limits["no_profiles"] != true;
        let all = target == "public";
        let owners = if all {
            if wanted.is_some() {
                return Err(bad());
            }
            self.registry()?
                .devices()
                .as_array()
                .ok_or_else(failed)?
                .iter()
                .filter(|v| v["media_access"] == true && v["revoked"] == false)
                .filter_map(|v| v["id"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        } else {
            if target != "host"
                && (!hex(target)
                    || viewer.is_some() && !self.registry()?.controller_media(target)?)
            {
                return Err(denied());
            }
            vec![target.to_string()]
        };
        let mut items = vec![];
        let mut total = 0;
        for owner in owners {
            let v = viewer.unwrap_or("host");
            let own = viewer.is_none() || (v == owner && !p["from_profile"].is_string());
            let mut policy = match ctx
                .ask(
                    "icq",
                    "profile_dispatch",
                    json!({"method":"playlist_access","device":v,"params":{"owner_device":owner}}),
                )
                .await
            {
                Outcome::Ok(policy) => policy,
                Outcome::Error(e) if e.code == ErrorCode::NotInstalled => {
                    if !own {
                        profile_identity(ctx, v, &Value::Null).await?;
                    }
                    json!({"mode":"public"})
                }
                Outcome::Error(e) => return Err(e),
            };
            if own {
                policy["mode"] = json!("all");
            }
            if viewer.is_some()
                && ((owner == "host" && !policy["owner"].is_string())
                    || (p["from_profile"].is_string() && p["from_profile"] != policy["owner"]))
            {
                return Err(denied());
            }
            if !matches!(policy["mode"].as_str(), Some("all" | "public")) {
                continue;
            }
            let private = !all && policy["mode"] == "all";
            let editing = p.get("profile_edit").is_some();
            if editing {
                let actor = viewer.ok_or_else(denied)?;
                let profile = policy["owner"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(denied)?;
                if !private
                    || wanted.is_none()
                    || owner == "host"
                    || p["from_profile"] != profile
                    || profile_identity(ctx, actor, &Value::Null).await?["profile"] != profile
                {
                    return Err(denied());
                }
            }
            let (docs, edits) = if owner == "host" {
                (self.collections.host_lists.read()?, HashSet::new())
            } else {
                mirror::read(
                    ctx,
                    &owner,
                    policy["owner"]
                        .as_str()
                        .or_else(|| p["from_profile"].as_str()),
                )?
            };
            for d in docs {
                let key = format!("{owner}:{}", d.id);
                if d.kind == "smart"
                    && policy["deleted_stations"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|id| id == &key))
                {
                    continue;
                }
                let visibility = policy["overrides"][&key].as_str().unwrap_or(&d.visibility);
                let granted = !all
                    && visibility == "unlisted"
                    && policy["grants"]
                        .as_array()
                        .is_some_and(|g| g.iter().any(|id| id == &key));
                if !private && !granted && visibility != "public" {
                    continue;
                }
                let mut row = json!({"device":owner,"id":d.id,"kind":d.kind,"name":d.name,"visibility":visibility});
                if let Some(wanted) = wanted {
                    if d.id != wanted {
                        continue;
                    }
                    if private && edits.contains(&d.id) {
                        row["mirror_version"] = json!(mirror::revision(&d)?);
                    }
                    let source = self
                        .listener
                        .as_ref()
                        .map(|l| digest(l.certificate.as_bytes()))
                        .unwrap_or_default();
                    let local = if private || granted {
                        &d.song_ids
                    } else {
                        &d.public_song_ids
                    };
                    let songs = if owner == "host" {
                        local.iter().cloned().map(Some).collect()
                    } else {
                        mapped(ctx, &owner, &source, local)?
                    };
                    if editing {
                        if d.kind != "playlist" {
                            return Err(denied());
                        }
                        let op = &p["profile_edit"];
                        if restricted {
                            for group in songs.chunks(2000) {
                                let ids = group.iter().flatten().collect::<Vec<_>>();
                                let mask: Vec<bool> = parse(ok(ctx
                                    .ask(
                                        "library",
                                        "has_songs",
                                        json!({"ids":ids,"_limits":limits}),
                                    )
                                    .await)?)?;
                                if ids.len() != group.len()
                                    || mask.len() != ids.len()
                                    || mask.contains(&false)
                                {
                                    return Err(ApiError::new(
                                        ErrorCode::Denied,
                                        "Some tracks are unavailable. Editing would change hidden songs.",
                                    ));
                                }
                            }
                        }
                        if op["action"] != "get" {
                            mirror::write(
                                ctx,
                                (&owner, viewer.ok_or_else(denied)?),
                                policy["owner"].as_str().ok_or_else(denied)?,
                                &d,
                                op,
                                &source,
                                &limits,
                            )
                            .await?;
                            return Ok(json!({"saved":true}));
                        }
                        row["edit_revision"] = json!(mirror::revision(&d)?);
                    }
                    if !restricted && p["from_profile"].is_string() && p["copy_slots"] != true {
                        row["revision"] =
                            json!(digest(&serde_json::to_vec(&songs).map_err(|_| failed())?));
                    }
                    if p["copy_slots"] == true && p["from_profile"].is_string() && !editing {
                        copy_page(
                            ctx,
                            &owner,
                            local,
                            &songs,
                            &limits,
                            offset..offset + limit,
                            &mut row,
                        )
                        .await?;
                    } else if restricted {
                        let mut visible = Vec::new();
                        let total = songs.len();
                        let mapped: Vec<_> = songs.into_iter().flatten().collect();
                        for ids in mapped.chunks(2000) {
                            let mask: Vec<bool> = parse(ok(ctx
                                .ask("library", "has_songs", json!({"ids":ids,"_limits":limits}))
                                .await)?)?;
                            if mask.len() != ids.len() {
                                return Err(denied());
                            }
                            visible.extend(
                                ids.iter()
                                    .zip(mask)
                                    .filter_map(|(id, allow)| allow.then_some(id)),
                            );
                        }
                        if p["from_profile"].is_string() {
                            row["revision"] =
                                json!(digest(&serde_json::to_vec(&visible).map_err(|_| failed())?));
                        }
                        row["hidden_for_profile"] = json!(total - visible.len());
                        row["total"] = json!(visible.len());
                        row["song_ids"] = json!(
                            visible
                                .into_iter()
                                .skip(offset)
                                .take(limit)
                                .collect::<Vec<_>>()
                        );
                    } else if private {
                        row["filters"] = json!(d.filters);
                        row["options"] = json!(d.options);
                        row["crate"] = json!(d.group);
                        row["local_ids"] =
                            json!(local.iter().skip(offset).take(limit).collect::<Vec<_>>());
                        row["total"] = json!(songs.len());
                        row["song_ids"] = json!(
                            songs
                                .into_iter()
                                .skip(offset)
                                .take(limit)
                                .collect::<Vec<_>>()
                        );
                    } else {
                        let songs = songs.into_iter().flatten().collect::<Vec<_>>();
                        row["total"] = json!(songs.len());
                        row["song_ids"] = json!(
                            songs
                                .into_iter()
                                .skip(offset)
                                .take(limit)
                                .collect::<Vec<_>>()
                        );
                    }
                    if serde_json::to_vec(&row).map_err(|_| failed())?.len() > 850000 {
                        return Err(ApiError::new(
                            ErrorCode::BadParams,
                            "The playlist details exceed the device message limit.",
                        ));
                    }
                    return Ok(row);
                }
                if total >= offset && items.len() < limit {
                    items.push(row);
                }
                total += 1;
            }
        }
        if wanted.is_some() {
            return Err(ApiError::new(ErrorCode::NotFound, "Playlist unavailable."));
        }
        Ok(json!({"items":items,"total":total}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn stopping_server_discards_partial_transfers_and_invalidates_catalog_jobs() {
        let mut server = Server::new(true);
        let generation = Arc::downgrade(&server.catalog_sync.catalog_generation);
        server.collections.playlist_transfers.0.insert(
            "phone".into(),
            ("list".into(), vec![1], std::time::Instant::now()),
        );
        server.stop().await;
        assert!(server.collections.playlist_transfers.0.is_empty());
        assert!(generation.upgrade().is_none());
    }

    fn doc(n: &str, visibility: &str) -> Value {
        json!({"id":n,"name":n,"kind":"playlist","visibility":visibility,"song_ids":["a","b","a"],"public_song_ids":if visibility=="public"{json!(["a","a"])}else{json!([])},"options":{"shuffle":false,"repeat":"off"},"filters":[],"crate":null})
    }
    #[test]
    fn playlist_vibe_survives_sync_without_relaxing_validation() {
        let mut rows = json!([doc("plain", "private"), doc("mix", "private")]);
        rows[1]["options"]["energy_style"] = json!("chill");
        let checked = documents(&serde_json::to_vec(&rows).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(checked).unwrap(), rows);
        rows[1]["options"]["energy_style"] = json!("unknown");
        assert!(documents(&serde_json::to_vec(&rows).unwrap()).is_err());
    }
    #[test]
    fn full_history_retains_archive_and_updates_live_lists() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), dir.path().into());
        let device = "a".repeat(64);
        let snapshot = |name| serde_json::to_vec(&[doc(name, "private")]).unwrap();
        let first = snapshot("first");
        save(&ctx, &device, &first).unwrap();
        for name in ["second", "third", "first"] {
            let raw = snapshot(name);
            let result = save_with_limit(&ctx, &device, &raw, first.len() as u64).unwrap();
            assert_eq!(result["changed"], true);
            assert_eq!(current(&ctx, &device).unwrap()[0].id, name);
            assert_eq!(
                save_with_limit(&ctx, &device, &raw, first.len() as u64).unwrap()["changed"],
                false
            );
        }
        let db = store(&ctx, &device, false).unwrap().unwrap();
        assert_eq!(
            db.query_row("SELECT body FROM versions", [], |r| r.get::<_, Vec<u8>>(0))
                .unwrap(),
            first
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM live_snapshot", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    fn packet(raw: &[u8]) -> Value {
        json!({"hash":digest(raw),"size":raw.len(),"offset":0,"data":STANDARD.encode(raw)})
    }
    #[tokio::test]
    async fn playlist_backup_is_per_device_signed_private_and_never_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), dir.path().into());
        let mut host = Server::new(true);
        host.auth = Some(auth::Auth::open(dir.path()).unwrap());
        let first = auth::device_key().unwrap();
        let second = auth::device_key().unwrap();
        let mut enroll = |k: &SigningKey| {
            host.registry()
                .unwrap()
                .register(
                    &STANDARD.encode(k.verifying_key().to_bytes()),
                    Some("Test"),
                    now(),
                )
                .unwrap()
        };
        let a = enroll(&first);
        let b = enroll(&second);
        let addr = "127.0.0.1:18791".parse().unwrap();
        let send = |data: &[u8]| auth::sign(&first, &a, "playlist_backup", packet(data), now());
        let browse = |p: Value| auth::sign(&second, &b, "device_playlists", p, now());
        let data = serde_json::to_vec(&vec![
            doc("p", "public"),
            doc("u", "unlisted"),
            doc("secret", "private"),
        ])
        .unwrap();
        assert_eq!(
            host.incoming(&ctx, addr, &send(&data)).await.unwrap()["changed"],
            true
        );
        assert_eq!(
            host.incoming(&ctx, addr, &send(&data)).await.unwrap()["changed"],
            false
        );
        let probe = |key: &SigningKey, device: &str, raw: &[u8]| {
            auth::sign(
                key,
                device,
                "playlist_backup",
                json!({"probe":true,"hash":digest(raw),"size":raw.len()}),
                now(),
            )
        };
        assert_eq!(
            host.incoming(&ctx, addr, &probe(&first, &a, &data))
                .await
                .unwrap()["unchanged"],
            true
        );
        assert_eq!(
            host.incoming(&ctx, addr, &probe(&second, &b, &data))
                .await
                .unwrap()["unchanged"],
            false
        );
        assert_eq!(
            host.incoming(&ctx, addr, &probe(&first, &a, b"[]"))
                .await
                .unwrap()["unchanged"],
            false
        );
        let raw2 = serde_json::to_vec(&vec![doc("own", "private")]).unwrap();
        save(&ctx, &b, &raw2).unwrap();
        assert_eq!(current(&ctx, &b).unwrap().len(), 1);
        assert_eq!(current(&ctx, &a).unwrap().len(), 3);
        fake.replies.lock().unwrap().insert(
            "icq.profile_dispatch".into(),
            Outcome::Ok(
                json!({"profile":"two","owner":"one","mode":"public","limits":{"admin":true}}),
            ),
        );
        let mut copy =
            json!({"device":a,"from_profile":"one","id":"p","copy_slots":true,"limit":1});
        let first = host.device_playlists(&ctx, Some(&b), &copy).await.unwrap();
        assert_eq!(first["total"], 2);
        assert_eq!(first["song_ids"], json!([null]));
        assert!(first.get("local_ids").is_none());
        assert!(hex(first["slot_keys"][0].as_str().unwrap()));
        copy["offset"] = json!(1);
        let next = host.device_playlists(&ctx, Some(&b), &copy).await.unwrap();
        assert_eq!(next["revision"], first["revision"]);
        assert_eq!(next["slot_keys"], first["slot_keys"]);
        fake.replies.lock().unwrap().insert(
            "icq.profile_dispatch".into(),
            Outcome::Ok(json!({"profile":"two","owner":"one","mode":"public","limits":{"admin":false,"max_rating":"adult","allow_unrated":true}})),
        );
        assert_eq!(
            host.device_playlists(&ctx, Some(&b), &copy).await.unwrap()["total"],
            2
        );
        fake.replies.lock().unwrap().insert(
            "icq.profile_dispatch".into(),
            Outcome::Ok(json!({"profile":"two","owner":"one","mode":"public","limits":{"admin":false,"max_rating":"all","allow_unrated":false}})),
        );
        let limited = host.device_playlists(&ctx, Some(&b), &copy).await.unwrap();
        assert_eq!(limited["total"], 0);
        assert_eq!(limited["slot_keys"], json!([]));
        copy["id"] = json!("secret");
        assert!(host.device_playlists(&ctx, Some(&b), &copy).await.is_err());
        // Managing another profile permits browsing but never profile edits.
        let mut edit =
            json!({"device":a,"from_profile":"one","id":"secret","profile_edit":{"action":"get"}});
        fake.replies.lock().unwrap().insert(
            "icq.profile_dispatch".into(),
            Outcome::Ok(
                json!({"profile":"two","owner":"one","mode":"all","limits":{"admin":true}}),
            ),
        );
        assert!(host.device_playlists(&ctx, Some(&b), &edit).await.is_err());
        fake.replies.lock().unwrap().insert(
            "icq.profile_dispatch".into(),
            Outcome::Ok(
                json!({"profile":"one","owner":"one","mode":"all","limits":{"admin":true}}),
            ),
        );
        let original = host.device_playlists(&ctx, Some(&b), &edit).await.unwrap();
        edit["profile_edit"] =
            json!({"action":"rename","name":"Updated","revision":original["edit_revision"]});
        assert_eq!(
            host.device_playlists(&ctx, Some(&b), &edit).await.unwrap()["saved"],
            true
        );
        assert!(host.device_playlists(&ctx, Some(&b), &edit).await.is_err());
        edit["profile_edit"] = json!({"action":"get"});
        assert_eq!(
            host.device_playlists(&ctx, Some(&a), &edit).await.unwrap()["name"],
            "Updated"
        );
        fake.replies.lock().unwrap().remove("icq.profile_dispatch");
        let conn = Connection::open(ctx.data_dir().join("uploads.sqlite3")).unwrap();
        conn.execute_batch("CREATE TABLE backup_links(device TEXT,local_id TEXT,song TEXT,PRIMARY KEY(device,local_id))").unwrap();
        for (device, song) in [(&a, "S1"), (&b, "S2")] {
            conn.execute(
                "INSERT INTO backup_links VALUES(?1,'a',?2)",
                params![device, song],
            )
            .unwrap();
        }
        let own = host
            .device_playlists(&ctx, Some(&a), &json!({"id":"secret"}))
            .await
            .unwrap();
        assert_eq!(own["local_ids"], json!(["a", "b", "a"]));
        assert_eq!(own["song_ids"], json!(["S1", null, "S1"]));
        fake.replies.lock().unwrap().insert(
            "icq.profile_dispatch".into(),
            Outcome::Ok(json!({"limits":{"admin":false,"max_rating":"all"}})),
        );
        assert!(
            host.device_playlists(&ctx, Some(&a), &json!({"id":"secret"}))
                .await
                .is_err()
        );
        fake.replies.lock().unwrap().insert(
            "library.has_songs".into(),
            Outcome::Ok(json!([false, false])),
        );
        let filtered = host
            .device_playlists(&ctx, Some(&a), &json!({"id":"secret"}))
            .await
            .unwrap();
        assert_eq!(filtered["song_ids"], json!([]));
        assert_eq!(filtered["hidden_for_profile"], 3);
        for key in ["filters", "options", "local_ids", "crate"] {
            assert!(filtered.get(key).is_none())
        }
        fake.replies.lock().unwrap().clear();
        let shared = host
            .incoming(&ctx, addr, &browse(json!({"device":"public"})))
            .await
            .unwrap();
        assert_eq!(shared["total"], 1);
        for key in ["secret", "u"] {
            assert!(
                host.incoming(&ctx, addr, &browse(json!({"device":a,"id":key})))
                    .await
                    .is_err()
            );
        }
        let public = host
            .incoming(&ctx, addr, &browse(json!({"device":a,"id":"p"})))
            .await
            .unwrap();
        assert_eq!(public["song_ids"], json!(["S1", "S1"]));
        assert!(public.get("local_ids").is_none() && public.get("filters").is_none());
        let mut station = doc("radio", "public");
        station["kind"] = json!("smart");
        *host.collections.host_lists.active.lock().unwrap() =
            serde_json::to_vec(&vec![station, doc("keep", "public")]).unwrap();
        fake.replies.lock().unwrap().insert("icq.profile_dispatch".into(),Outcome::Ok(json!({"limits":{"admin":true},"mode":"all","owner":"dad","deleted_stations":["host:radio"]})));
        for viewer in [None, Some(b.as_str())] {
            assert!(
                host.device_playlists(&ctx, viewer, &json!({"device":"host","id":"radio"}))
                    .await
                    .is_err()
            );
            assert_eq!(
                host.device_playlists(&ctx, viewer, &json!({"device":"host"}))
                    .await
                    .unwrap()["total"],
                1
            );
        }
        *host.collections.host_lists.active.lock().unwrap() = data.clone();
        fake.replies.lock().unwrap().insert(
            "icq.profile_dispatch".into(),
            Outcome::Ok(json!({"limits":{"admin":true},"mode":"public","owner":"dad"})),
        );
        let host_page = host
            .incoming(
                &ctx,
                addr,
                &browse(json!({"device":"host","id":"p","from_profile":"dad"})),
            )
            .await
            .unwrap();
        assert_eq!(host_page["song_ids"], json!(["a", "a"]));
        for (id, owner) in [("p", "other"), ("secret", "dad")] {
            assert!(
                host.incoming(
                    &ctx,
                    addr,
                    &browse(json!({"device":"host","id":id,"from_profile":owner}))
                )
                .await
                .is_err()
            );
        }
        fake.replies.lock().unwrap().clear();
        let mut invalid = doc("other", "public");
        invalid["path"] = json!("unsafe");
        assert!(
            host.incoming(&ctx, addr, &send(&serde_json::to_vec(&[invalid]).unwrap()))
                .await
                .is_err()
        );
        assert_eq!(current(&ctx, &a).unwrap().len(), 3);
        assert!(
            host.incoming(&ctx, "203.0.113.1:12".parse().unwrap(), &send(&data))
                .await
                .is_err()
        );
        host.registry()
            .unwrap()
            .set_controller_media(&b, false)
            .unwrap();
        assert!(
            host.incoming(&ctx, addr, &browse(json!({"device":"public"})))
                .await
                .is_err()
        );
        assert!(host.incoming(&ctx, addr, &send(b"[]")).await.is_ok());
        let conn = store(&ctx, &a, false).unwrap().unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM versions", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            2
        );
        host.registry().unwrap().revoke(&a).unwrap();
        assert!(host.incoming(&ctx, addr, &send(&data)).await.is_err());
    }
    #[test]
    fn playlist_backup_chunks_are_checked_before_commit() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Arc::new(FakeCore::default()).ctx("server".parse().unwrap(), dir.path().into());
        let owner = "a".repeat(64);
        let mut transfers = Transfers::default();
        let mut record = doc("smart", "private");
        record["kind"] = json!("smart");
        record["filters"] = json!([{"type":"Flag","field":"Analyzed","value":true}]);
        record["song_ids"] = json!(vec!["abcdef"; 40000]);
        let data = serde_json::to_vec(&[record]).unwrap();
        let part = |offset: usize| json!({"hash":digest(&data),"offset":offset,"size":data.len(),"data":STANDARD.encode(&data[offset..(offset+CHUNK).min(data.len())])});
        transfers.accept(&ctx, &owner, &part(0)).unwrap();
        assert!(current(&ctx, &owner).unwrap().is_empty());
        assert!(
            transfers
                .accept(&ctx, &"b".repeat(64), &part(CHUNK))
                .is_err()
        );
        transfers.accept(&ctx, &owner, &part(CHUNK)).unwrap();
        assert_eq!(current(&ctx, &owner).unwrap()[0].song_ids.len(), 40000);
    }
}
