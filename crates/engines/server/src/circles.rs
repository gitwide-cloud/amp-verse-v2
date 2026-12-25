//! Local Circles database and a deliberately narrow public playlist projection.
//! Persist references, never song snapshots. Every read rechecks visibility.
pub mod transport;
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub struct Circles;
const MAX_LISTS: usize = 50;
const MAX_TRACKS: usize = 500;

fn database(_: rusqlite::Error) -> ApiError {
    ApiError::new(ErrorCode::Failed, "Could not read or save circles.")
}
fn missing() -> ApiError {
    ApiError::new(
        ErrorCode::NotFound,
        "That circle or shared playlist is unavailable.",
    )
}
fn unsupported() -> ApiError {
    ApiError::new(
        ErrorCode::NotImplemented,
        "This build supports local circle playlist previews only.",
    )
}
fn id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn open(ctx: &Ctx) -> Result<Connection> {
    let dir = ctx.data_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|_| ApiError::new(ErrorCode::Failed, "Could not open the circle database."))?;
    let db = Connection::open(dir.join("circles.sqlite3")).map_err(database)?;
    db.execute_batch("PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS circles(id TEXT PRIMARY KEY,name TEXT NOT NULL,owner TEXT NOT NULL,lists INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS shares(item TEXT PRIMARY KEY,circle TEXT NOT NULL REFERENCES circles(id) ON DELETE CASCADE,playlist TEXT NOT NULL,at INTEGER NOT NULL,UNIQUE(circle,playlist));").map_err(database)?;
    Ok(db)
}
fn label(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    !s.trim().is_empty()
        && s.len() <= 200
        && !s.chars().any(char::is_control)
        && !s.contains(['/', '\\', ':', '=', '@', '?', '#', '%'])
        && !s.split_whitespace().any(|word| word.len() > 40)
        && ![
            "token",
            "password",
            "passphrase",
            "secret",
            "bearer ",
            "ghp_",
            "github_pat_",
            "api_key",
            "private key",
            "data:",
            "base64",
            ".pdf",
            ".epub",
            ".mp4",
        ]
        .iter()
        .any(|p| lower.contains(p))
}
fn field<'a>(p: &'a Value, k: &str) -> Result<&'a str> {
    p[k].as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 512)
        .ok_or_else(bad)
}
fn card(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let owner: String = row.get(2)?;
    let lists: bool = row.get(3)?;
    Ok(
        json!({"id":id,"name":name,"members":[{"id":owner,"name":"This server","online":true,"me":true}],
    "transport":"database","last_sync":null,"share":CircleShare{lists,..Default::default()}}),
    )
}
fn get(db: &Connection, id: &str) -> Result<Value> {
    db.query_row(
        "SELECT id,name,owner,lists FROM circles WHERE id=?",
        [id],
        card,
    )
    .optional()
    .map_err(database)?
    .ok_or_else(missing)
}
fn rows(db: &Connection, circle: &str) -> Result<Vec<(String, String, i64)>> {
    let mut stmt = db
        .prepare("SELECT item,playlist,at FROM shares WHERE circle=? ORDER BY at DESC,item")
        .map_err(database)?;
    stmt.query_map([circle], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(database)?
        .collect::<rusqlite::Result<_>>()
        .map_err(database)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Song {
    title: String,
    artist: String,
    audio_hash: String,
    duration_ms: u64,
}

impl Song {
    fn valid(&self) -> bool {
        label(&self.title)
            && (self.artist.is_empty() || label(&self.artist))
            && self.audio_hash.len() == 16
            && self.audio_hash.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=86_400_000).contains(&self.duration_ms)
    }
}

async fn projection(ctx: &Ctx, playlist: &str, item: &str, at: i64) -> Result<Value> {
    let data = ok(ctx
        .ask(
            "playlists",
            "get",
            json!({"id":playlist,"offset":0,"limit":MAX_TRACKS}),
        )
        .await)?;
    let list = &data["playlist"];
    let name = field(list, "name")?;
    if list["id"] != playlist || !label(name) {
        return Err(missing());
    }
    let ids: Vec<String> = parse(data["song_ids"].clone())?;
    if ids.len() > MAX_TRACKS || data["total"].as_u64() != Some(ids.len() as u64) {
        return Err(bad());
    }
    let mut songs: Vec<Song> = parse(ok(ctx
        .ask(
            "library",
            "circle_tracks",
            json!({"playlist":playlist,"ids":ids}),
        )
        .await)?)?;
    if songs.len() > ids.len() {
        return Err(bad());
    }
    songs.retain(Song::valid);
    if songs.is_empty() {
        return Err(missing());
    }
    Ok(json!({"id":item,"name":name,"visibility":"public","updated":at,"songs":songs}))
}

async fn run(ctx: &Ctx, method: &str, p: Value) -> Result<Value> {
    let db = open(ctx)?;
    if method == "list" {
        let mut stmt = db
            .prepare("SELECT id,name,owner,lists FROM circles ORDER BY name,id")
            .map_err(database)?;
        let cards = stmt
            .query_map([], card)
            .map_err(database)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(database)?;
        return Ok(Value::Array(cards));
    }
    if method == "create" {
        let name = field(&p, "name")?.trim();
        if !label(name) || p.as_object().is_none_or(|o| o.len() != 1) {
            return Err(bad());
        }
        let circle = id();
        db.execute(
            "INSERT INTO circles(id,name,owner) VALUES(?,?,?)",
            params![circle, name, id()],
        )
        .map_err(database)?;
        ctx.announce("circles.changed", json!({"id":circle}));
        return get(&db, &circle);
    }
    if method == "import" {
        let item = field(&p, "item")?;
        let (playlist,at):(String,i64)=db.query_row("SELECT playlist,at FROM shares JOIN circles ON shares.circle=circles.id WHERE item=? AND circles.lists=1",[item],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(database)?.ok_or_else(missing)?;
        let doc = projection(ctx, &playlist, item, at).await?;
        return ok(ctx.ask("playlists", "receive_circle", doc).await);
    }
    let circle = field(&p, "id")?;
    let info = get(&db, circle)?;
    let reply = match method {
        "leave" => {
            transport::connector::enrollment::forget(&db, circle)?;
            db.execute("DELETE FROM circles WHERE id=?", [circle])
                .map_err(database)?;
            json!({})
        }
        "set" => {
            let share: CircleShare = parse(p["share"].clone())?;
            if share.tags || share.analysis || share.notes || share.skins || share.addons {
                return Err(unsupported());
            }
            let tx = db.unchecked_transaction().map_err(database)?;
            tx.execute(
                "UPDATE circles SET lists=? WHERE id=?",
                params![share.lists, circle],
            )
            .map_err(database)?;
            if !share.lists {
                tx.execute("DELETE FROM shares WHERE circle=?", [circle])
                    .map_err(database)?;
            }
            tx.commit().map_err(database)?;
            get(&db, circle)?
        }
        "feed" => {
            let limit = p["limit"]
                .as_u64()
                .filter(|n| (1..=50).contains(n))
                .ok_or_else(bad)? as usize;
            let offset = p["offset"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(bad)?;
            let mut items = vec![];
            if info["share"]["lists"] == true {
                for (item, playlist, at) in rows(&db, circle)? {
                    let result = match projection(ctx, &playlist, &item, at).await {
                        Ok(data) => data,
                        Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::Denied) => {
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    items.push(json!({"item":item,"kind":if playlist.starts_with("crate:"){"crate"}else{"playlist"},"title":result["name"],"from":info["members"][0]["id"],"at":at,"entries":result["songs"].as_array().map(Vec::len)}));
                }
            }
            let total = items.len();
            return Ok(
                json!({"items":items.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),"total":total}),
            );
        }
        _ if info["share"]["lists"] != true => return Err(denied()),
        "share_playlist" => {
            let playlist = field(&p, "playlist")?;
            let entries = rows(&db, circle)?;
            let item = match entries.iter().find(|(_, v, _)| v == playlist) {
                Some((item, _, _)) => item.clone(),
                None if entries.len() >= MAX_LISTS => return Err(bad()),
                None => id(),
            };
            let at = (now() * 1000) as i64;
            let preview = projection(ctx, playlist, &item, at).await?;
            db.execute("INSERT INTO shares(item,circle,playlist,at) VALUES(?,?,?,?) ON CONFLICT(item) DO UPDATE SET at=excluded.at",params![item,circle,playlist,at]).map_err(database)?;
            json!({"item":item,"entries":preview["songs"].as_array().map(Vec::len)})
        }
        "playlist" => {
            let item = field(&p, "item")?;
            let (_, playlist, at) = rows(&db, circle)?
                .into_iter()
                .find(|(key, _, _)| key == item)
                .ok_or_else(missing)?;
            return projection(ctx, &playlist, item, at).await;
        }
        "withdraw" => {
            if db
                .execute(
                    "DELETE FROM shares WHERE circle=? AND item=?",
                    params![circle, field(&p, "item")?],
                )
                .map_err(database)?
                == 0
            {
                return Err(missing());
            }
            json!({})
        }
        _ => return Err(bad()),
    };
    ctx.announce("circles.changed", json!({"id":circle}));
    Ok(reply)
}

#[async_trait::async_trait]
impl Engine for Circles {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "circles".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            module: Some("server".parse().unwrap()),
            methods: [
                "list",
                "create",
                "set",
                "leave",
                "feed",
                "share_playlist",
                "import",
                "withdraw",
                "playlist",
            ]
            .map(|name| MethodSpec {
                timeout_ms: 120000,
                allowed: if name == "share_playlist" {
                    vec![OriginKind::LocalUi, OriginKind::Engine]
                } else {
                    vec![OriginKind::LocalUi]
                },
                ..MethodSpec::local(name)
            })
            .into(),
            topics: vec!["circles.changed".into()],
            depends_on: vec![
                "server".parse().unwrap(),
                "library".parse().unwrap(),
                "playlists".parse().unwrap(),
            ],
            topic_permissions: Default::default(),
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<()> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        let allowed = match &req.origin {
            Origin::LocalUi => true,
            Origin::Engine { engine } => {
                engine.as_str() == "playlists" && req.method == "share_playlist"
            }
            _ => false,
        };
        if !allowed {
            return Outcome::Error(denied());
        }
        match run(ctx, &req.method, req.params).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[tokio::test]
    async fn public_projection_is_live_and_private_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let c = core.ctx("circles".parse().unwrap(), dir.path().into());
        let card = run(&c, "create", json!({"name":"Friends"})).await.unwrap();
        let id = &card["id"];
        assert_eq!(card["share"]["lists"], false);
        assert_eq!(run(&c, "list", json!({})).await.unwrap()[0], card);
        let args = json!({"id":id,"playlist":"local-source"});
        assert_eq!(
            run(&c, "share_playlist", args.clone())
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        assert!(core.calls.lock().unwrap().is_empty());
        let set = |lists| json!({"id":id,"share":CircleShare{lists,..Default::default()}});
        run(&c, "set", set(true)).await.unwrap();
        core.replies.lock().unwrap().insert("playlists.get".into(),Outcome::Ok(json!({"playlist":{"id":"local-source","name":"Friday","folder":"not-for-export"},"song_ids":["one","two"],"total":2,"notes":"not-for-export","art":"not-for-export"})));
        core.replies.lock().unwrap().insert("library.circle_tracks".into(),Outcome::Ok(json!([
            {"title":"Song","artist":"Band","duration_ms":90000,"audio_hash":"0102030405060708"},
            {"title":"file:///not-for-export","artist":"Band","duration_ms":90000,"audio_hash":"1122334455667788"}
        ])));
        let result = run(&c, "share_playlist", args.clone()).await.unwrap();
        assert_eq!(result["entries"], 1);
        assert_eq!(run(&c, "share_playlist", args).await.unwrap(), result);
        let read = json!({"id":id,"item":result["item"]});
        let doc = run(&c, "playlist", read.clone()).await.unwrap();
        assert_eq!(doc["songs"].as_array().unwrap().len(), 1);
        for key in [
            "not-for-export",
            "local-source",
            "one",
            "two",
            "folder",
            "artwork",
            "notes",
        ] {
            assert!(!doc.to_string().contains(key));
        }
        let page = json!({"id":id,"offset":0,"limit":10});
        assert_eq!(run(&c, "feed", page.clone()).await.unwrap()["total"], 1);
        core.replies
            .lock()
            .unwrap()
            .insert("library.circle_tracks".into(), Outcome::Error(missing()));
        assert_eq!(run(&c, "feed", page.clone()).await.unwrap()["total"], 0);
        assert!(run(&c, "playlist", read.clone()).await.is_err());
        run(&c, "set", set(false)).await.unwrap();
        run(&c, "set", set(true)).await.unwrap();
        assert!(run(&c, "playlist", read).await.is_err());
        run(&c, "leave", json!({"id":id})).await.unwrap();
        assert_eq!(run(&c, "list", json!({})).await.unwrap(), json!([]));
        assert!(
            core.calls
                .lock()
                .unwrap()
                .iter()
                .all(|call| matches!(call.method.as_str(), "get" | "circle_tracks"))
        );
    }
    #[tokio::test]
    async fn circle_members_cannot_request_files_or_privileged_calls() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let c = core.ctx("circles".parse().unwrap(), dir.path().into());
        let mut engine = Circles;
        for method in engine.manifest().methods {
            assert!(method.allowed.contains(&OriginKind::LocalUi));
            let req = Request {
                id: 1,
                engine: "circles".parse().unwrap(),
                method: method.name,
                params: json!({}),
                origin: Origin::PairedDevice {
                    device: "phone".into(),
                },
            };
            assert!(
                matches!(engine.handle(req,&c).await,Outcome::Error(e) if e.code==ErrorCode::Denied)
            );
        }
        assert!(
            run(&c, "create", json!({"name":"foo","url":"url"}))
                .await
                .is_err()
        );
        for s in [
            "C:/media",
            "/private",
            "data:image",
            "Bearer example",
            "photo.pdf",
            "line\nbreak",
        ] {
            assert!(!label(s));
        }
        assert!(core.calls.lock().unwrap().is_empty());
    }
}
