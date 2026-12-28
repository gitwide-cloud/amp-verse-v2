use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
const LIMIT: i64 = 250_000_000;
const BLOCK: i64 = 24576;
fn storage() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Check the server's shared folder storage.",
    )
}
pub(super) fn install(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS hosted(id INTEGER PRIMARY KEY AUTOINCREMENT,owner TEXT,name TEXT,size INTEGER,used INTEGER,token TEXT UNIQUE);
 CREATE TABLE IF NOT EXISTS folder_links(message INTEGER PRIMARY KEY,contact INTEGER REFERENCES contacts(id) ON DELETE CASCADE, owner TEXT, UNIQUE(contact,owner));")
}
pub(super) fn handle(
    db: &Connection,
    actor: &Profile,
    contact: Option<i64>,
    peer: Option<&str>,
    p: &Value,
    root: &Path,
) -> Result<Value, ApiError> {
    let me = &actor.id;
    let action = p["action"].as_str().ok_or_else(bad)?;
    let tx = db.unchecked_transaction().map_err(failed)?;
    let owner = if action == "open"
        || (action == "read" && (peer.is_some() || !p["link"].is_null()))
    {
        let other = peer.ok_or_else(denied)?;
        let link = p["link"].as_i64().ok_or_else(denied)?;
        if !tx.query_row("SELECT EXISTS(SELECT 1 FROM folder_links WHERE message=? AND contact=? AND owner=?)",params![link,contact,other],|r|r.get::<_,bool>(0)).map_err(failed)?{return Err(denied())}
        other
    } else {
        me.as_str()
    };
    let value = match action {
        "received" if peer.is_none() => {
            // No filenames here. Opening a link rechecks both profiles' current approvals.
            let mut q = tx
                .prepare(
                    "SELECT l.owner,l.message FROM folder_links l
                JOIN contacts c ON c.id=l.contact WHERE c.accepted=1 AND
                ((c.sender=?1 AND c.recipient=l.owner) OR (c.recipient=?1 AND c.sender=l.owner))
                AND l.message>?2 ORDER BY l.message LIMIT 100",
                )
                .map_err(failed)?;
            let folders = q
                .query_map(params![me, p["after"].as_i64().unwrap_or(0)], |row| {
                    Ok(json!({"owner":row.get::<_,String>(0)?,"link":row.get::<_,i64>(1)?}))
                })
                .map_err(failed)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(failed)?;
            json!({"folders":folders})
        }
        "list" | "open" => {
            let mut q=tx.prepare("SELECT id,name,size,used FROM hosted WHERE owner=? AND (size=used OR owner=?) ORDER BY id DESC").map_err(failed)?;
            let files=q.query_map(params![owner,me],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"size":r.get::<_,i64>(2)?,"used":r.get::<_,i64>(3)?}))).map_err(failed)?.collect::<rusqlite::Result<Vec<_>>>().map_err(failed)?;
            let linked = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM folder_links WHERE contact=? AND owner=?)",
                    params![contact, me],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(failed)?;
            json!({"files":files,"linked":linked,"configured":root.is_absolute()})
        }
        "share" | "revoke" => {
            let contact = contact.ok_or_else(denied)?;
            tx.execute(
                "DELETE FROM folder_links WHERE owner=? AND contact=?",
                params![me, contact],
            )
            .map_err(failed)?;
            if action == "share" {
                tx.execute("INSERT INTO messages(contact,board,sender,name,body) VALUES(?,0,?,?,'Shared folder')",params![contact,me,actor.name]).map_err(failed)?;
                tx.execute(
                    "INSERT INTO folder_links VALUES(last_insert_rowid(),?,?)",
                    params![contact, me],
                )
                .map_err(failed)?;
            }
            json!({"ok":true})
        }
        "create" => {
            let name = p["name"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 255
                        && !s.contains(['/', '\\', ':'])
                        && !s.chars().any(char::is_control)
                        && !matches!(*s, "." | "..")
                })
                .ok_or_else(bad)?;
            let size = p["size"]
                .as_i64()
                .filter(|s| *s > 0 && *s <= LIMIT)
                .ok_or_else(bad)?;
            let (used, count): (i64, i64) = tx
                .query_row(
                    "SELECT coalesce(sum(size),0),count(*) FROM hosted WHERE owner=?",
                    [me],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(failed)?;
            let total: i64 = tx
                .query_row("SELECT coalesce(sum(size),0) FROM hosted", [], |r| r.get(0))
                .map_err(failed)?;
            if total + size > 5_000_000_000 {
                return Err(ApiError::new(
                    ErrorCode::Failed,
                    "Server shared storage is full.",
                ));
            }
            if used + size > LIMIT || count >= 1000 {
                return Err(ApiError::new(
                    ErrorCode::Failed,
                    "Folder limit reached. Remove a file first.",
                ));
            }
            if !root.is_absolute() || !root.is_dir() {
                return Err(storage());
            }
            let token: String = tx
                .query_row("SELECT hex(randomblob(20))", [], |r| r.get(0))
                .map_err(failed)?;
            tx.execute(
                "INSERT INTO hosted(owner,name,size,used,token) VALUES(?,?,?,0,?)",
                params![me, name, size, token],
            )
            .map_err(failed)?;
            fs::File::create_new(root.join(token)).map_err(|_| storage())?;
            json!({"id":tx.last_insert_rowid()})
        }
        "remove" | "write" | "read" => {
            let id = p["id"].as_i64().ok_or_else(bad)?;
            let (token, size, used): (String, i64, i64) = tx
                .query_row(
                    "SELECT token,size,used FROM hosted WHERE id=? AND owner=?",
                    params![id, owner],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(|_| denied())?;
            if !root.is_absolute()
                || token.len() != 40
                || !token.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(storage());
            }
            let path = root.join(token);
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                return Err(storage());
            }
            let at = p["at"].as_i64().unwrap_or(-1);
            if action == "remove" {
                fs::remove_file(path).map_err(|_| storage())?;
                tx.execute("DELETE FROM hosted WHERE id=?", [id])
                    .map_err(failed)?;
                json!({"ok":true})
            } else if action == "write" && at == used && used < size {
                let bytes = STANDARD
                    .decode(
                        p["data"]
                            .as_str()
                            .filter(|s| s.len() <= 32768)
                            .ok_or_else(bad)?,
                    )
                    .map_err(|_| bad())?;
                if bytes.len() as i64 != (size - at).min(BLOCK) {
                    return Err(bad());
                }
                let mut f = fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .map_err(|_| storage())?;
                f.seek(SeekFrom::Start(at as u64))
                    .and_then(|_| f.write_all(&bytes))
                    .map_err(|_| storage())?;
                let next = at + bytes.len() as i64;
                if next == size {
                    f.sync_all().map_err(|_| storage())?
                }
                tx.execute("UPDATE hosted SET used=? WHERE id=?", params![next, id])
                    .map_err(failed)?;
                json!({"next":next})
            } else if action == "read" && used == size && (0..size).contains(&at) {
                let mut bytes = vec![0; (size - at).min(BLOCK) as usize];
                let mut f = fs::File::open(path).map_err(|_| storage())?;
                f.seek(SeekFrom::Start(at as u64))
                    .and_then(|_| f.read_exact(&mut bytes))
                    .map_err(|_| storage())?;
                json!({"data":STANDARD.encode(bytes)})
            } else {
                return Err(denied());
            }
        }
        _ => return Err(bad()),
    };
    tx.commit().map_err(failed)?;
    Ok(value)
}
