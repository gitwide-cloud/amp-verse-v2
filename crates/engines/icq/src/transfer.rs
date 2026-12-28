use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
pub(super) const MAX: i64 = 256 * 1024 * 1024;
const BLOCK: i64 = 24 * 1024;

pub(super) fn install(db: &Connection) -> rusqlite::Result<()> {
    // The migration archive excludes tmp. Never resurrect delivered files from a backup.
    let path = if let Some(path) = db.path().filter(|s| !s.is_empty()) {
        let dir = std::path::Path::new(path).parent().unwrap().join("tmp");
        std::fs::create_dir_all(&dir).map_err(|_| rusqlite::Error::InvalidPath(dir.clone()))?;
        dir.join("transfers.sqlite")
            .to_str()
            .ok_or(rusqlite::Error::InvalidPath(dir))?
            .to_owned()
    } else {
        ":memory:".into()
    };
    db.execute("ATTACH DATABASE ? AS spool", [path])?;
    db.execute_batch("PRAGMA spool.secure_delete=ON;
 CREATE TABLE IF NOT EXISTS spool.files(message INTEGER PRIMARY KEY,state TEXT,received INTEGER,receipt TEXT);
 CREATE TABLE IF NOT EXISTS spool.parts(message INTEGER,at INTEGER,data BLOB,PRIMARY KEY(message,at)) WITHOUT ROWID;")
}
pub(super) fn expire(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("DELETE FROM spool.parts WHERE message IN (SELECT message FROM spool.files LEFT JOIN messages ON message=id WHERE created+259200<=unixepoch() OR contact IS NULL);
 DELETE FROM spool.files WHERE state!='delivered' AND message IN (SELECT message FROM spool.files LEFT JOIN messages ON message=id WHERE created+259200<=unixepoch() OR contact IS NULL);")?;
    tx.commit()
}
pub(super) fn clear(db: &Connection, id: i64) -> Result<(), ApiError> {
    db.execute("DELETE FROM spool.parts WHERE message=?", [id])
        .map_err(failed)?;
    db.execute("DELETE FROM spool.files WHERE message=?", [id])
        .map_err(failed)?;
    Ok(())
}
pub(super) fn handle(
    db: &Connection,
    contact: i64,
    me: &str,
    method: &str,
    input: &Value,
) -> Result<Value, ApiError> {
    let id = input["id"].as_i64().ok_or_else(bad)?;
    let tx = db.unchecked_transaction().map_err(failed)?;
    let (sender,size,accepted,state,offset,receipt):(String,i64,Option<bool>,String,i64,Option<String>)=tx.query_row(
 "SELECT sender,bytes,accepted,coalesce(state,'new'),coalesce(received,0),receipt FROM messages LEFT JOIN spool.files ON message=id WHERE id=? AND contact=? AND board=0 AND bytes IS NOT NULL AND created+259200>unixepoch()",
 params![id,contact],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).map_err(|_|denied())?;
    if accepted == Some(false) || size > MAX {
        return Err(denied());
    }
    let at = input["at"].as_i64().unwrap_or(-1);
    let result = match method {
        "upload"
            if sender == me && at == offset && matches!(state.as_str(), "new" | "uploading") =>
        {
            let encoded = input["data"]
                .as_str()
                .filter(|s| s.len() <= 32768)
                .ok_or_else(bad)?;
            let bytes = STANDARD.decode(encoded).map_err(|_| bad())?;
            if bytes.len() as i64 != (size - at).min(BLOCK) {
                return Err(bad());
            }
            if at == 0 {
                let used:i64=tx.query_row("SELECT coalesce(sum(bytes),0) FROM spool.files JOIN messages ON message=id WHERE state!='delivered'",[],|r|r.get(0)).map_err(failed)?;
                if used + size > 2_000_000_000 {
                    return Err(ApiError::new(
                        ErrorCode::Failed,
                        "Temporary file storage is full.",
                    ));
                }
            }
            let next = at + bytes.len() as i64;
            tx.execute(
                "INSERT INTO spool.parts VALUES(?,?,?)",
                params![id, at, bytes],
            )
            .map_err(failed)?;
            tx.execute(
                "INSERT OR REPLACE INTO spool.files VALUES(?,?,?,hex(randomblob(24)))",
                params![id, if next == size { "ready" } else { "uploading" }, next],
            )
            .map_err(failed)?;
            json!({"next":next})
        }
        "download" if sender != me && accepted == Some(true) && state == "ready" => {
            let bytes: Vec<u8> = tx
                .query_row(
                    "SELECT data FROM spool.parts WHERE message=? AND at=?",
                    params![id, at],
                    |r| r.get(0),
                )
                .map_err(|_| bad())?;
            json!({"data":STANDARD.encode(&bytes),"receipt":if at+bytes.len() as i64==size{receipt}else{None}})
        }
        "received"
            if sender != me
                && accepted == Some(true)
                && receipt.is_some()
                && input["receipt"].as_str() == receipt.as_deref()
                && matches!(state.as_str(), "ready" | "delivered") =>
        {
            tx.execute("DELETE FROM spool.parts WHERE message=?", [id])
                .map_err(failed)?;
            tx.execute(
                "UPDATE spool.files SET state='delivered' WHERE message=?",
                [id],
            )
            .map_err(failed)?;
            json!({"ok":true})
        }
        _ => return Err(denied()),
    };
    tx.commit().map_err(failed)?;
    Ok(result)
}
