//! Resolve the authenticated viewer through Remote. Never let a profile name replace it.
use super::*;

fn denied() -> ApiError {
    ApiError::new(
        ErrorCode::Denied,
        "This playlist is not shared with your profile.",
    )
}
pub(super) async fn use_shared(ctx: &Ctx, req: &Request) -> Result<Value> {
    // Only the scoped DJ dispatch can enter here with get.
    if req.method != "get" && !matches!(req.origin, Origin::LocalUi) {
        return Err(denied());
    }
    let p = &req.params;
    let copy = req.method == "copy";
    let owner = p[if copy { "from_profile" } else { "as_profile" }]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(bad)?;
    let key = p["id"].as_str().ok_or_else(bad)?;
    let items = ask(ctx, "remote", "share_items", json!({"from_profile":owner})).await?;
    let item = items
        .as_array()
        .and_then(|a| {
            a.iter().find(|v| {
                v["id"] == key
                    && v["owner"] == owner
                    && v["can_copy"] == true
                    && matches!(v["kind"].as_str(), Some("playlist" | "crate"))
            })
        })
        .ok_or_else(denied)?;
    let (device, id) = key.split_once(':').ok_or_else(bad)?;
    if item["device"] != device || id.is_empty() {
        return Err(denied());
    }
    let mut songs = Vec::new();
    let mut offset = 0;
    let mut previous = None;
    loop {
        let page = ask(
            ctx,
            "server",
            "device_playlists",
            json!({"device":device,"id":id,"from_profile":owner,"offset":offset,"limit":200}),
        )
        .await?;
        let total = page["total"]
            .as_u64()
            .filter(|n| *n <= 100000)
            .ok_or_else(failed)?;
        let stamp = (
            total,
            page["source"].clone(),
            page["revision"].clone(),
            page["snapshot_revision"].clone(),
        );
        if page["device"] != device
            || page["id"] != id
            || previous.as_ref().is_some_and(|s| *s != stamp)
        {
            return Err(denied());
        }
        previous = Some(stamp);
        let rows = page["song_ids"].as_array().ok_or_else(failed)?;
        offset += rows.len() as u64;
        if offset > total || rows.len() > 200 || (rows.is_empty() && offset < total) {
            return Err(failed());
        }
        for row in rows {
            if row.is_null() {
                continue;
            }
            let song = row
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 512 && !s.starts_with("server:"))
                .ok_or_else(failed)?;
            songs.push(match page["source"].as_str() {
                Some(source) => format!("server:{source}:{song}"),
                None => song.to_owned(),
            });
        }
        if offset == total {
            break;
        }
    }
    if songs.is_empty() {
        return Err(ApiError::new(
            ErrorCode::NotFound,
            "No songs from this list are available on the server yet.",
        ));
    }
    if req.method == "get" {
        return Ok(json!({"playlist":item, "song_ids":songs}));
    }
    if copy {
        return crates::copy_shared(
            ctx,
            name(parse(item["name"].clone())?)?,
            item["kind"] == "crate",
            songs,
        );
    }
    ask(
        ctx,
        "player",
        "set_queue",
        json!({"ids":songs,"start":0,"shuffle":p["shuffle"]==true,"repeat":"off"}),
    )
    .await?;
    ask(ctx, "player", "play", json!({"queue_index":0})).await?;
    Ok(json!(Members { song_ids: songs }))
}
