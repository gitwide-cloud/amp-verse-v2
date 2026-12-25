//! File sorting is routed only through Library. Never accept source paths from callers.
use super::*;
use std::fs;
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
    for track in tracks {
        let path = Path::new(track["path"].as_str().ok_or_else(bad)?);
        let meta = path.symlink_metadata().map_err(fail)?;
        if !meta.is_file() || path.canonicalize().map_err(fail)? != path {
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
    Ok(json!({"id":id,"root":root,"from":from,"bytes":bytes,"tags":tags,"group":group}))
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
