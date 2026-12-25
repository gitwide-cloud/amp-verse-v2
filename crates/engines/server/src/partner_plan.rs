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

pub(super) fn folder_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn folders(p: Value) -> Result<Value> {
    let mut groups: Vec<PartnerFolder> = parse(p)?;
    let mut seen = HashSet::new();
    for group in &mut groups {
        if !folder_id(&group.id) || !seen.insert(group.id.clone()) || group.songs == 0 {
            return Err(bad());
        }
        group.name = format!("Music folder {}", &group.id[..6]);
    }
    Ok(json!(groups))
}

#[derive(Default)]
struct FolderPage {
    offset: usize,
    snapshot: Option<(u64, usize)>,
}
impl FolderPage {
    fn append(
        &mut self,
        page: Value,
        selected: &mut std::collections::BTreeSet<String>,
    ) -> Result<bool> {
        let total = page["total"]
            .as_u64()
            .filter(|n| *n <= 500_000)
            .ok_or_else(bad)? as usize;
        let seq = page["seq"].as_u64().ok_or_else(bad)?;
        let ids: Vec<String> = parse(page["ids"].clone())?;
        if *self.snapshot.get_or_insert((seq, total)) != (seq, total)
            || ids.len() > 1000
            || self.offset + ids.len() > total
            || (ids.is_empty() && self.offset < total)
            || ids.iter().any(|id| id.is_empty() || id.len() > 512)
        {
            return Err(bad());
        }
        self.offset += ids.len();
        selected.extend(ids);
        if selected.len() > 500_000 {
            return Err(bad());
        }
        Ok(self.offset == total)
    }
}
pub(super) fn selection(params: &Value) -> Result<(&str, Value)> {
    let id = params
        .get("from")
        .unwrap_or(&params["partner"])
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(bad)?;
    let mut scope = params.get("scope").cloned().unwrap_or_else(|| json!({}));
    if !scope.is_object() {
        return Err(bad());
    }
    for key in ["songs", "playlists", "folders"] {
        if let Some(values) = params.get(key) {
            scope[key] = values.clone();
        }
        if let Some(v) = scope.get(key) {
            let entries = v.as_array().filter(|a| a.len() <= 500).ok_or_else(bad)?;
            if entries
                .iter()
                .any(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 512))
            {
                return Err(bad());
            }
        }
    }
    let object = scope.as_object().ok_or_else(bad)?;
    if object.is_empty() {
        if params.get("scope").is_some() {
            return Err(bad());
        }
        scope = json!({"all":true});
    } else if scope != json!({"all":true})
        && (object
            .keys()
            .any(|k| !matches!(k.as_str(), "songs" | "playlists" | "folders"))
            || object
                .values()
                .all(|v| v.as_array().is_none_or(Vec::is_empty)))
    {
        return Err(bad());
    }
    if scope["folders"]
        .as_array()
        .is_some_and(|v| v.iter().any(|s| !s.as_str().is_some_and(folder_id)))
    {
        return Err(bad());
    }
    Ok((id, scope))
}
async fn selected(ctx: &Ctx, id: &str, scope: &Value) -> Result<(Vec<Row>, usize, usize)> {
    let mut remote = vec![];
    let mut same = 0;
    let mut other = 0;
    if scope["all"] == true {
        let mut total = None;
        loop {
            let mut page = partner::request(
                ctx,
                id,
                "catalog",
                json!({"scope":scope,"offset":remote.len(),"limit":25}),
            )
            .await?;
            let flags = ok(ctx
                .ask(
                    "library",
                    "partner_summary",
                    json!({"compare":page["songs"]}),
                )
                .await)?;
            let rows = page["songs"].as_array_mut().ok_or_else(bad)?;
            for (i, row) in rows.iter_mut().enumerate() {
                if flags[i] == "same" && row["visibility"] == "public" {
                    row["access"] = json!("same");
                    same += 1;
                }
                if flags[i] == "other_version" {
                    other += 1;
                }
            }
            if append(&mut remote, parse(page)?, &mut total, 25)? {
                break;
            }
        }
    } else {
        let mut ids = std::collections::BTreeSet::new();
        for folder in scope["folders"].as_array().into_iter().flatten() {
            let mut page = FolderPage::default();
            loop {
                let response = partner::request(
                    ctx,
                    id,
                    "folder_get",
                    json!({"folder":folder,"offset":page.offset}),
                )
                .await?;
                if page.append(response, &mut ids)? {
                    break;
                }
            }
        }
        for list in scope["playlists"].as_array().into_iter().flatten() {
            let response =
                partner::request(ctx, id, "playlist_get", json!({"playlist":list})).await?;
            ids.extend(parse::<Vec<String>>(response["ids"].clone())?);
        }
        for song in scope["songs"].as_array().into_iter().flatten() {
            ids.insert(parse(song.clone())?);
        }
        for song in ids {
            let meta = partner::request(ctx, id, "song_meta", json!({"id":song})).await?;
            remote.push(Row {
                id: song,
                size: meta["size"].as_u64(),
                visibility: Some("public".into()),
                access: None,
            });
        }
    }
    Ok((remote, same, other))
}
pub(super) async fn estimate(ctx: &Ctx, params: Value) -> Result<Value> {
    Ok(json!(plan(ctx, params).await?.0))
}
pub(super) async fn plan(
    ctx: &Ctx,
    params: Value,
) -> Result<(CopyEstimate, Vec<(String, String, u64)>)> {
    let (id, scope) = selection(&params)?;
    let cfg = ctx.settings().get();
    let cap = cfg["partners"][id]["sync"]["disk_limit_gb"]
        .as_u64()
        .ok_or_else(denied)?
        .checked_mul(1_000_000_000)
        .ok_or_else(bad)?
        .saturating_sub(music_upload::partner_bytes(ctx, id)?);
    let path = ctx.data_dir();
    let (remote, mut already_have, other_version) = selected(ctx, id, &scope).await?;
    let mut files = vec![];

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
        let hash = hash(digest)?;
        if hashes.insert(hash.clone()) {
            files.push((row.id.clone(), hash, size));
            bytes = bytes.checked_add(size).ok_or_else(bad)?;
            songs += 1;
        } else {
            already_have += 1;
        }
    }
    let free = tokio::task::spawn_blocking(move || fs2::available_space(path))
        .await
        .map_err(|_| failed())?
        .map_err(|_| failed())?;
    Ok((
        CopyEstimate {
            songs,
            bytes,
            already_have,
            other_version,
            free_bytes: free,
            fits: bytes <= free && bytes <= cap,
        },
        files,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_and_new_filters_never_widen_an_empty_selection() {
        for params in [
            json!({"partner":"p","scope":{"playlists":["one"]}}),
            json!({"from":"p","playlists":["one"]}),
        ] {
            assert_eq!(
                selection(&params).unwrap(),
                ("p", json!({"playlists":["one"]}))
            );
        }
        for params in [
            json!({"from":"p","songs":[]}),
            json!({"partner":"p","scope":{}}),
            json!({"from":"p","folders":["anything"]}),
        ] {
            assert!(selection(&params).is_err());
        }
    }
    #[test]
    fn partner_folder_pages_are_stable_bounded_and_deduplicated() {
        let folder = "abc123abc123abc123abc123abc123ab";
        let remote =
            json!({"id":folder,"name":"sensitive","path":"sensitive","songs":5,"bytes":42});
        let safe = folders(json!([remote])).unwrap();
        assert!(!safe.to_string().contains("sensitive"));
        assert!(folders(json!([remote, remote])).is_err());
        assert!(selection(&json!({"from":"p","folders":[folder],"songs":["one"]})).is_ok());
        let mut ids = std::collections::BTreeSet::from(["one".to_string()]);
        let mut page = FolderPage::default();
        assert!(
            !page
                .append(json!({"seq":42,"total":2,"ids":["one"]}), &mut ids)
                .unwrap()
        );
        for invalid in [
            json!({"seq":42,"total":2,"ids":[]}),
            json!({"seq":43,"total":2,"ids":["two"]}),
            json!({"seq":42,"total":1,"ids":["two"]}),
        ] {
            assert!(page.append(invalid, &mut ids).is_err());
        }
        assert!(
            page.append(json!({"seq":42,"total":2,"ids":["two"]}), &mut ids)
                .unwrap()
        );
        assert_eq!(ids.len(), 2);
    }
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
