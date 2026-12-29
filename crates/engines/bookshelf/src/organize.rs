//! Library sorting and local Bookshelf repairs. Never accept source paths from callers.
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
    source_entry(db, id, false)
}

fn source_entry(db: &Connection, id: &str, repairing: bool) -> Result<V, ApiError> {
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
        if (rel.as_os_str().is_empty() && !(repairing && group))
            || from.as_ref().is_some_and(|r| r != &rel)
        {
            return Err(bad());
        }
        from = Some(rel);
    }
    let movable = repairing
        || !group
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
        CREATE TABLE IF NOT EXISTS book_repairs(book TEXT PRIMARY KEY,paths TEXT NOT NULL);
        CREATE TRIGGER IF NOT EXISTS repair_cleanup AFTER DELETE ON books BEGIN DELETE FROM book_repairs WHERE book=OLD.id; END;
        CREATE TABLE IF NOT EXISTS book_receipts(job TEXT, book TEXT, hashes TEXT NOT NULL, undone INTEGER NOT NULL, pending TEXT, PRIMARY KEY(job,book));
        CREATE TABLE IF NOT EXISTS book_staging(job TEXT,book TEXT,plan TEXT NOT NULL,path TEXT NOT NULL UNIQUE,stage TEXT NOT NULL,identity TEXT NOT NULL,PRIMARY KEY(job,book,path));
        CREATE TRIGGER IF NOT EXISTS staging_cleanup AFTER DELETE ON books BEGIN
        DELETE FROM book_staging WHERE book=OLD.id; END;
        CREATE TRIGGER IF NOT EXISTS organized_cleanup AFTER DELETE ON books BEGIN
        DELETE FROM organized_paths WHERE book=OLD.id;
        DELETE FROM book_receipts WHERE book=OLD.id; END;").map_err(fail)
}

pub(super) fn tracked(db: &Connection) -> ResultOf<std::collections::HashSet<PathBuf>> {
    let mut stmt = db
        .prepare("SELECT path FROM organized_paths")
        .map_err(fail)?;
    let mut known = stmt
        .query_map([], |r| r.get::<_, String>(0).map(PathBuf::from))
        .map_err(fail)?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()
        .map_err(fail)?;
    // A replacement file must still be discoverable on the next ordinary scan.
    let mut pending = db
        .prepare("SELECT path,identity FROM book_staging UNION ALL
            SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[3][0]') FROM book_repairs r,json_each(r.paths) j")
        .map_err(fail)?;
    let mut rows = pending.query([]).map_err(fail)?;
    while let Some(row) = rows.next().map_err(fail)? {
        let path = PathBuf::from(row.get::<_, String>(0).map_err(fail)?);
        let key: String = row.get(1).map_err(fail)?;
        if identity(&path).is_ok_and(|current| current == key) {
            known.insert(path);
        }
    }
    Ok(known)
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
    let mut staged = tempfile::Builder::new()
        .prefix(".amp-sort-")
        .tempfile_in(to.parent().ok_or_else(bad)?)
        .map_err(fail)?;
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

// A digest alone cannot tell our published copy from a different file containing
// identical audio. Persist the staged file identity before the no-clobber rename.
fn identity(path: &Path) -> ResultOf<String> {
    let file = fs::File::open(path).map_err(fail)?;
    if path.canonicalize().map_err(fail)? != path {
        return Err(bad());
    }
    handle_identity(&file)
}

fn handle_identity(file: &fs::File) -> ResultOf<String> {
    let meta = file.metadata().map_err(fail)?;
    if !meta.is_file() {
        return Err(bad());
    }
    #[cfg(unix)]
    let key = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(windows)]
    let key = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns a live handle and info is a writable native structure.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(fail(()));
        }
        (
            u64::from(info.dwVolumeSerialNumber),
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        )
    };
    if key.1 == 0 || key.1 == u64::MAX {
        return Err(bad());
    }
    serde_json::to_string(&(key, meta.created().ok(), meta.modified().ok())).map_err(fail)
}

// NTFS can give a renamed file the creation time of a recently deleted
// destination. Hold the verified staging object across rename so restoring
// that timestamp never touches a replacement at the published path.
#[cfg(windows)]
fn staging_handle(path: &Path, key: &str) -> ResultOf<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES};
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .open(path)
        .map_err(fail)?;
    if handle_identity(&file)? != key {
        return Err(bad());
    }
    Ok(file)
}

#[cfg(windows)]
fn restore_created(file: &fs::File, created: std::time::SystemTime) -> ResultOf<()> {
    use std::os::windows::fs::FileTimesExt;
    if file.metadata().and_then(|m| m.created()).map_err(fail)? != created {
        file.set_times(fs::FileTimes::new().set_created(created))
            .map_err(fail)?;
    }
    Ok(())
}

type TransferPath = (PathBuf, PathBuf);
fn publish(
    db: &Connection,
    p: &V,
    new: &Path,
    paths: &[TransferPath],
    hashes: &[String],
) -> ResultOf<()> {
    let job = p["job"].as_str().ok_or_else(bad)?;
    let book = p["entry"]["id"].as_str().ok_or_else(bad)?;
    let plan = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(p, paths, hashes)).map_err(fail)?)
    );
    let mut saved = std::collections::HashMap::new();
    {
        let mut stmt = db
            .prepare("SELECT path,stage,identity,plan FROM book_staging WHERE job=? AND book=?")
            .map_err(fail)?;
        let mut rows = stmt.query(params![job, book]).map_err(fail)?;
        while let Some(row) = rows.next().map_err(fail)? {
            let old: String = row.get(3).map_err(fail)?;
            if old != plan {
                return Err(bad());
            }
            saved.insert(
                PathBuf::from(row.get::<_, String>(0).map_err(fail)?),
                (
                    PathBuf::from(row.get::<_, String>(1).map_err(fail)?),
                    row.get::<_, String>(2).map_err(fail)?,
                ),
            );
        }
    }
    let group = paths.len() > 1;
    if saved.is_empty() {
        if new.symlink_metadata().is_ok() {
            return Err(bad());
        }
    } else {
        if saved.len() != paths.len() || paths.iter().any(|(_, to)| !saved.contains_key(to)) {
            return Err(bad());
        }
        if group && new.try_exists().map_err(fail)? {
            if !new.symlink_metadata().map_err(fail)?.is_dir()
                || new.canonicalize().map_err(fail)? != new
            {
                return Err(bad());
            }
            for entry in fs::read_dir(new).map_err(fail)? {
                if !saved.contains_key(&entry.map_err(fail)?.path()) {
                    return Err(bad());
                }
            }
        }
    }

    let mut staged = Vec::new();
    for ((from, to), hash) in paths.iter().zip(hashes) {
        if let Some((stage, key)) = saved.get(to) {
            if to.symlink_metadata().is_ok() {
                if identity(to)? != *key || digest(to)? != *hash {
                    return Err(bad());
                }
                continue;
            }
            if stage.symlink_metadata().is_ok() {
                if stage.parent() != new.parent()
                    || !stage
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.starts_with(".amp-sort-"))
                    || identity(stage)? != *key
                    || digest(stage)? != *hash
                {
                    return Err(bad());
                }
                // A previous process stopped between journaling and publication.
                staged.push((
                    tempfile::TempPath::try_from_path(stage).map_err(fail)?,
                    to,
                    key.clone(),
                ));
                continue;
            }
        }
        let file = checked_copy(from, new, hash)?.into_temp_path();
        let key = identity(&file)?;
        staged.push((file, to, key));
    }
    let tx = db.unchecked_transaction().map_err(fail)?;
    for (file, to, key) in &staged {
        tx.execute("INSERT INTO book_staging(job,book,plan,path,stage,identity) VALUES(?,?,?,?,?,?) ON CONFLICT(job,book,path) DO UPDATE SET stage=excluded.stage,identity=excluded.identity",params![job,book,plan,to.to_str().ok_or_else(bad)?,file.to_str().ok_or_else(bad)?,key]).map_err(fail)?;
    }
    tx.commit().map_err(fail)?;
    if group && (saved.is_empty() || !new.try_exists().map_err(fail)?) {
        fs::create_dir(new).map_err(fail)?;
    }
    for (file, to, key) in staged {
        #[cfg(windows)]
        let held = staging_handle(&file, &key)?;
        #[cfg(windows)]
        let created = held.metadata().and_then(|m| m.created()).map_err(fail)?;
        file.persist_noclobber(to).map_err(fail)?;
        #[cfg(windows)]
        {
            restore_created(&held, created)?;
            drop(held);
        }
        if identity(to)? != key {
            return Err(bad());
        }
    }
    Ok(())
}

// The first three fields also decode older pending receipts. Without identities
// an interrupted operation can finish only if no source remains to delete.
type Cleanup = (PathBuf, PathBuf, String, Option<(String, String)>);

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
    let paths: Vec<Cleanup> = serde_json::from_str(&pending)
        .or_else(|_| {
            serde_json::from_str::<Vec<(PathBuf, PathBuf, String)>>(&pending).map(|old| {
                old.into_iter()
                    .map(|(from, to, hash)| (from, to, hash, None))
                    .collect()
            })
        })
        .map_err(fail)?;
    for (from, to, hash, keys) in &paths {
        if digest(to)? != *hash {
            return Err(bad());
        }
        if from.try_exists().map_err(fail)? {
            let (src, dst) = keys.as_ref().ok_or_else(bad)?;
            if digest(from)? != *hash || identity(to)? != *dst || identity(from)? != *src {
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
fn repair_error(message: &str) -> ApiError {
    ApiError::new(ErrorCode::Failed, message)
}

fn component(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .take(90)
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = cleaned.trim_matches([' ', '.']);
    if name.is_empty() {
        "Unknown".into()
    } else {
        name.into()
    }
}

fn download(path: &Path) -> bool {
    path.to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".mp3.download")
}

pub(super) fn repair(db: &Connection, p: &V) -> ResultOf<V> {
    use lofty::file::AudioFile;
    let id = p["id"].as_str().ok_or_else(bad)?;
    let action = p["action"].as_str().ok_or_else(bad)?;
    let (root, tags, tracks) = files(db, id)?;
    let saved: Option<String> = db
        .query_row("SELECT paths FROM book_repairs WHERE book=?", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(fail)?;
    if let Some(raw) = saved {
        let paths: Vec<Cleanup> = serde_json::from_str(&raw).map_err(fail)?;
        let token = format!("{:x}", Sha256::digest(&raw));
        let originals: Vec<_> = paths
            .iter()
            .filter(|x| download(&x.0))
            .map(|x| json!({"from":x.0,"to":x.1}))
            .collect();
        if originals.is_empty() {
            return Err(repair_error(
                "This book has already been repaired. No download originals remain.",
            ));
        }
        if action == "preview" {
            return Ok(json!({"purge":true,"files":originals,"token":token}));
        }
        if action != "purge" || p["token"] != token || p["confirm"] != true {
            return Err(bad());
        }
        // Check the complete receipt before removing even the first original.
        for (from, to, hash, keys) in &paths {
            let (src, dst) = keys.as_ref().ok_or_else(bad)?;
            if !to.starts_with(&root)
                || !from.starts_with(&root)
                || to.canonicalize().map_err(fail)? != *to
                || !tracks
                    .iter()
                    .any(|t| t["path"].as_str().map(Path::new) == Some(to.as_path()))
                || identity(to)? != *dst
                || digest(to)? != *hash
                || (from.try_exists().map_err(fail)?
                    && (from.canonicalize().map_err(fail)? != *from
                        || identity(from)? != *src
                        || digest(from)? != *hash))
            {
                return Err(repair_error("A file changed. Original files were kept."));
            }
        }
        for (from, to, hash, keys) in &paths {
            if download(from) && from.try_exists().map_err(fail)? {
                let (src, dst) = keys.as_ref().ok_or_else(bad)?;
                if identity(from)? != *src
                    || identity(to)? != *dst
                    || digest(to)? != *hash
                    || digest(from)? != *hash
                {
                    return Err(bad());
                }
                fs::remove_file(from).map_err(fail)?;
            }
        }
        // A mixed set keeps its original ordinary MP3 chapters. Remember their
        // identities so the next scan does not create a second, partial book.
        let retained: Vec<_> = paths.iter().filter(|x| !download(&x.0)).collect();
        if retained.is_empty() {
            db.execute("DELETE FROM book_repairs WHERE book=?", [id])
                .map_err(fail)?;
        } else {
            db.execute(
                "UPDATE book_repairs SET paths=? WHERE book=?",
                params![serde_json::to_string(&retained).map_err(fail)?, id],
            )
            .map_err(fail)?;
        }
        return Ok(V::Null);
    }
    let mut entry = source_entry(db, id, true)?;
    let mut target = PathBuf::from("Sorted books").join(component(
        tags["author"].as_str().unwrap_or("Unknown author"),
    ));
    if let Some(series) = tags["series"].as_str().filter(|s| !s.is_empty()) {
        target.push(component(series));
    }
    let mut title = component(tags["title"].as_str().unwrap_or("Untitled"));
    if let Some(n) = tags["series_index"].as_f64() {
        title = format!("{n:02} - {title}");
    }
    let group = tracks.len() > 1;
    target.push(if group { title } else { format!("{title}.mp3") });
    let mut files = vec![];
    let mut found = false;
    for t in &tracks {
        let from = Path::new(t["path"].as_str().ok_or_else(bad)?);
        found |= download(from);
        if !download(from)
            && !from
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
        {
            return Err(repair_error(
                "Only MP3 books with .mp3.download files can be repaired here.",
            ));
        }
        let to = repair_target(&root.join(&target), from, group)?;
        if files.iter().any(|v: &V| {
            v["to"]
                .as_str()
                .is_some_and(|x| x.eq_ignore_ascii_case(&to.to_string_lossy()))
        }) {
            return Err(repair_error("Two chapters have the same filename."));
        }
        files.push(json!({"from":from,"to":to}));
    }
    if !found {
        return Err(repair_error("This book has no .mp3.download files."));
    }
    entry["to"] = json!(target);
    entry["destination"] = json!(root);
    entry["copy"] = json!(true);
    let token = format!("{:x}", Sha256::digest(json!([entry, files]).to_string()));
    if action == "preview" {
        return Ok(json!({"files":files,"token":token,"purge":false}));
    }
    if action != "copy" || p["token"] != token {
        return Err(bad());
    }
    for t in tracks {
        let path = Path::new(t["path"].as_str().ok_or_else(bad)?);
        let audio =
            lofty::probe::Probe::new(std::io::BufReader::new(fs::File::open(path).map_err(fail)?))
                .guess_file_type()
                .map_err(fail)?;
        if audio.file_type() != Some(lofty::file::FileType::Mpeg)
            || !audio
                .read()
                .is_ok_and(|a| !a.properties().duration().is_zero())
        {
            return Err(repair_error(
                "Could not verify MP3 audio. Original files were kept.",
            ));
        }
    }
    let result = transfer_inner(
        db,
        &json!({"entry":entry,"job":&token[..36],"undo":false}),
        true,
    )?;
    if result["moved"] != true {
        return Err(repair_error(
            "Could not copy this book. Check the folder and try again.",
        ));
    }
    Ok(V::Null)
}

fn repair_target(new: &Path, from: &Path, group: bool) -> ResultOf<PathBuf> {
    if !group {
        return Ok(new.to_owned());
    }
    let name = if download(from) {
        from.file_stem()
    } else {
        from.file_name()
    };
    Ok(new.join(name.ok_or_else(bad)?))
}
#[cfg(all(test, not(target_os = "android")))]
#[test]
fn copy_then_confirm_purge() {
    for (changed, group) in [(true, false), (false, false), (true, true), (false, true)] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT,tracks TEXT);CREATE TABLE folders(path TEXT PRIMARY KEY,added INTEGER);CREATE TABLE book_folders(book TEXT,path TEXT);").unwrap();
        install(&db).unwrap();
        db.execute("INSERT INTO folders VALUES(?,0)", [root.to_str().unwrap()])
            .unwrap();
        db.execute(
            "INSERT INTO book_folders VALUES('b',?)",
            [root.to_str().unwrap()],
        )
        .unwrap();
        let src = root.join("old.mp3.download");
        let mut mp3 = Vec::new();
        for _ in 0..100 {
            mp3.extend([0xff, 0xfb, 0x90, 0]);
            mp3.extend([0; 413]);
        }
        fs::write(&src, &mp3).unwrap();
        let other = root.join("other.mp3");
        let mut tracks = vec![json!({"path":src})];
        if group {
            fs::write(&other, &mp3).unwrap();
            tracks.push(json!({"path":other}));
        }
        db.execute(
            "INSERT INTO books VALUES('b',?,?)",
            params![
                json!({"book":{"title":"Novel","author":"Writer","locked":false,"position":12}})
                    .to_string(),
                json!(tracks).to_string()
            ],
        )
        .unwrap();
        let preview = json!({"action":"preview","id":"b"});
        let plan = repair(&db, &preview).unwrap();
        let dst = root.join(if group {
            "Sorted books/Writer/Novel/old.mp3"
        } else {
            "Sorted books/Writer/Novel.mp3"
        });
        repair(
            &db,
            &json!({"action":"copy","id":"b","token":plan["token"]}),
        )
        .unwrap();
        assert_eq!(fs::read(&dst).unwrap(), mp3);
        assert!(src.exists());
        assert_eq!(files(&db, "b").unwrap().1["position"], 12);
        let plan = repair(&db, &preview).unwrap();
        let mut purge = json!({"action":"purge","id":"b","token":plan["token"]});
        assert!(repair(&db, &purge).is_err());
        purge["confirm"] = json!(true);
        if changed {
            fs::write(
                if group {
                    dst.with_file_name("other.mp3")
                } else {
                    dst.clone()
                },
                b"broken",
            )
            .unwrap();
            assert!(repair(&db, &purge).is_err());
            assert!(src.exists());
            continue;
        }
        repair(&db, &purge).unwrap();
        assert!(!src.exists());
        if group {
            assert_eq!(fs::read(&other).unwrap(), mp3);
            assert!(tracked(&db).unwrap().contains(&other));
            assert!(repair(&db, &preview).is_err());
            assert_eq!(files(&db, "b").unwrap().2.len(), 2);
        }
        assert_eq!(fs::read(dst).unwrap(), mp3);
    }
}
pub(super) fn transfer(db: &Connection, p: &V) -> ResultOf<V> {
    transfer_inner(db, p, false)
}
fn transfer_inner(db: &Connection, p: &V, repairing: bool) -> ResultOf<V> {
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
    let current = source_entry(db, id, repairing)?;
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
    if (new.starts_with(&old) && !(repairing && group && old == Path::new(dest)))
        || old.starts_with(&new)
        || (!group
            && !repairing
            && old
                .extension()
                .and_then(|v| v.to_str())
                .is_none_or(|ext| !new.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))))
    {
        return Err(bad());
    }
    let existing = copy && undo;
    if !repairing && group && fs::read_dir(&old).map_err(fail)?.count() != tracks.len() {
        return Ok(json!({"skipped":true}));
    }
    let mut paths = vec![];
    let mut hashes = vec![];
    let mut sources = vec![];
    for t in &mut tracks {
        let from = PathBuf::from(t["path"].as_str().ok_or_else(bad)?);
        let to = if repairing {
            repair_target(&new, &from, group)?
        } else if group {
            new.join(from.file_name().ok_or_else(bad)?)
        } else {
            new.clone()
        };
        sources.push(identity(&from)?);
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
        publish(db, p, &new, &paths, &hashes)?;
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
    let pending = if repairing || !copy || undo {
        let paths = paths
            .iter()
            .zip(&hashes)
            .zip(sources)
            .map(|(((from, to), hash), src)| Ok((from, to, hash, (src, identity(to)?))))
            .collect::<ResultOf<Vec<_>>>()?;
        let raw = serde_json::to_string(&paths).map_err(fail)?;
        if repairing {
            tx.execute("INSERT INTO book_repairs VALUES(?,?)", params![id, raw])
                .map_err(fail)?;
            None
        } else {
            Some(raw)
        }
    } else {
        None
    };
    tx.execute(
        "INSERT OR REPLACE INTO book_receipts VALUES(?,?,?,?,?)",
        params![job, id, encoded, undo, pending],
    )
    .map_err(fail)?;
    tx.execute(
        "DELETE FROM book_staging WHERE job=? AND book=?",
        params![job, id],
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
    fn cleanup_rejects_identical_replacements_and_unverified_legacy_deletes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY);")
            .unwrap();
        install(&db).unwrap();
        let from = root.join("old.wav");
        let to = root.join("new.wav");
        fs::write(&from, b"fixture").unwrap();
        fs::copy(&from, &to).unwrap();
        let hash = digest(&from).unwrap();
        let save = |pending: V| {
            db.execute(
                "INSERT OR REPLACE INTO book_receipts VALUES('job','book','[]',0,?)",
                [pending.to_string()],
            )
            .unwrap();
        };
        let legacy = json!([[from, to, hash]]);
        save(legacy.clone());
        assert!(retire(&db, "job", "book").is_err());
        save(json!([[
            from,
            to,
            hash,
            [identity(&from).unwrap(), identity(&to).unwrap()]
        ]]));
        for path in [&from, &to] {
            let held = root.join("held.wav");
            fs::rename(path, &held).unwrap();
            fs::copy(&held, path).unwrap();
            assert!(retire(&db, "job", "book").is_err());
            assert!(from.exists() && to.exists());
            fs::remove_file(path).unwrap();
            fs::rename(&held, path).unwrap();
        }
        retire(&db, "job", "book").unwrap();
        assert!(!from.exists() && to.exists());
        save(legacy);
        retire(&db, "job", "book").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn tunneled_birth_time_restored_on_original_handle_only() {
        use std::os::windows::fs::FileTimesExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let staged = root.join("staged");
        let published = root.join("dest");
        fs::write(&staged, b"fixture").unwrap();
        let key = identity(&staged).unwrap();
        let held = staging_handle(&staged, &key).unwrap();
        let created = held.metadata().unwrap().created().unwrap();
        fs::rename(&staged, &published).unwrap();
        // Simulate NTFS tunneling even on a share that does not enable it.
        let old = created - std::time::Duration::from_secs(60);
        held.set_times(fs::FileTimes::new().set_created(old))
            .unwrap();
        let changed = held.metadata().unwrap().created().unwrap();
        // Some SMB servers ignore creation time updates altogether.
        if changed != created {
            assert_ne!(identity(&published).unwrap(), key);
        }
        fs::rename(&published, &staged).unwrap();
        fs::copy(&staged, &published).unwrap();
        let replacement = identity(&published).unwrap();
        restore_created(&held, created).unwrap();
        drop(held);
        assert_eq!(identity(&staged).unwrap(), key);
        assert_eq!(identity(&published).unwrap(), replacement);
        assert!(staging_handle(&published, &key).is_err());
    }

    #[test]
    fn organized_book_round_trip() {
        for (copy, group) in [(true, true), (false, true), (false, false), (true, false)] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let (first, last) = (root.join("old"), root.join("new"));
            fs::create_dir(&first).unwrap();
            fs::create_dir(&last).unwrap();
            let store = root.join("bookshelf.db");
            let db = Connection::open(&store).unwrap();
            // Keep a single journal file on network-backed temporary roots.
            db.execute_batch("PRAGMA journal_mode=PERSIST").unwrap();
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
            // Stop after all output files are visible but before updating the index.
            db.execute_batch("CREATE TEMP TRIGGER interrupt BEFORE UPDATE OF tracks ON books BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
            assert!(transfer(&db, &step(false)).is_err());
            assert!(first.join(from).exists());
            assert!(last.join(to).exists());
            drop(db);
            let db = Connection::open(&store).unwrap();
            db.execute_batch("PRAGMA journal_mode=PERSIST").unwrap();
            let published = if group {
                last.join(to).join("0.wav")
            } else {
                last.join(to)
            };
            let protected = root.join("owned");
            fs::rename(&published, &protected).unwrap();
            fs::copy(&protected, &published).unwrap();
            let unrelated = identity(&published).unwrap();
            // Identical bytes with a different file identity are still unrelated.
            assert!(transfer(&db, &step(false)).is_err());
            assert_eq!(identity(&published).unwrap(), unrelated);
            assert!(!tracked(&db).unwrap().contains(&published));
            assert!(first.join(from).exists());
            fs::remove_file(&published).unwrap();
            fs::rename(&protected, &published).unwrap();
            if group {
                fs::remove_file(last.join(to).join("1.wav")).unwrap();
            }
            let original = identity(&published).unwrap();
            if !group {
                // Journal exists, but the process stopped before the first rename.
                let staged: String = db
                    .query_row("SELECT stage FROM book_staging", [], |r| r.get(0))
                    .unwrap();
                fs::rename(&published, staged).unwrap();
            }
            assert_eq!(transfer(&db, &step(false)).unwrap()["moved"], true);
            assert_eq!(transfer(&db, &step(false)).unwrap()["moved"], true);
            assert_eq!(identity(&published).unwrap(), original);
            assert_eq!(
                db.query_row("SELECT count(*) FROM book_staging", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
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
