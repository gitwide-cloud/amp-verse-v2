use super::*;
pub(super) fn install(db: &Connection) -> Result<(), ApiError> {
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(fail)?;
    if version == 0 {
        db.execute_batch(include_str!("search.sql")).map_err(fail)?;
    }
    Ok(())
}

pub(super) fn search(db: &Connection, p: &V) -> Result<V, ApiError> {
    let query = p["query"].as_str().ok_or_else(bad)?.trim();
    if query.is_empty() || query.len() > 512 || query.contains('\0') {
        return Err(bad());
    }
    let id = match p.get("id") {
        None => None,
        Some(s) => Some(s.as_str().ok_or_else(bad)?),
    };
    // A search box contains literal text. Never pass FTS operators through to MATCH.
    let phrase = format!("\"{}\"*", query.replace('"', "\"\""));
    let mut s=db.prepare("SELECT book, at, substr(text,1,1500), kind FROM shelf_search WHERE shelf_search MATCH ?1 AND (?2 IS NULL OR book=?2) ORDER BY rank LIMIT 50").map_err(fail)?;
    let mut hits = s
        .query_map(rusqlite::params![phrase, id], |r| {
            let book: String = r.get(0)?;
            let at: f64 = r.get(1)?;
            let text: String = r.get(2)?;
            let kind: String = r.get(3)?;
            Ok(json!({"book":book,"at":at,"text":text,"kind":kind}))
        })
        .map_err(fail)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(fail)?;

    for hit in hits.iter_mut().filter(|v| v["kind"] == "transcript") {
        let book = hit["book"].as_str().ok_or_else(bad)?;
        let at = hit["at"].as_f64().ok_or_else(bad)?;
        let context:String=db.query_row("SELECT trim(coalesce((SELECT substr(text,-400) FROM transcript WHERE book=?1 AND start<?2 ORDER BY start DESC LIMIT 1),'') || ' ' || ?3 || ' ' || coalesce((SELECT substr(text,1,400) FROM transcript WHERE book=?1 AND start>?2 ORDER BY start LIMIT 1),''))",rusqlite::params![book,at,hit["text"].as_str()],|row|row.get(0)).map_err(fail)?;
        hit["text"] = V::String(context);
    }
    Ok(V::Array(hits))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrates_existing_records_and_tracks_edits() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE books(id TEXT PRIMARY KEY,data TEXT)")
            .unwrap();
        let data = json!({"chapters":[{"start":60,"title":"Café chapter"}],"bookmarks":[{"at":62.5,"note":"Review this"}]});
        let insert = |id: &str| {
            db.execute("INSERT INTO books VALUES(?,?)", [id, &data.to_string()])
                .unwrap()
        };
        insert("a");
        db.execute_batch(
            r#"INSERT INTO books VALUES('broken','{'),('bad-item','{"chapters":["invalid"]}')"#,
        )
        .unwrap();
        install(&db).unwrap();
        insert("b");
        install(&db).unwrap();
        let find = |q: &str| search(&db, &json!({"query":q})).unwrap();
        assert_eq!(find("cafe cha").as_array().unwrap().len(), 2);
        assert_eq!(
            search(&db, &json!({"query":"review","id":"b"})).unwrap()[0]["at"],
            62.5
        );
        assert_eq!(find("\" OR *"), json!([]));
        db.execute(
            "UPDATE books SET data=json_set(data,'$.bookmarks',json('[]')) WHERE id='b'",
            [],
        )
        .unwrap();
        assert_eq!(find("review").as_array().unwrap().len(), 1);
        db.execute("DELETE FROM books WHERE id='a'", []).unwrap();
        assert_eq!(find("review"), json!([]));
    }
}
