use super::*;
use rusqlite::params;
use std::io::Write;

pub(super) fn page(db: &Connection, id: &str, from: f64, to: f64) -> Result<V, ApiError> {
    if from >= to || from < 0. {
        return Err(bad());
    }
    let mut s=db.prepare("SELECT start,end,text,words FROM transcript WHERE book=?1 AND start>=?2 AND start<?3 ORDER BY start LIMIT 2001").map_err(fail)?;
    let mut rows = s.query(params![id, from, to]).map_err(fail)?;
    let mut segments = vec![];
    let mut budget = 440 * 1024usize;
    let mut next = None;
    while let Some(row) = rows.next().map_err(fail)? {
        let start: f64 = row.get(0).map_err(fail)?;
        let end: f64 = row.get(1).map_err(fail)?;
        let text: String = row.get(2).map_err(fail)?;
        let words: Option<String> = row.get(3).map_err(fail)?;
        let mut seg = json!({"start":start,"end":end,"text":text});
        if let Some(w) = words {
            seg["words"] = serde_json::from_str(&w).map_err(fail)?;
        }
        let size = seg.to_string().len() + 1;
        if size > budget || segments.len() == 2000 {
            next = Some(start);
            break;
        }
        budget -= size;
        segments.push(seg);
    }
    Ok(json!({"segments":segments,"next":next}))
}
pub(super) fn quote(db: &Connection, id: &str, at: f64) -> Result<String, ApiError> {
    let mut s=db.prepare("SELECT start,end,text,words FROM transcript WHERE book=?1 AND start>=?2 AND end>?3 AND start<?4 ORDER BY start LIMIT 200").map_err(fail)?;
    let from = (at - 30.).max(0.);
    let mut rows = s.query(params![id, from - 20., from, at]).map_err(fail)?;
    let mut parts = vec![];
    while let Some(row) = rows.next().map_err(fail)? {
        let start: f64 = row.get(0).map_err(fail)?;
        let end: f64 = row.get(1).map_err(fail)?;
        let words: Option<String> = row.get(3).map_err(fail)?;
        if let Some(w) = words
            && (start < from || end > at)
        {
            let list: Vec<V> = serde_json::from_str(&w).map_err(fail)?;
            for word in list {
                if word["t"].as_f64().is_some_and(|t| t >= from && t <= at) {
                    parts.push(word["w"].as_str().unwrap_or_default().to_string())
                }
            }
        } else {
            parts.push(row.get::<_, String>(2).map_err(fail)?);
        }
    }
    Ok(parts.join(" ").chars().take(2000).collect())
}
pub(super) fn save(db: &Connection, id: &str, p: &V, ctx: &Ctx) -> Result<(), ApiError> {
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(fail)?;
    let (txt, jsonfile) = stage(&transaction, id, p, ctx)?;
    let dir = ctx.data_dir().join("transcripts");
    txt.persist(dir.join(format!("{id}.txt"))).map_err(fail)?;
    jsonfile
        .persist(dir.join(format!("{id}.json")))
        .map_err(fail)?;
    transaction.commit().map_err(fail)
}

pub(super) fn stage(
    db: &rusqlite::Transaction<'_>,
    id: &str,
    p: &V,
    ctx: &Ctx,
) -> Result<(tempfile::NamedTempFile, tempfile::NamedTempFile), ApiError> {
    let segments = p["segments"]
        .as_array()
        .filter(|s| !s.is_empty())
        .ok_or_else(bad)?;
    let raw: String = db
        .query_row("SELECT data FROM books WHERE id=?", [id], |r| r.get(0))
        .map_err(fail)?;
    let mut data: V = serde_json::from_str(&raw).map_err(fail)?;
    if data["book"]["locked"] == true {
        return Err(ApiError::new(ErrorCode::Denied, "Locked by Audible."));
    }
    let duration = data["book"]["duration"].as_f64().ok_or_else(bad)?;

    db.execute("DELETE FROM transcript WHERE book=?", [id])
        .map_err(fail)?;
    db.execute(
        "DELETE FROM shelf_search WHERE book=? AND kind='transcript'",
        [id],
    )
    .map_err(fail)?;
    let mut prev = 0.;
    let dir = ctx.data_dir().join("transcripts");
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let mut txt = tempfile::NamedTempFile::new_in(&dir).map_err(fail)?;
    let mut jsonfile = tempfile::NamedTempFile::new_in(&dir).map_err(fail)?;
    for seg in segments {
        let start = seg["start"].as_f64().ok_or_else(bad)?;
        let end = seg["end"].as_f64().ok_or_else(bad)?;
        let text = seg["text"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 8192)
            .ok_or_else(bad)?;
        if start < prev
            || end <= start
            || end > duration
            || end - start > 20.001
            || seg.to_string().len() > 65536
        {
            return Err(bad());
        }
        prev = end;
        let words = if let Some(value) = seg.get("words") {
            let mut last = start;
            for w in value.as_array().ok_or_else(bad)? {
                last = w["t"]
                    .as_f64()
                    .filter(|t| *t >= last && *t <= end)
                    .ok_or_else(bad)?;
                if !w["w"].is_string() {
                    return Err(bad());
                }
            }
            Some(value.to_string())
        } else {
            None
        };
        db.execute(
            "INSERT INTO transcript VALUES(?,?,?,?,?)",
            params![id, start, end, text, words],
        )
        .map_err(fail)?;
        db.execute(
            "INSERT INTO shelf_search(text,book,at,kind) VALUES(?,?,?,'transcript')",
            params![text, id, start],
        )
        .map_err(fail)?;
        let t = start as u64;
        writeln!(
            txt,
            "[{:02}:{:02}:{:02}] {text}\n",
            t / 3600,
            t / 60 % 60,
            t % 60
        )
        .map_err(fail)?;
    }
    serde_json::to_writer(&mut jsonfile, segments).map_err(fail)?;
    data["book"]["transcript"] = json!(if p["aligned"] == true {
        "aligned"
    } else {
        "done"
    });
    for m in data["bookmarks"].as_array_mut().ok_or_else(bad)? {
        m["quote"] = json!(quote(db, id, m["at"].as_f64().ok_or_else(bad)?)?);
    }
    db.execute(
        "UPDATE books SET data=? WHERE id=?",
        params![data.to_string(), id],
    )
    .map_err(fail)?;
    Ok((txt, jsonfile))
}
pub(super) fn forget(ctx: &Ctx, id: &str) -> Result<(), ApiError> {
    for ext in ["txt", "json"] {
        if let Err(e) = std::fs::remove_file(
            ctx.data_dir()
                .join("transcripts")
                .join(format!("{id}.{ext}")),
        ) && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(fail(e));
        }
    }
    Ok(())
}
