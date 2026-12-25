use super::*;

pub(super) fn install(db: &Connection, c: &Ctx) -> Result<(), ApiError> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS folders(path TEXT PRIMARY KEY, added INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS book_folders(book TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY(book,path)) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS scan_issues(root TEXT NOT NULL,id TEXT NOT NULL,title TEXT NOT NULL,file TEXT NOT NULL,reason TEXT NOT NULL,PRIMARY KEY(root,id)) WITHOUT ROWID;
        CREATE TRIGGER IF NOT EXISTS drop_scan_issues AFTER DELETE ON folders BEGIN
            DELETE FROM scan_issues WHERE root=OLD.path;
        END;
        CREATE INDEX IF NOT EXISTS by_folder ON book_folders(path);
        CREATE TRIGGER IF NOT EXISTS book_folder_cleanup AFTER DELETE ON books BEGIN
            DELETE FROM book_folders WHERE book=OLD.id;
        END;").map_err(fail)?;
    // Older versions retained each audio file path but not the selected ancestor.
    // Recover only its direct parent. Locked AAX rows have no stored file path.
    let tx = db.unchecked_transaction().map_err(fail)?;
    // Previous migrations could treat the app-private offline cache as selected roots.
    // Drop only that synthetic classification, retaining the books and all track files.
    let cache = c.data_dir().join("bookshelf");
    for root in list(&tx)? {
        let path = Path::new(&root);
        if path.parent() == Some(cache.as_path())
            && path
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            tx.execute("DELETE FROM book_folders WHERE path=?", [&root])
                .map_err(fail)?;
            tx.execute("DELETE FROM folders WHERE path=?", [&root])
                .map_err(fail)?;
        }
    }
    {
        let mut old = tx
            .prepare(
                "SELECT id, CASE WHEN json_valid(tracks) THEN CASE WHEN json_type(tracks,'$[0].path')='text' THEN tracks ->> '$[0].path' END END FROM books
            WHERE typeof(id)='text' AND NOT EXISTS(SELECT 1 FROM book_folders WHERE book=books.id)",
            )
            .map_err(fail)?;
        let mut add = tx
            .prepare("INSERT OR IGNORE INTO folders VALUES(?,unixepoch())")
            .map_err(fail)?;
        let mut link = tx
            .prepare("INSERT INTO book_folders VALUES(?,?)")
            .map_err(fail)?;
        let rows = old
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(fail)?;
        for row in rows {
            let (id, path) = row.map_err(fail)?;
            let Some(path) = path else { continue };
            let Some(parent) = Path::new(&path).parent().filter(|p| p.is_absolute()) else {
                continue;
            };
            if parent == cache.join(&id) {
                continue;
            }
            let Some(parent) = parent.to_str() else {
                continue;
            };
            add.execute([parent]).map_err(fail)?;
            link.execute([id.as_str(), parent]).map_err(fail)?;
        }
    }
    tx.commit().map_err(fail)?;
    announce(db, c)
}
pub(super) fn list(db: &Connection) -> Result<Vec<String>, ApiError> {
    let mut stmt = db
        .prepare("SELECT path FROM folders ORDER BY added,path")
        .map_err(fail)?;
    stmt.query_map([], |row| row.get(0))
        .map_err(fail)?
        .collect::<rusqlite::Result<_>>()
        .map_err(fail)
}
fn announce(db: &Connection, c: &Ctx) -> Result<(), ApiError> {
    c.announce("bookshelf.folders", json!({"paths":list(db)?}));
    Ok(())
}
pub(super) fn add(db: &Connection, c: &Ctx, path: &Path) -> Result<(), ApiError> {
    if db
        .execute(
            "INSERT OR IGNORE INTO folders VALUES(?,unixepoch())",
            [path.to_str().ok_or_else(bad)?],
        )
        .map_err(fail)?
        != 0
    {
        announce(db, c)?;
    }
    Ok(())
}
pub(super) fn remove(db: &Connection, c: &Ctx, path: &Path) -> Result<V, ApiError> {
    let root = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let root = root.to_str().ok_or_else(bad)?;
    let tx = db.unchecked_transaction().map_err(fail)?;
    if tx
        .execute("DELETE FROM folders WHERE path=?", [root])
        .map_err(fail)?
        == 0
    {
        return Err(missing());
    }
    // A nested folder can have been scanned independently as well.
    let removed = tx
        .execute(
            "DELETE FROM books WHERE id IN (SELECT book FROM book_folders WHERE path=?1)
        AND NOT EXISTS(SELECT 1 FROM book_folders WHERE book=books.id AND path<>?1)",
            [root],
        )
        .map_err(fail)?;
    tx.execute("DELETE FROM book_folders WHERE path=?", [root])
        .map_err(fail)?;
    tx.commit().map_err(fail)?;
    #[cfg(target_os = "android")]
    if !list(db)?.iter().any(|p| Path::new(p).starts_with(root)) {
        storage::release(Path::new(root));
    }
    announce(db, c)?;
    c.announce("bookshelf.changed", json!({"removed":removed}));
    Ok(json!({"removed":removed}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn migrates_existing_audio_parent_without_hiding_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
        let dir = tmp.path().join("Books");
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,tracks TEXT NOT NULL)")
            .unwrap();
        db.execute(
            "INSERT INTO books VALUES('old',?)",
            [json!([{"path":dir.join("b1.mp3")}]).to_string()],
        )
        .unwrap();
        db.execute("INSERT INTO books VALUES('broken','{')", [])
            .unwrap();
        install(&db, &ctx).unwrap();
        install(&db, &ctx).unwrap();
        assert_eq!(json!(list(&db).unwrap()), json!([dir]));
        assert_eq!(remove(&db, &ctx, &dir).unwrap()["removed"], 1);
    }
    #[tokio::test]
    async fn remembers_folders_and_only_removes_owned_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
        let dir = tmp.path().join("Books");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("b1.aax");
        std::fs::write(&path, []).unwrap();
        let mut shelf = Bookshelf::default();
        shelf.start(ctx.clone()).await.unwrap();
        shelf.call("add_folder", json!({"path":dir}), &ctx).unwrap();
        shelf.scan.take().unwrap().await.unwrap();
        shelf.stop().await;
        shelf.start(ctx.clone()).await.unwrap();
        assert_eq!(
            shelf.call("folders", json!({}), &ctx).unwrap(),
            json!([dir.canonicalize().unwrap()])
        );
        assert_eq!(
            shelf.call("list", json!({}), &ctx).unwrap()[0]["title"],
            "b1"
        );
        assert_eq!(
            shelf
                .call("remove_folder", json!({"path":dir}), &ctx)
                .unwrap()["removed"],
            1
        );
        assert_eq!(shelf.call("list", json!({}), &ctx).unwrap(), json!([]));
        assert!(path.is_file());
        shelf.stop().await;
    }
}
