//! Private server-side messaging. Only the server may assemble the envelope
//! from its authenticated session and current AMP profile records. Forward only
//! the client's input field. Never pass client-supplied profiles to this engine.
use amp_engine_sdk::*;
use async_trait::async_trait;
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Default)]
pub struct Icq(Option<Connection>);

#[derive(Deserialize)]
struct Profile {
    id: String,
    name: String,
    child: bool,
    parents: Vec<String>,
    #[serde(default)]
    provisional: bool,
}

impl Profile {
    fn valid(&self) -> bool {
        !self.provisional && !self.id.trim().is_empty() && !self.name.trim().is_empty()
    }
    fn permits(&self, signer: Option<String>) -> bool {
        !self.child || signer.is_some_and(|id| self.parents.contains(&id))
    }
}

#[derive(Deserialize)]
struct EnvelopeData {
    actor: Profile,
    peer: Option<Profile>,
    child: Option<Profile>,
    #[serde(default)]
    input: Value,
}

fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the contact, message or offer.")
}
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "This action needs authorization.")
}
fn failed(_: rusqlite::Error) -> ApiError {
    ApiError::new(ErrorCode::Failed, "Could not access the message store.")
}

#[async_trait]
impl Engine for Icq {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "icq".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: "request accept decline approve contacts send history offer respond"
                .split_whitespace()
                .map(|name| {
                    let mut spec = MethodSpec::local(name);
                    spec.allowed = vec![OriginKind::Engine];
                    spec
                })
                .collect(),
            module: None,
            topics: vec![],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        std::fs::create_dir_all(ctx.data_dir())
            .map_err(|_| ApiError::new(ErrorCode::Failed, "Could not open the message folder."))?;
        let db = Connection::open(ctx.data_dir().join("icq.sqlite")).map_err(failed)?;
        install(&db).map_err(failed)?;
        self.0 = Some(db);
        Ok(())
    }
    async fn handle(&mut self, req: Request, _: &Ctx) -> Outcome {
        match self.dispatch(req) {
            Ok(data) => Outcome::Ok(data),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.0 = None;
    }
}

fn install(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("
    PRAGMA foreign_keys=ON;
    CREATE TABLE IF NOT EXISTS contacts(
      id INTEGER PRIMARY KEY AUTOINCREMENT, sender TEXT NOT NULL, recipient TEXT NOT NULL,
      accepted INTEGER NOT NULL DEFAULT 0, sender_parent TEXT, recipient_parent TEXT);
    CREATE UNIQUE INDEX IF NOT EXISTS pair ON contacts(min(sender,recipient),max(sender,recipient));
    CREATE INDEX IF NOT EXISTS outgoing ON contacts(sender);
    CREATE INDEX IF NOT EXISTS incoming ON contacts(recipient);
    CREATE TABLE IF NOT EXISTS messages(
      id INTEGER PRIMARY KEY AUTOINCREMENT, contact INTEGER REFERENCES contacts(id) ON DELETE SET NULL,
      board INTEGER NOT NULL, sender TEXT NOT NULL, name TEXT NOT NULL, body TEXT NOT NULL,
      bytes INTEGER, accepted INTEGER, created INTEGER NOT NULL DEFAULT(unixepoch()));
    CREATE INDEX IF NOT EXISTS thread ON messages(board,contact,id);
    ")
}

impl Icq {
    fn dispatch(&self, req: Request) -> Result<Value, ApiError> {
        if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
            return Err(denied());
        }
        let EnvelopeData {
            actor,
            peer,
            child,
            input,
        } = serde_json::from_value(req.params).map_err(|_| bad())?;
        if !actor.valid()
            || peer
                .as_ref()
                .is_some_and(|p| !p.valid() || (p.id == actor.id && req.method != "approve"))
        {
            return Err(denied());
        }
        let db = self.0.as_ref().ok_or_else(denied)?;
        let me = &actor.id;
        let method = req.method.as_str();
        if method == "contacts" {
            let owner = match child {
                Some(c) if c.valid() && c.child && !actor.child && c.parents.contains(me) => c.id,
                Some(_) => return Err(denied()),
                None => actor.id,
            };
            let mut stmt = db
                .prepare(
                    "SELECT id,sender,recipient,accepted,sender_parent,recipient_parent
                  FROM contacts WHERE (sender=?1 OR recipient=?1) AND id>?2 ORDER BY id LIMIT 100",
                )
                .map_err(failed)?;
            let contacts = stmt
                .query_map(params![owner, input["after"].as_i64().unwrap_or(0)], |r| {
                    Ok(json!({
                        "id": r.get::<_,i64>(0)?,
                        "sender": r.get::<_,String>(1)?,
                        "recipient": r.get::<_,String>(2)?,
                        "accepted": r.get::<_,bool>(3)?,
                        "sender_approved": r.get::<_,Option<String>>(4)?.is_some(),
                        "recipient_approved": r.get::<_,Option<String>>(5)?.is_some()}))
                })
                .map_err(failed)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(failed)?;
            return Ok(json!({"contacts":contacts}));
        }
        let changed = |n: rusqlite::Result<usize>| match n.map_err(failed)? {
            1 => Ok(json!({"ok":true})),
            _ => Err(denied()),
        };
        let contact = if let Some(other) = peer {
            let them = &other.id;
            match method {

                "request" => return changed(db.execute(
                    "INSERT INTO contacts(sender,recipient) VALUES(?,?) ON CONFLICT DO NOTHING",
                    [me,them])),
                "accept" => return changed(db.execute(
                    "UPDATE contacts SET accepted=1 WHERE sender=? AND recipient=? AND accepted=0",
                    [them,me])),
                "decline" => return changed(db.execute(
                    "DELETE FROM contacts WHERE (sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1)",
                    [me,them])),
                _ => {}
            }
            let owner = if method == "approve" {
                child
                    .as_ref()
                    .filter(|c| c.valid() && c.child && !actor.child && c.parents.contains(me))
                    .ok_or_else(denied)?
            } else {
                &actor
            };
            let (id, sender, accepted, a, b): (i64, String, bool, Option<String>, Option<String>) =
                db.query_row(
                    "SELECT id,sender,accepted,sender_parent,recipient_parent FROM contacts
                  WHERE (sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1)",
                    [&owner.id, them],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .map_err(|_| denied())?;
            if method == "approve" {
                let expected = input["id"].as_i64().ok_or_else(bad)?;
                if expected != id {
                    return Err(denied());
                }
                return changed(db.execute(
                    if sender == owner.id {
                        "UPDATE contacts SET sender_parent=? WHERE id=?"
                    } else {
                        "UPDATE contacts SET recipient_parent=? WHERE id=?"
                    },
                    params![me, id],
                ));
            }
            let (mine, theirs) = if sender == owner.id { (a, b) } else { (b, a) };
            if !accepted || !owner.permits(mine) || !other.permits(theirs) {
                return Err(denied());
            }
            Some(id)
        } else {
            if actor.child || input["board"] != true || !matches!(method, "send" | "history") {
                return Err(denied());
            }
            None
        };
        match method {
            "send" | "offer" => {
                let offer = method == "offer";
                let body = input[if offer { "filename" } else { "text" }]
                    .as_str()
                    .ok_or_else(bad)?
                    .trim();
                if body.is_empty() || body.len() > 8192 || body.contains('\0') {
                    return Err(bad());
                }
                let bytes = if offer {
                    if body.len() > 255
                        || body.contains(['/', '\\', ':'])
                        || body.chars().any(char::is_control)
                        || matches!(body, "." | "..")
                    {
                        return Err(bad());
                    }
                    Some(
                        input["bytes"]
                            .as_i64()
                            .filter(|n| *n >= 0)
                            .ok_or_else(bad)?,
                    )
                } else {
                    None
                };
                db.execute("INSERT INTO messages(contact,board,sender,name,body,bytes) VALUES(?,?,?,?,?,?)",
                    params![contact,contact.is_none(),me,actor.name,body,bytes]).map_err(failed)?;
                Ok(json!({"id":db.last_insert_rowid()}))
            }
            "respond" => changed(db.execute(
                "UPDATE messages SET accepted=? WHERE id=? AND contact=?
                      AND sender<>? AND bytes IS NOT NULL AND accepted IS NULL",
                params![
                    input["accept"].as_bool().ok_or_else(bad)?,
                    input["id"].as_i64().ok_or_else(bad)?,
                    contact,
                    me
                ],
            )),
            "history" => {
                let after = input["after"].as_i64().unwrap_or(0);
                let mut stmt = db
                    .prepare(
                        "SELECT id,sender,name,body,bytes,accepted,created FROM messages
                       WHERE board=? AND contact IS ? AND id>? ORDER BY id LIMIT 50",
                    )
                    .map_err(failed)?;
                let messages = stmt
                    .query_map(params![contact.is_none(), contact, after], |r| {
                        Ok(json!({
                        "id": r.get::<_,i64>(0)?,
                        "sender": r.get::<_,String>(1)?,
                        "name": r.get::<_,String>(2)?,
                        "body": r.get::<_,String>(3)?,
                        "bytes": r.get::<_,Option<i64>>(4)?,
                        "accepted": r.get::<_,Option<bool>>(5)?,
                        "created": r.get::<_,i64>(6)?}))
                    })
                    .map_err(failed)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(failed)?;
                Ok(json!({"messages":messages}))
            }
            _ => Err(bad()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(id: &str) -> Value {
        json!({"id":id,"name":format!("User {id}"),"child":id=="kid","parents":["parent"]})
    }
    fn request(method: &str, me: &str, peer: &str, input: Value) -> Request {
        Request {
            id: 1,
            engine: "icq".parse().unwrap(),
            method: method.into(),
            params: json!({"actor":profile(me),"peer":(!peer.is_empty()).then(||profile(peer)),"child":profile("kid"),"input":input}),
            origin: Origin::Engine {
                engine: "server".parse().unwrap(),
            },
        }
    }
    fn open(path: &std::path::Path) -> Icq {
        let db = Connection::open(path).unwrap();
        install(&db).unwrap();
        Icq(Some(db))
    }
    #[test]
    fn private_history_survives_restart_and_never_leaks_to_board() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("test.sqlite");
        let db = open(&file);
        let mut forged = request("send", "a", "", json!({"board":true,"text":"spoofed"}));
        forged.origin = Origin::LocalUi;
        assert_eq!(db.dispatch(forged).unwrap_err().code, ErrorCode::Denied);
        db.dispatch(request("request", "a", "b", json!({})))
            .unwrap();
        assert!(db.dispatch(request("accept", "a", "b", json!({}))).is_err());
        db.dispatch(request("accept", "b", "a", json!({}))).unwrap();
        db.dispatch(request(
            "send",
            "a",
            "b",
            json!({"text":"secret","sender":"c"}),
        ))
        .unwrap();
        db.dispatch(request("send", "c", "", json!({"board":true,"text":"hi"})))
            .unwrap();
        drop(db);
        let db = open(&file);
        let history = db
            .dispatch(request("history", "b", "a", json!({})))
            .unwrap();
        assert_eq!(history["messages"][0]["name"], "User a");
        assert_eq!(history["messages"][0]["body"], "secret");
        assert!(
            db.dispatch(request("history", "c", "a", json!({})))
                .is_err()
        );
        db.dispatch(request("decline", "a", "b", json!({})))
            .unwrap();
        assert!(
            db.dispatch(request("history", "b", "a", json!({})))
                .is_err()
        );
        let board = db
            .dispatch(request("history", "c", "", json!({"board":true})))
            .unwrap();
        assert_eq!(board["messages"].as_array().unwrap().len(), 1);
        assert_eq!(board["messages"][0]["body"], "hi");
    }

    #[test]
    fn approval_tracks_parent_and_only_recipient_can_respond_once() {
        let db = open(std::path::Path::new(":memory:"));
        db.dispatch(request("request", "a", "kid", json!({})))
            .unwrap();
        db.dispatch(request("accept", "kid", "a", json!({})))
            .unwrap();
        let offer = request(
            "offer",
            "kid",
            "a",
            json!({"filename":"item.zip","bytes":50}),
        );
        assert!(db.dispatch(offer.clone()).is_err());
        assert!(
            db.dispatch(request("history", "kid", "", json!({"board":true})))
                .is_err()
        );
        assert!(
            db.dispatch(request("approve", "b", "a", json!({"id":1})))
                .is_err()
        );
        db.dispatch(request("approve", "parent", "a", json!({"id":1})))
            .unwrap();
        let mut changed = offer.clone();
        changed.params["actor"]["parents"] = json!([]);
        assert!(db.dispatch(changed).is_err());
        let id = db.dispatch(offer).unwrap()["id"].clone();
        let reply = json!({"id":id,"accept":true});
        assert!(
            db.dispatch(request("respond", "kid", "a", reply.clone()))
                .is_err()
        );
        db.dispatch(request("respond", "a", "kid", reply.clone()))
            .unwrap();
        assert!(db.dispatch(request("respond", "a", "kid", reply)).is_err());
        db.dispatch(request("decline", "a", "kid", json!({})))
            .unwrap();
        db.dispatch(request("request", "a", "kid", json!({})))
            .unwrap();
        assert!(
            db.dispatch(request("approve", "parent", "a", json!({"id":1})))
                .is_err()
        );
    }
    #[test]
    fn both_children_need_a_current_parent_signature() {
        let db = open(std::path::Path::new(":memory:"));
        let call = |method: &str, actor: &str, peer: &str, child: &str| {
            let mut req = request(method, actor, peer, json!({"id":1,"text":"hi"}));
            for (field, id) in [("actor", actor), ("peer", peer), ("child", child)] {
                if id == "kid2" {
                    req.params[field] = profile(id);
                    req.params[field]["child"] = json!(true);
                    req.params[field]["parents"] = json!(["other"]);
                }
            }
            db.dispatch(req)
        };
        call("request", "kid", "kid2", "kid").unwrap();
        call("accept", "kid2", "kid", "kid").unwrap();
        let requests = call("contacts", "parent", "", "kid").unwrap();
        assert_eq!(requests["contacts"][0]["recipient"], "kid2");
        assert!(call("contacts", "other", "", "kid").is_err());
        call("approve", "parent", "kid2", "kid").unwrap();
        assert!(call("send", "kid2", "kid", "kid").is_err());
        call("approve", "other", "kid", "kid2").unwrap();
        call("send", "kid2", "kid", "kid").unwrap();
    }
}
