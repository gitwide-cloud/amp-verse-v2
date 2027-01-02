//! Resolve the authenticated viewer through ICQ. Never let a profile name replace it.
use super::*;

fn denied() -> ApiError {
    ApiError::new(
        ErrorCode::Denied,
        "This playlist is not shared with your profile.",
    )
}
pub(super) async fn use_shared(ctx: &Ctx, req: &Request) -> Result<Value> {
    // Shared reads also support the scoped DJ dispatch. Only the local UI can edit.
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
    let items = ask(ctx, "icq", "share_items", json!({"from_profile":owner})).await?;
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
    let edit = p["profile_edit"] == true
        && matches!(req.origin, Origin::LocalUi)
        && matches!(
            req.method.as_str(),
            "get" | "rename" | "remove" | "move" | "add" | "replace_song"
        );
    let mut edit_revision = Value::Null;
    let mut title = Value::Null;
    let mut songs = Vec::new();
    let mut slots = Vec::new();
    let mut offset = 0;
    // Shared stations are listed as playlists. Older servers identify them only on the page.
    let mut station = item["smart"] == true;
    let mut previous = None;
    loop {
        let mut query = json!({"device":device,"id":id,"from_profile":owner,"offset":offset,"limit":200,"mirrored":item["mirrored"]==true,"mirror_version":item["mirror_version"]});
        if copy {
            query["copy_slots"] = json!(true);
        }
        if edit {
            query["profile_edit"] = json!({"action":req.method,"name":p["name"],"revision":p["revision"],"index":p["index"],"from":p["from"],"to":p["to"],"ids":p["ids"]});
        }
        if edit && req.method == "replace_song" {
            // Both editors use the same single-slot replacement contract.
            let replacement: ReplaceSong = parse(p.clone())?;
            query["profile_edit"]["index"] = json!(replacement.position);
            query["profile_edit"]["ids"] = json!([replacement.song_id]);
        }
        let page = ask(ctx, "server", "device_playlists", query).await?;
        if edit {
            if req.method != "get" {
                if page["saved"] != true {
                    return Err(failed());
                }
                return Ok(json!({"saved":true}));
            }
            if !page["edit_revision"].is_string()
                || (!edit_revision.is_null() && page["edit_revision"] != edit_revision)
            {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Update your server or reopen this playlist to edit it.",
                ));
            }
            title = page["name"].clone();
            edit_revision = page["edit_revision"].clone();
        }
        let total = page["total"]
            .as_u64()
            .filter(|n| *n <= 100000)
            .ok_or_else(failed)?;
        station |= page["kind"] == "smart" || page["smart"] == true;
        let stamp = (
            total,
            page["source"].clone(),
            page["revision"].clone(),
            page["kind"].clone(),
            page.get("slot_keys").is_some(),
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
        let keys = page
            .get("slot_keys")
            .map(|v| {
                v.as_array()
                    .filter(|a| a.len() == rows.len())
                    .ok_or_else(failed)
            })
            .transpose()?;
        // A legacy server may flatten an entirely unmapped list to zero.
        // Only an explicit slot projection can confirm that the list is empty.
        if copy && total == 0 && keys.is_none() {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "The server could not confirm the contents of this list. No copy was saved.",
            ));
        }
        for (index, row) in rows.iter().enumerate() {
            if copy {
                let position = slots.len();
                let key = match keys {
                    Some(keys) => keys[index]
                        .as_str()
                        .filter(|k| k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit()))
                        .ok_or_else(failed)?
                        .to_owned(),
                    None => data::song_registry::legacy_id(&format!("{device}:{id}:{position}")),
                };
                slots.push(json!({"key":format!("icq:{key}"),"label":format!("Unavailable track {}", position+1),"seconds":-1,"id":null}));
            }
            if row.is_null() {
                if edit {
                    songs.push(String::new());
                }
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
            if copy {
                slots.last_mut().ok_or_else(failed)?["id"] = json!(songs.last());
            }
        }
        if offset == total {
            break;
        }
    }
    if edit {
        return Ok(json!({"revision":edit_revision,"name":title,"song_ids":songs}));
    }
    if songs.is_empty() && !copy && req.method != "get" {
        return Err(ApiError::new(
            ErrorCode::NotFound,
            "No songs from this list are available on the server yet.",
        ));
    }
    if req.method == "get" {
        let mut playlist = item.clone();
        if station && playlist["kind"] == "playlist" {
            playlist["kind"] = json!("smart");
            playlist["smart"] = json!(true);
        }
        return Ok(json!({"playlist":playlist, "song_ids":songs}));
    }
    if copy {
        return crates::copy_shared(
            ctx,
            name(parse(item["name"].clone())?)?,
            item["kind"] == "crate",
            slots,
        );
    }
    ask(
        ctx,
        "player",
        "set_queue",
        mood_queue(json!({"ids":songs,"start":0,"smart":station,"shuffle":p["shuffle"]==true,"repeat":"off"}), &p["mood_skips"]),
    )
    .await?;
    ask(ctx, "player", "play", json!({"queue_index":0})).await?;
    Ok(json!(Members { song_ids: songs }))
}
