//! File sorting is routed only through Library. Never accept source paths from callers.
use super::*;
fn files(db: &Connection, id: &str) -> Result<(PathBuf, V, Vec<V>), ApiError> {
    let(owner,body,tracks):(String,String,String)=db.query_row("SELECT f.path,b.data,b.tracks FROM books b JOIN book_folders f ON b.id=f.book WHERE b.id=? ORDER BY f.path LIMIT 1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|_|missing())?;
    let data: V = serde_json::from_str(&body).map_err(fail)?;
    let tracks: Vec<V> = serde_json::from_str(&tracks).map_err(fail)?;
    if data["book"]["locked"] != false || tracks.is_empty() {
        return Err(bad());
    }
    Ok((
        PathBuf::from(owner).canonicalize().map_err(fail)?,
        data["book"].clone(),
        tracks,
    ))
}
fn source(db: &Connection, id: &str) -> Result<V, ApiError> {
    let (root, mut tags, tracks) = files(db, id)?;
    tags.as_object_mut().ok_or_else(bad)?.retain(|k, _| {
        matches!(
            k.as_str(),
            "title" | "author" | "series" | "series_index" | "narrator" | "kind" | "year"
        )
    });
    let group = tracks.len() > 1;
    let mut from = None;
    let mut bytes = 0u64;
    let mut unique = std::collections::HashSet::new();
    for track in tracks {
        let path = Path::new(track["path"].as_str().ok_or_else(bad)?);
        let meta = path.symlink_metadata().map_err(fail)?;
        if !meta.is_file()
            || !unique.insert(path.to_owned())
            || path.canonicalize().map_err(fail)? != path
        {
            return Err(bad());
        }
        bytes = bytes.checked_add(meta.len()).ok_or_else(bad)?;
        let path = if group {
            path.parent().ok_or_else(bad)?
        } else {
            path
        };
        let rel = path.strip_prefix(&root).map_err(fail)?.to_owned();
        if rel.as_os_str().is_empty() || from.as_ref().is_some_and(|r| r != &rel) {
            return Err(bad());
        }
        from = Some(rel);
    }
    let movable = !group
        || fs::read_dir(root.join(from.as_ref().ok_or_else(bad)?))
            .map_err(fail)?
            .count()
            == unique.len();
    Ok(
        json!({"transfer":movable && !cfg!(target_os="android"),"id":id,"root":root,"from":from,"bytes":bytes,"tags":tags,"group":group}),
    )
}
pub(super) fn page(db: &Connection, p: &V) -> Result<V, ApiError> {
    let offset = p["offset"]
        .as_i64()
        .filter(|n| (0..=1000000).contains(n))
        .ok_or_else(bad)?;
    let mut q = db
        .prepare("SELECT id FROM books ORDER BY id LIMIT 33 OFFSET ?")
        .map_err(fail)?;
    let ids = q
        .query_map([offset], |r| r.get::<_, String>(0))
        .map_err(fail)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(fail)?;
    let items = ids
        .iter()
        .take(32)
        .filter_map(|key| source(db, key).ok())
        .collect::<Vec<_>>();
    Ok(
        json!({"items":items,"skipped":ids.len().min(32)-items.len(),"next":(ids.len()>32).then_some(offset+32)}),
    )
}

use rusqlite::params;
use std::{fs, io, path::Component};
type ResultOf<T> = Result<T, ApiError>;

pub(super) fn install(db: &Connection) -> ResultOf<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS organized_paths(path TEXT PRIMARY KEY,book TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS by_organized_book ON organized_paths(book);
        CREATE TABLE IF NOT EXISTS book_receipts(job TEXT, book TEXT, hashes TEXT NOT NULL, undone INTEGER NOT NULL, pending TEXT, PRIMARY KEY(job,book));
        CREATE TRIGGER IF NOT EXISTS organized_cleanup AFTER DELETE ON books BEGIN
        DELETE FROM organized_paths WHERE book=OLD.id;
        DELETE FROM book_receipts WHERE book=OLD.id; END;").map_err(fail)
}

pub(super) fn tracked(db: &Connection) -> ResultOf<std::collections::HashSet<PathBuf>> {
    let mut stmt = db
        .prepare("SELECT path FROM organized_paths")
        .map_err(fail)?;
    stmt.query_map([], |r| r.get::<_, String>(0).map(PathBuf::from))
        .map_err(fail)?
        .collect::<rusqlite::Result<_>>()
        .map_err(fail)
}
fn digest(path: &Path) -> ResultOf<String> {
    let m = fs::symlink_metadata(path).map_err(fail)?;
    if !m.is_file() || path.canonicalize().map_err(fail)? != path {
        return Err(bad());
    }
    let mut hash = Sha256::new();
    let size = io::copy(&mut fs::File::open(path).map_err(fail)?, &mut hash).map_err(fail)?;
    if size != m.len() {
        return Err(bad());
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn destination(root: &Path, relative: &Path, create: bool) -> ResultOf<PathBuf> {
    if relative.as_os_str().is_empty() || root.canonicalize().map_err(fail)? != root {
        return Err(bad());
    }
    let mut path = root.to_owned();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(bad());
        };
        if name
            .to_str()
            .is_none_or(|s| s.contains([':', '\\']) || s.ends_with([' ', '.']))
        {
            return Err(bad());
        }
        path.push(name);
        if parts.peek().is_none() {
            break;
        }
        if create && !path.try_exists().map_err(fail)? {
            fs::create_dir(&path).map_err(fail)?;
        }
        if !path.symlink_metadata().map_err(fail)?.is_dir()
            || path.canonicalize().map_err(fail)? != path
        {
            return Err(bad());
        }
    }
    Ok(path)
}

fn checked_copy(from: &Path, to: &Path, hash: &str) -> ResultOf<tempfile::NamedTempFile> {
    let mut staged = tempfile::NamedTempFile::new_in(to.parent().ok_or_else(bad)?).map_err(fail)?;
    let mut input = fs::File::open(from).map_err(fail)?;
    let size = input.metadata().map_err(fail)?.len();
    if io::copy(&mut input, &mut staged).map_err(fail)? != size {
        return Err(bad());
    }
    staged.as_file().sync_all().map_err(fail)?;
    if digest(staged.path())? != hash {
        return Err(bad());
    }
    Ok(staged)
}

// The verified destination and its index become durable before any source
// removal. Retrying the same job resumes interrupted cleanup only.
fn retire(db: &Connection, job: &str, id: &str) -> ResultOf<()> {
    let pending: Option<String> = db
        .query_row(
            "SELECT pending FROM book_receipts WHERE job=? AND book=?",
            params![job, id],
            |r| r.get(0),
        )
        .map_err(fail)?;
    let Some(pending) = pending else {
        return Ok(());
    };
    let paths: Vec<(PathBuf, PathBuf, String)> = serde_json::from_str(&pending).map_err(fail)?;
    for (from, to, hash) in &paths {
        if digest(to)? != *hash {
            return Err(bad());
        }
        if from.try_exists().map_err(fail)? {
            if digest(from)? != *hash {
                return Err(bad());
            }
            fs::remove_file(from).map_err(fail)?;
        }
    }
    if paths.len() > 1
        && let Some(folder) = paths[0].0.parent()
    {
        // Never recursively remove anything another application added.
        let _ = fs::remove_dir(folder);
    }
    db.execute(
        "UPDATE book_receipts SET pending=NULL WHERE job=? AND book=?",
        params![job, id],
    )
    .map_err(fail)?;
    Ok(())
}

// The source always comes from the current book, never from a client-provided path.
// Only a registered Bookshelf root can receive the files.
pub(super) fn transfer(db: &Connection, p: &V) -> ResultOf<V> {
    if cfg!(target_os = "android") {
        return Err(bad());
    }
    let entry = &p["entry"];
    let job = p["job"]
        .as_str()
        .filter(|s| s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        .ok_or_else(bad)?;
    let id = entry["id"].as_str().ok_or_else(bad)?;
    let undo = p["undo"].as_bool().ok_or_else(bad)?;
    let copy = entry["copy"].as_bool().ok_or_else(bad)?;
    let receipt: Option<(String, bool)> = db
        .query_row(
            "SELECT hashes,undone FROM book_receipts WHERE job=? AND book=?",
            params![job, id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(fail)?;
    if receipt.as_ref().is_some_and(|(_, done)| *done == undo) {
        retire(db, job, id)?;
        return Ok(json!({"moved":true}));
    }
    if undo != receipt.is_some() {
        return Err(bad());
    }
    let current = source(db, id)?;
    if current["bytes"] != entry["bytes"]
        || ["root", "from"]
            .iter()
            .any(|k| current[*k].as_str().map(Path::new) != entry[*k].as_str().map(Path::new))
    {
        return Err(bad());
    }
    let (_, _, mut tracks) = files(db, id)?;
    let dest = entry["destination"].as_str().ok_or_else(bad)?;
    if !folders::list(db)?.iter().any(|d| d == dest) {
        return Err(bad());
    }
    let group = tracks.len() > 1;
    let old = Path::new(current["root"].as_str().ok_or_else(bad)?)
        .join(current["from"].as_str().ok_or_else(bad)?);
    let relative = Path::new(entry["to"].as_str().ok_or_else(bad)?);
    let new = Path::new(dest).join(relative);
    if new.starts_with(&old)
        || old.starts_with(&new)
        || (!group
            && old
                .extension()
                .and_then(|v| v.to_str())
                .is_none_or(|ext| !new.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))))
    {
        return Err(bad());
    }
    let existing = copy && undo;
    if group && fs::read_dir(&old).map_err(fail)?.count() != tracks.len() {
        return Ok(json!({"skipped":true}));
    }
    let mut paths = vec![];
    let mut hashes = vec![];
    for t in &mut tracks {
        let from = PathBuf::from(t["path"].as_str().ok_or_else(bad)?);
        let to = if group {
            new.join(from.file_name().ok_or_else(bad)?)
        } else {
            new.clone()
        };
        hashes.push(digest(&from)?);
        t["path"] = json!(to);
        paths.push((from, to));
    }
    let encoded = serde_json::to_string(&hashes).map_err(fail)?;
    if receipt.as_ref().is_some_and(|(old, _)| old != &encoded) {
        return Err(bad());
    }
    let new = destination(Path::new(dest), relative, !existing)?;
    if existing {
        for ((_, to), hash) in paths.iter().zip(&hashes) {
            if digest(to)? != *hash {
                return Err(bad());
            }
        }
    } else {
        if new.symlink_metadata().is_ok() {
            return Err(bad());
        }
        let mut staged = Vec::new();
        for ((from, _), hash) in paths.iter().zip(&hashes) {
            staged.push(checked_copy(from, &new, hash)?);
        }
        if group {
            fs::create_dir(&new).map_err(fail)?;
        }
        for (file, (_, to)) in staged.into_iter().zip(&paths) {
            file.persist_noclobber(to).map_err(fail)?;
        }
    }
    for ((from, to), hash) in paths.iter().zip(&hashes) {
        if digest(from)? != *hash || digest(to)? != *hash {
            return Err(bad());
        }
    }
    let tx = db.unchecked_transaction().map_err(fail)?;
    tx.execute(
        "UPDATE books SET tracks=? WHERE id=?",
        params![json!(tracks).to_string(), id],
    )
    .map_err(fail)?;
    tx.execute("DELETE FROM book_folders WHERE book=?", [id])
        .map_err(fail)?;
    tx.execute("INSERT INTO book_folders VALUES(?,?)", params![id, dest])
        .map_err(fail)?;
    tx.execute("DELETE FROM organized_paths WHERE book=?", [id])
        .map_err(fail)?;
    for (_, to) in &paths {
        tx.execute(
            "INSERT INTO organized_paths VALUES(?,?)",
            params![to.to_str().ok_or_else(bad)?, id],
        )
        .map_err(fail)?;
    }
    let pending = if !copy || undo {
        let paths = paths
            .iter()
            .zip(&hashes)
            .map(|((from, to), hash)| (from, to, hash))
            .collect::<Vec<_>>();
        Some(serde_json::to_string(&paths).map_err(fail)?)
    } else {
        None
    };
    tx.execute(
        "INSERT OR REPLACE INTO book_receipts VALUES(?,?,?,?,?)",
        params![job, id, encoded, undo, pending],
    )
    .map_err(fail)?;
    tx.commit().map_err(fail)?;
    retire(db, job, id)?;
    Ok(json!({"moved":true}))
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    #[test]
    fn organized_book_round_trip() {
        for (copy, group) in [(true, true), (false, true), (false, false), (true, false)] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let (first, last) = (root.join("old"), root.join("new"));
            fs::create_dir(&first).unwrap();
            fs::create_dir(&last).unwrap();
            let db = Connection::open_in_memory().unwrap();
            db.execute_batch(
                "CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT,tracks TEXT);
            CREATE TABLE folders(path TEXT PRIMARY KEY,added INTEGER);
            CREATE TABLE book_folders(book TEXT,path TEXT);",
            )
            .unwrap();
            install(&db).unwrap();
            for path in [&first, &last] {
                db.execute("INSERT INTO folders VALUES(?,0)", [path.to_str().unwrap()])
                    .unwrap();
            }
            let from = if group { "old title" } else { "old.wav" };
            let to = if group {
                "Writer/Title"
            } else {
                "Writer/Title.wav"
            };
            if group {
                fs::create_dir(first.join(from)).unwrap();
            }
            let mut tracks = vec![];
            for n in 0..if group { 2 } else { 1 } {
                let path = if group {
                    first.join(from).join(format!("{n}.wav"))
                } else {
                    first.join(from)
                };
                let mut wav = b"RIFF".to_vec();
                wav.extend(38u32.to_le_bytes());
                wav.extend(b"WAVEfmt ");
                wav.extend(16u32.to_le_bytes());
                wav.extend([1, 0, 1, 0]);
                wav.extend(8000u32.to_le_bytes());
                wav.extend(16000u32.to_le_bytes());
                wav.extend([2, 0, 16, 0]);
                wav.extend(b"data");
                wav.extend(2u32.to_le_bytes());
                wav.extend([n, 0]);
                fs::write(&path, wav).unwrap();
                tracks.push(json!({"path":path,"start":n}));
            }
            let data=json!({"book":{"locked":false,"position":12,"title":"Title","author":"Writer"},"bookmarks":[{"seconds":5}]}).to_string();
            db.execute(
                "INSERT INTO books VALUES('fixed',?,?)",
                params![data, json!(tracks).to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO book_folders VALUES('fixed',?)",
                [first.to_str().unwrap()],
            )
            .unwrap();
            let step = |undo: bool| {
                json!({"job":"12345678-1234-1234-1234-123456789012","undo":undo,"entry":{
                  "id":"fixed","root":if undo{&last}else{&first},"destination":if undo{&first}else{&last},"from":if undo{to}else{from},"to":if undo{from}else{to},"copy":copy,"bytes":46*tracks.len()
                }})
            };
            let mut invalid = step(false);
            invalid["entry"]["to"] = json!("../other.wav");
            assert!(transfer(&db, &invalid).is_err());
            assert_eq!(transfer(&db, &step(false)).unwrap()["moved"], true);
            assert_eq!(transfer(&db, &step(false)).unwrap()["moved"], true);
            assert_eq!(first.join(from).exists(), copy);
            assert!(last.join(to).exists());
            assert_eq!(source(&db, "fixed").unwrap()["root"], json!(last));
            assert_eq!(tracked(&db).unwrap().len(), tracks.len());
            let file = if group {
                last.join(to).join("0.wav")
            } else {
                last.join(to)
            };
            let bytes = fs::read(&file).unwrap();
            let mut changed = bytes.clone();
            changed[44] = 42;
            fs::write(&file, changed).unwrap();
            assert!(transfer(&db, &step(true)).is_err());
            fs::write(&file, bytes).unwrap();
            transfer(&db, &step(true))
                .unwrap_or_else(|e| panic!("group={group} copy={copy} {e:?}"));
            assert!(first.join(from).exists());
            assert!(!last.join(to).exists());
            assert_eq!(
                db.query_row("SELECT data FROM books WHERE id='fixed'", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                data
            );
            assert_eq!(files(&db, "fixed").unwrap().2, tracks);
        }
    }
}
