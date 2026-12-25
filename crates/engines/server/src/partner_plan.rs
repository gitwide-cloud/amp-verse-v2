//! Estimate only eligible files. Equal titles and sizes are not proof of identity.
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(serde::Deserialize)]
struct Row {
    id: String,
    size: Option<u64>,
    access: Option<String>,
    visibility: Option<String>,
}

#[derive(serde::Deserialize)]
struct Page {
    total: usize,
    songs: Vec<Row>,
}

fn append(
    rows: &mut Vec<Row>,
    page: Page,
    total: &mut Option<usize>,
    limit: usize,
) -> Result<bool> {
    if page.total > 500_000
        || page.songs.len() > limit
        || page.total != *total.get_or_insert(page.total)
        || rows.len() + page.songs.len() > page.total
        || (page.songs.is_empty() && rows.len() < page.total)
    {
        return Err(bad());
    }
    rows.extend(page.songs);
    Ok(rows.len() == page.total)
}

fn eligible(row: &Row) -> bool {
    row.access.is_none()
        && row.visibility.as_deref() == Some("public")
        && row.size.is_some_and(|s| s > 0)
}

fn hash(value: Value) -> Result<String> {
    let h = value.as_str().ok_or_else(bad)?;
    if h.len() != 64 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad());
    }
    Ok(h.to_ascii_lowercase())
}

pub(super) async fn estimate(ctx: &Ctx, params: Value) -> Result<Value> {
    let id = params["partner"].as_str().ok_or_else(bad)?;
    let scope = &params["scope"];
    let cfg = ctx.settings().get();
    let cap = cfg["partners"][id]["sync"]["disk_limit_gb"]
        .as_u64()
        .ok_or_else(denied)?
        .checked_mul(1_000_000_000)
        .ok_or_else(bad)?;
    let home = ok(ctx.ask("library", "home", json!({})).await)?;
    let path = PathBuf::from(home["path"].as_str().ok_or_else(bad)?);
    let mut remote = vec![];
    let mut total = None;
    loop {
        let page = partner::request(
            ctx,
            id,
            "catalog",
            json!({"scope":scope,"offset":remote.len(),"limit":100}),
        )
        .await?;
        if append(&mut remote, parse(page)?, &mut total, 100)? {
            break;
        }
    }
    let mut local = vec![];
    let mut total = None;
    loop {
        let page = ok(ctx
            .ask(
                "library",
                "songs",
                json!({"offset":local.len(),"limit":1000}),
            )
            .await)?;
        if append(&mut local, parse(page)?, &mut total, 1000)? {
            break;
        }
    }
    let mut candidates: HashMap<u64, Vec<String>> = HashMap::new();
    for row in local {
        if let Some(size) = row.size {
            candidates.entry(size).or_default().push(row.id);
        }
    }
    let mut hashes = HashSet::new();
    let mut bytes = 0u64;
    let mut songs = 0usize;
    for row in remote.iter().filter(|r| eligible(r)) {
        let size = row.size.ok_or_else(bad)?;
        if let Some(ids) = candidates.remove(&size) {
            for song in ids {
                let digest = stream(ctx, json!({"id":song,"sha256":true})).await?;
                hashes.insert(hash(digest)?);
            }
        }
        let digest = partner::request(
            ctx,
            id,
            "fetch_file",
            json!({"song_id":row.id,"sha256":true}),
        )
        .await?;
        if hashes.insert(hash(digest)?) {
            bytes = bytes.checked_add(size).ok_or_else(bad)?;
            songs += 1;
        }
    }
    let free = tokio::task::spawn_blocking(move || fs2::available_space(path))
        .await
        .map_err(|_| failed())?
        .map_err(|_| failed())?;
    Ok(json!({"songs":songs,"bytes":bytes,"free_bytes":free,"fits":bytes<=free && bytes<=cap}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_private_and_request_only_and_rejects_stalled_pages() {
        let mut rows = vec![];
        let mut total = None;
        let page=parse(json!({"total":4,"songs":[{"id":"a","visibility":"public","size":5},{"id":"b","access":"request"},{"id":"c","visibility":"private","size":5}]})).unwrap();
        assert!(!append(&mut rows, page, &mut total, 100).unwrap());
        assert_eq!(rows.iter().filter(|r| eligible(r)).count(), 1);
        assert!(
            append(
                &mut rows,
                Page {
                    total: 4,
                    songs: vec![]
                },
                &mut total,
                100
            )
            .is_err()
        );
        assert!(hash(json!("bad")).is_err());
    }
}
