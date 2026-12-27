use super::*;
use std::io::Write;

pub(super) fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(256)
        .collect()
}

fn report(dir: &Path, issues: &[V]) -> std::io::Result<()> {
    let path = dir.join("Bookshelf-skipped.txt");
    if issues.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    writeln!(
        file,
        "Bookshelf skipped {} records. No books were deleted.",
        issues.len()
    )?;
    for item in issues {
        writeln!(
            file,
            "{} | {} | {} | {}",
            item["title"].as_str().unwrap_or("Unknown title"),
            item["file"].as_str().unwrap_or("Unknown file"),
            item["id"].as_str().unwrap_or_default(),
            item["reason"].as_str().unwrap_or_default()
        )?;
    }
    file.persist(path)?;
    Ok(())
}

pub(super) fn validate(book: &V, id: &str) -> Result<(), &'static str> {
    if !book.is_object() {
        return Err("Missing book details");
    }
    if book.get("id").is_some_and(|v| v != id) {
        return Err("Book ID mismatch");
    }
    if book["title"].as_str().is_none_or(|s| s.trim().is_empty()) {
        return Err("Missing title");
    }
    if ["author", "series", "narrator", "kind", "cover"]
        .iter()
        .any(|k| !book[k].is_null() && !book[k].is_string())
    {
        return Err("Invalid book details");
    }
    Ok(())
}

fn page(p: &V, key: &str, default: u64) -> Result<usize, ApiError> {
    let n = match p.get(key) {
        None => default,
        Some(v) => v.as_u64().ok_or_else(bad)?,
    };
    usize::try_from(n).map_err(|_| bad())
}

pub(super) fn read(db: &Connection, c: &Ctx, p: &V, issues_only: bool) -> Result<V, ApiError> {
    let offset = page(p, "offset", 0)?;
    let limit = page(p, "limit", 50)?;
    if issues_only && !(1..=100).contains(&limit) {
        return Err(bad());
    }
    let query = p["query"].as_str().unwrap_or_default().to_lowercase();
    let mut books = Vec::new();
    let mut issues = Vec::new();
    // SQLite JSON functions in ORDER BY would abort the entire list on one malformed row.
    let mut stmt = db
        .prepare("SELECT id,data,tracks,bytes FROM books LEFT JOIN shelf_completed USING(id) WHERE id NOT IN (SELECT id FROM shelf_revoked) ORDER BY id")
        .map_err(fail)?;
    let mut rows = stmt.query([]).map_err(fail)?;
    while let Some(row) = rows.next().map_err(fail)? {
        let id = row
            .get_ref(0)
            .map_err(fail)?
            .as_str()
            .unwrap_or("Unknown ID");
        let data = row.get_ref(1).map_err(fail)?.as_str().unwrap_or_default();
        let mut record = serde_json::from_str::<V>(data).unwrap_or_default();
        let mut book = record.get_mut("book").map(V::take).unwrap_or_default();
        if let Err(reason) = validate(&book, id) {
            let tracks = serde_json::from_str::<V>(
                row.get_ref(2).map_err(fail)?.as_str().unwrap_or_default(),
            )
            .unwrap_or_default();
            let file = tracks[0]["path"]
                .as_str()
                .and_then(|s| s.rsplit(['/', '\\']).next())
                .map(clean);
            let title = book["title"]
                .as_str()
                .or_else(|| record["title"].as_str())
                .map(clean);
            issues.push(json!({"id":clean(id),"title":title,"file":file,"reason":reason}));
            continue;
        }
        if issues_only
            || (!p["kind"].is_null() && p["kind"] != book["kind"])
            || (!query.is_empty()
                && !["title", "author", "series", "narrator"].iter().any(|key| {
                    book[key]
                        .as_str()
                        .is_some_and(|v| v.to_lowercase().contains(&query))
                }))
        {
            continue;
        }
        book["id"] = json!(id);
        paired::local_status(&mut book, row.get(3).map_err(fail)?);
        cover::ensure(&mut book);
        books.push(book);
    }
    let mut stmt = db
        .prepare("SELECT DISTINCT id,title,file,reason FROM scan_issues ORDER BY title,file,id")
        .map_err(fail)?;
    for row in stmt.query_map([], |row| {
        Ok(json!({"id":row.get::<_,String>(0)?,"title":row.get::<_,String>(1)?,"file":row.get::<_,String>(2)?,"reason":row.get::<_,String>(3)?}))
    }).map_err(fail)? {
        issues.push(row.map_err(fail)?);
    }
    if issues_only {
        let total = issues.len();
        return Ok(
            json!({"total":total,"items":issues.into_iter().skip(offset).take(limit).collect::<Vec<_>>() }),
        );
    }
    if report(&c.data_dir(), &issues).is_err() {
        eprintln!("Could not refresh the Bookshelf skipped-record report.")
    }
    books.sort_by_key(|b| {
        std::cmp::Reverse((
            b["position"].as_f64().unwrap_or_default() > 0. && b["finished"] != true,
            b["last_played"].as_u64(),
            b["added"].as_u64(),
        ))
    });
    let frame: usize = if cfg!(target_os = "android") {
        512 * 1024
    } else {
        1024 * 1024
    };
    let mut remaining = frame - 1024;
    let mut covers = Vec::new();
    for (i, b) in books.iter_mut().enumerate() {
        if b["cover"].is_string() {
            covers.push((i, b["cover"].take()))
        }
        remaining = remaining.saturating_sub(serde_json::to_vec(b).map_err(fail)?.len() + 1);
    }
    remaining = remaining.min(if cfg!(target_os = "android") {
        192 * 1024
    } else {
        512 * 1024
    });
    for (i, cover) in covers {
        if let Some(left) = remaining.checked_sub(serde_json::to_vec(&cover).map_err(fail)?.len()) {
            books[i]["cover"] = cover;
            remaining = left;
        }
    }
    Ok(V::Array(books))
}
