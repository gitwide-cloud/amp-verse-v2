use rusqlite::{Connection, params};
use serde_json::Value;
use std::{fs, io, path::Path};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn normalized(path: &str) -> String {
    let path = path.replace('\\', "/");
    if let Some(rest) = path.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else {
        path.trim_start_matches("//?/").to_owned()
    }
}

struct Mapping {
    old: String,
    new: String,
    matched: bool,
}
fn translate(path: &str, maps: &mut [Mapping]) -> Result<Option<String>> {
    let p = normalized(path);
    for m in maps {
        let Some(prefix) = p.get(..m.old.len()) else {
            continue;
        };
        if prefix != m.old
            && !((m.old.starts_with("//") || m.old.as_bytes().get(1) == Some(&b':'))
                && prefix.eq_ignore_ascii_case(&m.old))
        {
            continue;
        }
        let suffix = &p[prefix.len()..];
        if !suffix.is_empty() && !suffix.starts_with('/') {
            continue;
        }
        let mut dest = Path::new(&m.new).to_owned();
        for part in suffix.split('/').filter(|s| !s.is_empty()) {
            if part == ".." || part == "." || part.contains(':') {
                return Err("Unsafe path in backup".into());
            }
            dest.push(part);
        }
        m.matched = true;
        return Ok(Some(dest.to_str().ok_or("Invalid path")?.to_owned()));
    }
    Ok(None)
}
fn field(v: &mut Value, maps: &mut [Mapping]) -> Result<()> {
    if let Some(s) = v.as_str()
        && let Some(target) = translate(s, maps)?
    {
        *v = Value::String(target)
    }
    Ok(())
}
pub fn apply(stage: &Path, spec: &str) -> Result<()> {
    let mut maps = Vec::new();
    for line in spec.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (old, new) = line
            .split_once("=>")
            .ok_or("Use old folder => new folder on each line")?;
        let old = normalized(old.trim()).trim_end_matches('/').to_owned();
        let new = new.trim();
        if old.is_empty() || !Path::new(new).is_absolute() || !Path::new(new).is_dir() {
            return Err(format!("Check the original folder and mounted destination {new}").into());
        }
        fs::read_dir(new)?;
        maps.push(Mapping {
            old,
            new: new.into(),
            matched: false,
        });
    }
    if maps.is_empty() {
        return Ok(());
    }
    maps.sort_by_key(|m| std::cmp::Reverse(m.old.len()));
    for name in ["settings.json", "engines/library/book_roots.json"] {
        let path = stage.join(name);
        if !path.try_exists()? {
            continue;
        }
        let mut doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
        let roots = if name == "settings.json" {
            if let Some(home) = doc.pointer_mut("/library/home") {
                field(home, &mut maps)?
            }
            doc.pointer_mut("/library/folders")
        } else {
            Some(&mut doc)
        };
        if let Some(Value::Array(roots)) = roots {
            let mut seen = std::collections::HashSet::new();
            for root in roots {
                field(root, &mut maps)?;
                let s = root.as_str().ok_or("Invalid folder")?;
                if !Path::new(s).is_absolute() || !seen.insert(s.to_owned()) {
                    return Err(format!("Unmapped or duplicate folder {s}").into());
                }
            }
        }
        fs::write(path, serde_json::to_vec(&doc)?)?;
    }
    let music = stage.join("engines/library/music-index.sqlite");
    if music.try_exists()? {
        let mut db = Connection::open(music)?;
        let tx = db.transaction()?;
        {
            let mut q = tx.prepare("SELECT id,folder,row FROM songs")?;
            let mut rows = q.query([])?;
            while let Some(r) = rows.next()? {
                let Some(new) = translate(&r.get::<_, String>(1)?, &mut maps)? else {
                    continue;
                };
                let mut pair: Value = serde_json::from_slice(r.get_ref(2)?.as_blob()?)?;
                pair[1]["folder"] = new.clone().into();
                pair[1]["root"] = new.clone().into();
                let rel = normalized(pair[1]["relative"].as_str().ok_or("Invalid track path")?)
                    .replace('/', std::path::MAIN_SEPARATOR_STR);
                if rel
                    .split(std::path::MAIN_SEPARATOR)
                    .any(|s| s.is_empty() || s == ".." || s == "." || s.contains(':'))
                {
                    return Err("Invalid relative track path".into());
                }
                pair[1]["relative"] = rel.clone().into();
                pair[0]["path"] = rel.into();
                tx.execute(
                    "UPDATE songs SET folder=?,row=? WHERE id=?",
                    params![new, serde_json::to_vec(&pair)?, r.get::<_, String>(0)?],
                )?;
            }
        }
        column(&tx, "folders", "folder", &mut maps)?;
        tx.commit()?;
    }
    let books = stage.join("engines/bookshelf/bookshelf.db");
    if books.try_exists()? {
        let mut db = Connection::open(books)?;
        let tx = db.transaction()?;
        for (table, col) in [
            ("folders", "path"),
            ("book_folders", "path"),
            ("scan_issues", "root"),
        ] {
            if tx.table_exists(None, table)? {
                column(&tx, table, col, &mut maps)?
            }
        }
        {
            let mut q = tx.prepare("SELECT id,tracks FROM books")?;
            let mut rows = q.query([])?;
            while let Some(r) = rows.next()? {
                let mut tracks: Vec<Value> = serde_json::from_str(&r.get::<_, String>(1)?)?;
                let mut changed = false;
                for track in &mut tracks {
                    if let Some(p) = track["path"].as_str()
                        && let Some(new) = translate(p, &mut maps)?
                    {
                        track["path"] = new.into();
                        changed = true
                    }
                }
                if changed {
                    tx.execute(
                        "UPDATE books SET tracks=? WHERE id=?",
                        params![serde_json::to_string(&tracks)?, r.get::<_, String>(0)?],
                    )?;
                }
            }
        }
        tx.commit()?;
    }
    if let Some(m) = maps.iter().find(|m| !m.matched) {
        return Err(io::Error::other(format!("No stored paths matched {}", m.old)).into());
    }
    Ok(())
}
fn column(db: &Connection, table: &str, col: &str, maps: &mut [Mapping]) -> Result<()> {
    let paths = db
        .prepare(&format!("SELECT DISTINCT {col} FROM {table}"))?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for path in paths {
        if let Some(new) = translate(&path, maps)? {
            db.execute(
                &format!("UPDATE {table} SET {col}=? WHERE {col}=?"),
                params![new, path],
            )?;
        }
    }
    Ok(())
}

#[test]
fn move_share() -> Result<()> {
    let stage = tempfile::tempdir()?;
    let dir = stage.path();
    let old = r"\\NAS\Share";
    let music = dir.join("engines/library");
    let books = dir.join("engines/bookshelf");
    fs::create_dir_all(&music)?;
    fs::create_dir_all(&books)?;
    fs::write(
        dir.join("settings.json"),
        serde_json::json!({"library":{"folders":[old],"home":old}}).to_string(),
    )?;
    let db = Connection::open(music.join("music-index.sqlite"))?;
    db.execute_batch("CREATE TABLE songs(id TEXT PRIMARY KEY,folder TEXT,row BLOB); CREATE TABLE folders(folder TEXT PRIMARY KEY,stamp INTEGER);")?;
    db.execute("INSERT INTO folders VALUES(?,42)", [old])?;
    db.execute("INSERT INTO songs VALUES('abc',?,?)",params![old,serde_json::to_vec(&serde_json::json!([{"title":"unchanged","path":r"sub\x.mp3"},{"id":"abc","relative":r"sub\x.mp3","root":old,"folder":old}]))?])?;
    let shelf = Connection::open(books.join("bookshelf.db"))?;
    shelf.execute_batch("CREATE TABLE books(id TEXT,tracks TEXT);")?;
    shelf.execute(
        "INSERT INTO books VALUES('book',?)",
        [serde_json::json!([{"path":r"\\NAS\Share\file.m4b"}]).to_string()],
    )?;
    apply(dir, &format!("{old} => {}", dir.display()))?;
    let row: Value = serde_json::from_slice(&db.query_row(
        "SELECT row FROM songs WHERE id='abc' AND folder=?",
        [dir.to_str().unwrap()],
        |r| r.get::<_, Vec<u8>>(0),
    )?)?;
    assert_eq!(
        row[0]["path"],
        Path::new("sub").join("x.mp3").to_str().unwrap()
    );
    assert_eq!(row[0]["title"], "unchanged");
    let tracks: Value = serde_json::from_str(&shelf.query_row(
        "SELECT tracks FROM books WHERE id='book'",
        [],
        |r| r.get::<_, String>(0),
    )?)?;
    assert_eq!(tracks[0]["path"], dir.join("file.m4b").to_str().unwrap());
    assert!(apply(dir, &format!("//NAS/Sha => {}", dir.display())).is_err());
    Ok(())
}
