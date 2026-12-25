//! Public partner projections. Keep local paths and private metadata out of all replies.
use super::*;
use std::collections::BTreeSet;

pub(super) fn validate_sync(sync: &Value) -> Result<()> {
    let config: SyncSettings = parse(sync.clone())?;
    fn valid_time(s: &str) -> bool {
        let Some((h, m)) = s.split_once(':') else {
            return false;
        };
        h.len() == 2
            && m.len() == 2
            && h.parse::<u8>().is_ok_and(|h| h < 24)
            && m.parse::<u8>().is_ok_and(|m| m < 60)
    }
    if !matches!(config.mode.as_str(), "all" | "off" | "playlists")
        || !(1..=60).contains(&config.every_days)
        || !(1..=100000).contains(&config.disk_limit_gb)
        || config.max_mbps == Some(0)
        || !valid_time(&config.window.start)
        || !valid_time(&config.window.end)
        || config.playlists.len() > 500
        || config.folders.len() > 500
        || config.folders.iter().any(|s| !partner_plan::folder_id(s))
    {
        return Err(bad());
    }
    Ok(())
}

pub(super) async fn view(ctx: &Ctx, id: &str, seen: u64) -> Result<Value> {
    let mut row = ctx.settings().get()["partners"][id].clone();
    let certificate = row["certificate"].as_str().ok_or_else(denied)?;
    let fp = transport::fingerprint(certificate)?;
    let fields = row.as_object_mut().ok_or_else(denied)?;
    for key in ["certificate", "local_id", "outbox"] {
        fields.remove(key);
    }
    let status = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        partner::request(ctx, id, "song_meta", json!({"summary":true})),
    )
    .await;
    let online = matches!(status, Ok(Ok(_)));
    let payload = status.ok().and_then(Result::ok).unwrap_or_default();
    let last = if online { now() } else { seen };
    row["online"] = json!(online);
    row["share"] = json!({"analysis":row["share"]["analysis"]==true,"learn_from":row["share"]["learn_from"]==true});
    row["receive_playlists"] = json!(row["receive_playlists"] == true);
    row["mode"] = json!(if row["tailscale"].is_string() {
        "tailscale"
    } else {
        "direct"
    });
    row["last_seen"] = json!(last * 1000);
    row["fingerprint"] = json!(&fp[..12]);
    row["revoked"] = json!(false);
    row["version"] = json!(payload["version"].as_str().unwrap_or_default());
    row["public_songs"] = json!(payload["public_songs"].as_u64().unwrap_or_default());
    row["public_bytes"] = json!(payload["public_bytes"].as_u64().unwrap_or_default());
    row["limits"] = json!({"max_mbps":payload["limits"]["max_mbps"],"disk_limit_gb":payload["limits"]["disk_limit_gb"],"window":payload["limits"]["window"]});
    ctx.announce(
        "server.partner_status",
        json!({"id":id,"online":online,"last_seen":last*1000}),
    );
    Ok(row)
}

pub(super) async fn summary(ctx: &Ctx, id: &str) -> Result<Value> {
    let cfg = ctx.settings().get();
    let sync = &cfg["partners"][id]["sync"];
    let mut reply = ok(ctx.ask("library", "partner_summary", json!({})).await)?;
    reply["limits"] = json!({"max_mbps":sync["max_mbps"],"disk_limit_gb":sync["disk_limit_gb"],"window":sync["window"]});
    reply["version"] = json!(env!("CARGO_PKG_VERSION"));
    Ok(reply)
}
pub(super) async fn playlists(ctx: &Ctx) -> Result<Value> {
    let lists = match ctx
        .ask("playlists", "list", json!({"partner_public":true}))
        .await
    {
        Outcome::Ok(v) => v,
        Outcome::Error(e) if e.code == ErrorCode::NotInstalled => return Ok(json!([])),
        Outcome::Error(e) => return Err(e),
    };
    let mut out = vec![];
    for row in lists.as_array().ok_or_else(bad)? {
        let detail = ok(ctx
            .ask(
                "playlists",
                "get",
                json!({"partner_public":true,"id":row["id"]}),
            )
            .await)?;
        let stats = ok(ctx
            .ask(
                "library",
                "partner_summary",
                json!({"ids":detail["song_ids"]}),
            )
            .await)?;
        let kind = if row["smart"] == true {
            "smart"
        } else if row["kind"] == "crate" {
            "crate"
        } else {
            "playlist"
        };
        out.push(json!({"id":row["id"],"name":row["name"],"kind":kind,"songs":stats["songs"],"bytes":stats["bytes"]}));
    }
    Ok(json!(out))
}

pub(super) async fn incoming(ctx: &Ctx, id: &str, p: &Value) -> Result<Value> {
    let songs = p["songs"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 100)
        .ok_or_else(bad)?;
    let mut items = vec![];
    let mut ids = BTreeSet::new();
    for song in songs {
        if !ids.insert(song.as_str().ok_or_else(bad)?) {
            return Err(bad());
        }
        let value = ok(ctx
            .ask("library", "partner_summary", json!({"id":song}))
            .await)?;
        if value["visibility"] != "unlisted" {
            return Err(denied());
        }
        items.push(json!({"id":value["id"],"title":value["title"],"artist":value["artist"]}));
    }
    let mut cfg = ctx.settings().get();
    let name = cfg["partners"][id]["name"].clone();
    let requests = &mut cfg["partner_access"];
    if let Some(rows) = requests.as_object() {
        if let Some(existing) = rows.values().find(|r| {
            r["partner"] == id && r["songs"].as_array() == Some(&items) && r["answer"].is_null()
        }) {
            return Ok(json!({"request":existing["request"]}));
        }
        if rows.len() >= 512 {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Review pending requests before asking again.",
            ));
        }
    }
    let request = format!("{:032x}", rand::random::<u128>());
    requests[&request] =
        json!({"request":request,"partner":id,"partner_name":name,"songs":items,"at":now()*1000});
    ctx.settings().set(cfg)?;
    let event = json!({"request":request});
    ctx.announce("server.access_request", &event);
    ctx.announce("server.access", &event);
    Ok(event)
}

pub(super) fn grant(ctx: &Ctx, id: &str, song: &str, offset: u64) -> Result<bool> {
    let cfg = ctx.settings().get();
    let access = &cfg["partner_grants"][id][song];
    if access == "always" {
        return Ok(false);
    }
    if access["offset"] == offset {
        return Ok(true);
    }
    Err(denied())
}
pub(super) fn consumed(ctx: &Ctx, id: &str, song: &str, offset: u64, total: u64) -> Result<()> {
    let mut cfg = ctx.settings().get();
    let item = &mut cfg["partner_grants"][id][song];
    *item = if offset == total {
        Value::Null
    } else {
        json!({"offset":offset})
    };
    ctx.settings().set(cfg)
}

pub(super) async fn local(ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
    let mut cfg = ctx.settings().get();
    match m {
        "access_requests" => {
            let requests = cfg["partner_access"]
                .as_object()
                .into_iter()
                .flat_map(|o| o.values())
                .filter(|r| r["answer"].is_null())
                .collect::<Vec<_>>();
            Ok(json!(requests))
        }
        "access_answer" => {
            let key = p["request"].as_str().ok_or_else(bad)?;
            let req = cfg["partner_access"][key].clone();
            let partner = req["partner"].as_str().ok_or_else(bad)?;
            if cfg["partners"][partner]["sharing"] != "on" || !req["answer"].is_null() {
                return Err(denied());
            }
            let allow = match p["allow"].as_str() {
                Some("always") => json!("always"),
                Some("once") => json!({"offset":0}),
                Some("no") => Value::Null,
                _ => return Err(bad()),
            };
            for item in req["songs"].as_array().ok_or_else(bad)? {
                let song = item["id"].as_str().ok_or_else(bad)?;
                cfg["partner_grants"][partner][song] = allow.clone();
            }
            cfg["partner_access"]
                .as_object_mut()
                .ok_or_else(bad)?
                .remove(key);
            ctx.settings().set(cfg)?;
            ctx.announce("server.access", json!({"request":key}));
            Ok(json!({}))
        }
        "access_ask" => {
            partner::request(
                ctx,
                p["id"].as_str().ok_or_else(bad)?,
                "access_request",
                json!({"songs":p["songs"]}),
            )
            .await
        }
        "partner_catalog" => catalog(ctx, p).await,
        _ => Err(denied()),
    }
}

async fn catalog(ctx: &Ctx, p: Value) -> Result<Value> {
    let id = p["id"].as_str().ok_or_else(bad)?;
    let limit = p["limit"]
        .as_u64()
        .filter(|v| (1..=1000).contains(v))
        .ok_or_else(bad)? as usize;
    let offset = p["offset"].as_u64().ok_or_else(bad)?;
    let query = p["query"].as_str().unwrap_or_default();
    if query.len() > 512 {
        return Err(bad());
    }
    let want_cues = ctx.settings().get()["partners"][id]["share"]["learn_from"] == true;
    let mut songs = vec![];
    let mut seq = None;
    loop {
        let count = (limit - songs.len()).min(25);
        let start = offset.checked_add(songs.len() as u64).ok_or_else(bad)?;
        let page = partner::request(
            ctx,
            id,
            "catalog",
            json!({"offset":start,"limit":count,"query":query,"want_cues":want_cues}),
        )
        .await?;
        let revision = page["seq"].as_u64().ok_or_else(bad)?;
        if revision != *seq.get_or_insert(revision) {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "The partner catalog changed. Refresh this list.",
            ));
        }
        let total = page["total"].as_u64().ok_or_else(bad)?;
        let rows = page["songs"]
            .as_array()
            .filter(|v| v.len() <= count)
            .ok_or_else(bad)?;
        if rows.is_empty() && start < total {
            return Err(bad());
        }
        if want_cues && let Some(bundle) = page.get("cue_bundle") {
            let cfg = ctx.settings().get();
            let peer = &cfg["partners"][id];
            if peer["sharing"] == "on" && peer["share"]["learn_from"] == true {
                let mut args = json!({"source":format!("partner:{id}"),"name":peer["name"],"learn_from":true,"sets":bundle["sets"]});
                if start == 0 {
                    args["tuning"] = bundle["tuning"].clone();
                }
                let _ = ctx.ask("library", "cue_receive", args).await;
            }
        }
        let matches = ok(ctx
            .ask("library", "partner_summary", json!({"compare":rows}))
            .await)?;
        for (i, row) in rows.iter().enumerate() {
            let mut song = row.as_object().ok_or_else(bad)?.clone();
            for k in ["path", "audio_id", "audio_hash"] {
                song.remove(k);
            }
            song.insert("have".to_owned(), matches[i].clone());
            songs.push(song);
        }
        if songs.len() == limit || start.saturating_add(rows.len() as u64) >= total {
            return Ok(json!({"songs":songs,"total":total,"seq":revision}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn requests_are_scoped_and_once_consumes_one_complete_transfer() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), tmp.path().into());
        ctx.settings()
            .set(json!({"partners":{"peer":{"name":"Friend","sharing":"on"}}}))
            .unwrap();
        fake.replies.lock().unwrap().insert("library.partner_summary".into(),Outcome::Ok(json!({"id":"t","visibility":"unlisted","title":"Tone","artist":"Demo","path":"not shared"})));
        let params = json!({"songs":["t"]});
        let req = incoming(&ctx, "peer", &params).await.unwrap();
        assert_eq!(req, incoming(&ctx, "peer", &params).await.unwrap());
        let list = local(&ctx, "access_requests", json!({})).await.unwrap();
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert!(list[0]["songs"][0].get("path").is_none());
        assert!(grant(&ctx, "peer", "t", 0).is_err());
        local(
            &ctx,
            "access_answer",
            json!({"request":req["request"],"allow":"once"}),
        )
        .await
        .unwrap();
        assert!(grant(&ctx, "other", "t", 0).is_err());
        assert!(grant(&ctx, "peer", "t", 0).unwrap());
        consumed(&ctx, "peer", "t", 50, 100).unwrap();
        assert!(grant(&ctx, "peer", "t", 0).is_err());
        assert!(grant(&ctx, "peer", "t", 50).unwrap());
        consumed(&ctx, "peer", "t", 100, 100).unwrap();
        assert!(grant(&ctx, "peer", "t", 0).is_err());
        assert_eq!(
            local(&ctx, "access_requests", json!({})).await.unwrap(),
            json!([])
        );
        fake.replies.lock().unwrap().insert(
            "library.partner_summary".into(),
            Outcome::Ok(json!({"id":"t","visibility":"private"})),
        );
        assert!(incoming(&ctx, "peer", &params).await.is_err());
    }
}
