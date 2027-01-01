//! messages.board is zero for DMs and a thread ID otherwise. Existing board posts
//! already use 1. Their seen cursor remains 0, with new threads counting down.
use super::*;

pub(super) fn install(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("
        CREATE TABLE IF NOT EXISTS forum_topics(
            id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
            position INTEGER NOT NULL, members TEXT);
        CREATE TABLE IF NOT EXISTS forum_threads(
            id INTEGER PRIMARY KEY AUTOINCREMENT, topic INTEGER NOT NULL REFERENCES forum_topics(id),
            title TEXT NOT NULL, pinned INTEGER NOT NULL DEFAULT 0);
        CREATE INDEX IF NOT EXISTS forum_topic ON forum_threads(topic);
        CREATE INDEX IF NOT EXISTS forum_posts ON messages(board,id) WHERE board>0;
    ")?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM forum_topics)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        tx.execute_batch(
            "INSERT INTO forum_topics(name,position) VALUES
            ('General',1),('Music',2),('Movies & TV',3),('Books',4),('Tech help',5);
            INSERT INTO forum_threads(topic,title) VALUES(1,'Server board');",
        )?;
    }
    tx.commit()
}

fn field<'a>(p: &'a Value, key: &str, limit: usize) -> Result<&'a str, ApiError> {
    p[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= limit && !s.contains('\0'))
        .ok_or_else(bad)
}

fn access(db: &Connection, me: &str, topic: i64) -> Result<(), ApiError> {
    let visible: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM forum_topics WHERE id=?1 AND
        (members IS NULL OR ?2 IN (SELECT value FROM json_each(members))))",
            params![topic, me],
            |r| r.get(0),
        )
        .map_err(failed)?;
    if visible { Ok(()) } else { Err(denied()) }
}

pub(super) fn authorize(db: &Connection, me: &str, thread: i64) -> Result<(), ApiError> {
    let topic = db
        .query_row(
            "SELECT topic FROM forum_threads WHERE id=?",
            [thread],
            |r| r.get(0),
        )
        .map_err(|_| denied())?;
    access(db, me, topic)
}

fn edit(db: &Connection, action: &str, p: &Value) -> Result<Value, ApiError> {
    let id = p["topic"].as_i64().unwrap_or_default();
    let tx = db.unchecked_transaction().map_err(failed)?;
    let changed=match action{
        "save_topic"=>{
            let name=field(p,"name",40)?;
            let members=match p.get("members"){
                Some(Value::Null)=>None,
                Some(Value::Array(ids)) if !ids.is_empty() && ids.iter().all(Value::is_string)=>Some(p["members"].to_string()),
                _=>return Err(bad()),
            };
            if p["topic"].is_null(){
                tx.execute("INSERT OR IGNORE INTO forum_topics(name,members,position)
                    SELECT ?,?,coalesce(max(position),0)+1 FROM forum_topics",params![name,members])
            } else {
                tx.execute("UPDATE OR IGNORE forum_topics SET name=?,members=? WHERE id=?",params![name,members,id])
            }
        },
        "move_topic"=>tx.execute("WITH pair AS MATERIALIZED (
            SELECT id,position FROM forum_topics WHERE position<=(SELECT position FROM forum_topics WHERE id=?) ORDER BY position DESC LIMIT 2)
            UPDATE forum_topics SET position=(SELECT position FROM pair WHERE id<>forum_topics.id)
            WHERE id IN (SELECT id FROM pair) AND (SELECT count(*) FROM pair)=2",[id]),
        "remove_topic"=>tx.execute("DELETE FROM forum_topics WHERE id=? AND NOT EXISTS(SELECT 1 FROM forum_threads WHERE topic=forum_topics.id)",[id]),
        _=>return Err(bad()),
    }.map_err(failed)?;
    if changed == 0 {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            if action == "remove_topic" {
                "Only empty topics can be removed."
            } else {
                "Choose a unique topic name or refresh the topic list."
            },
        ));
    }
    tx.commit().map_err(failed)?;
    Ok(json!({"ok":true}))
}

fn index(db: &Connection, actor: &Profile, p: &Value, manage: bool) -> Result<Value, ApiError> {
    let mut q = db
        .prepare(
            "SELECT id,name,members FROM forum_topics WHERE ?1 OR members IS NULL
        OR ?2 IN (SELECT value FROM json_each(members)) ORDER BY position",
        )
        .map_err(failed)?;
    let topics = q
        .query_map(params![manage, actor.id], |r| {
            let mut topic = json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?});
            if manage {
                topic["members"] = serde_json::from_str(
                    &r.get::<_, Option<String>>(2)?
                        .unwrap_or_else(|| "null".into()),
                )
                .unwrap_or(json!([]));
            }
            Ok(topic)
        })
        .map_err(failed)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(failed)?;
    if manage {
        return Ok(json!({"topics":topics}));
    }
    let search = p["search"].as_str().unwrap_or("").trim();
    if search.len() > 512 {
        return Err(bad());
    }
    let mut q=db.prepare("WITH summary AS (
         SELECT t.id,t.topic,t.title,t.pinned,min(m.id) first,max(m.id) last,count(*) posts,
         max(m.sender<>?1 AND m.id>coalesce(s.last,0)) unread
         FROM forum_threads t JOIN forum_topics f ON f.id=t.topic JOIN messages m ON m.board=t.id
         LEFT JOIN seen s ON s.profile=?1 AND s.thread=1-t.id
         WHERE (f.members IS NULL OR ?1 IN (SELECT value FROM json_each(f.members)))
          AND (?2=0 OR t.topic=?2)
         GROUP BY t.id HAVING ?3='' OR instr(lower(t.title),lower(?3)) OR instr(lower(f.name),lower(?3))
          OR max(instr(lower(m.body),lower(?3))) OR max(instr(lower(m.name),lower(?3))))
         SELECT t.id,t.topic,t.title,t.pinned,t.posts,t.unread,a.name,b.name,b.created
         FROM summary t JOIN messages a ON a.id=t.first JOIN messages b ON b.id=t.last
         ORDER BY t.pinned DESC,t.last DESC LIMIT 51 OFFSET ?4").map_err(failed)?;
    let mut threads=q.query_map(params![actor.id,p["topic"].as_i64().unwrap_or_default(),search,p["offset"].as_i64().unwrap_or_default().max(0)],|r|Ok(json!({
        "id":r.get::<_,i64>(0)?,"topic":r.get::<_,i64>(1)?,"title":r.get::<_,String>(2)?,
        "pinned":r.get::<_,bool>(3)?,"posts":r.get::<_,i64>(4)?,"unread":r.get::<_,bool>(5)?,
        "author":r.get::<_,String>(6)?,"last":r.get::<_,String>(7)?,"created":r.get::<_,i64>(8)?
    }))).map_err(failed)?.collect::<rusqlite::Result<Vec<_>>>().map_err(failed)?;
    let more = threads.len() > 50;
    threads.truncate(50);
    Ok(json!({"topics":topics,"threads":threads,"more":more}))
}

pub(super) fn handle(db: &Connection, actor: &Profile, p: &Value) -> Result<Value, ApiError> {
    let action = p["action"].as_str().ok_or_else(bad)?;
    let admin = actor.admin && !actor.child;
    match action {
        "index" => return index(db, actor, p, false),
        "manage" if admin => return index(db, actor, p, true),
        "save_topic" | "remove_topic" | "move_topic" if admin => return edit(db, action, p),
        "start" | "reply" | "posts" => {}
        "pin" if admin => {}
        _ => return Err(denied()),
    }
    let tx = db.unchecked_transaction().map_err(failed)?;
    let thread = if action == "start" {
        let topic = p["topic"].as_i64().ok_or_else(bad)?;
        access(&tx, &actor.id, topic)?;
        tx.execute(
            "INSERT INTO forum_threads(topic,title) VALUES(?,?)",
            params![topic, field(p, "title", 120)?],
        )
        .map_err(failed)?;
        tx.last_insert_rowid()
    } else {
        let id = p["thread"].as_i64().ok_or_else(bad)?;
        authorize(&tx, &actor.id, id)?;
        id
    };
    let result = if action == "posts" {
        let mut q=tx.prepare("SELECT id,name,body,created FROM messages WHERE board=? AND id>? ORDER BY id LIMIT 51").map_err(failed)?;
        let mut posts=q.query_map(params![thread,p["after"].as_i64().unwrap_or_default()],|r|Ok(json!({
            "id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"body":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?
        }))).map_err(failed)?.collect::<rusqlite::Result<Vec<_>>>().map_err(failed)?;
        let more = posts.len() > 50;
        posts.truncate(50);
        if let Some(last) = posts.last() {
            tx.execute(
                "INSERT INTO seen(profile,thread,last) VALUES(?,?,?) ON CONFLICT(profile,thread)
                DO UPDATE SET last=max(last,excluded.last)",
                params![actor.id, 1 - thread, last["id"].as_i64()],
            )
            .map_err(failed)?;
        }
        json!({"posts":posts,"more":more})
    } else if action == "pin" {
        tx.execute(
            "UPDATE forum_threads SET pinned=? WHERE id=?",
            params![p["pinned"].as_bool().ok_or_else(bad)?, thread],
        )
        .map_err(failed)?;
        json!({"ok":true})
    } else {
        tx.execute(
            "INSERT INTO messages(board,sender,name,body) VALUES(?,?,?,?)",
            params![thread, actor.id, actor.name, field(p, "text", 2000)?],
        )
        .map_err(failed)?;
        json!({"thread":thread})
    };
    tx.commit().map_err(failed)?;
    Ok(result)
}

#[test]
fn forum_access_tracks_membership_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = Connection::open(dir.path().join("icq.sqlite")).unwrap();
    super::install(&db).unwrap();
    let engine = Icq(Some(db), None, Default::default());
    let call = |user: &str, method: &str, input: Value| {
        engine.dispatch(Request {
        id:1, engine:"icq".parse().unwrap(), method:method.into(),
        origin:Origin::Engine{engine:"server".parse().unwrap()},
        params:json!({"actor":{"id":user,"name":user,"admin":user=="admin","child":user=="kid","parents":[]},"input":input})
    })
    };
    let run = |user: &str, input: Value| call(user, "forum", input);
    let legacy = json!({"board":true,"text":"Earlier discussion"});
    call("admin", "send", legacy.clone()).unwrap();
    assert_eq!(
        run("kid", json!({"action":"posts","thread":1})).unwrap()["posts"][0]["body"],
        "Earlier discussion"
    );
    let edit = json!({"action":"save_topic","topic":1,"members":["admin"],"name":"Staff"});
    assert!(run("kid", edit.clone()).is_err());
    let thread = run(
        "kid",
        json!({"action":"start","topic":1,"title":"Music","text":"Playlist"}),
    )
    .unwrap()["thread"]
        .clone();
    let reply = json!({"action":"reply","thread":thread,"text":"Hi"});
    run("admin", reply.clone()).unwrap();
    let find = json!({"action":"index","search":"playLIST"});
    assert_eq!(
        run("kid", find.clone()).unwrap()["threads"][0]["unread"],
        true
    );
    let posts = json!({"action":"posts","thread":thread});
    assert_eq!(run("kid", posts.clone()).unwrap()["posts"][1]["body"], "Hi");
    assert_eq!(
        run("kid", find.clone()).unwrap()["threads"][0]["unread"],
        false
    );
    run("admin", edit).unwrap();
    install(engine.0.as_ref().unwrap()).unwrap();
    assert!(call("kid", "history", legacy.clone()).is_err());
    assert!(call("kid", "send", legacy).is_err());
    run("admin", reply.clone()).unwrap();
    assert_eq!(
        call("kid", "contacts", json!({"unread":true})).unwrap()["counts"],
        json!([])
    );
    assert!(run("kid", reply).is_err());
    assert!(run("kid", posts).is_err());
    assert_eq!(run("kid", find.clone()).unwrap()["threads"], json!([]));
    assert_eq!(run("admin", find).unwrap()["threads"][0]["posts"], 3);
    assert!(run("admin", json!({"action":"remove_topic","topic":1})).is_err());
    run("admin", json!({"action":"move_topic","topic":2})).unwrap();
    assert_eq!(
        run("admin", json!({"action":"manage"})).unwrap()["topics"][0]["id"],
        2
    );
}
