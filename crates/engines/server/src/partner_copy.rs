//! The library checks effective visibility again on every chunk and hash request.
use super::*;
use sha2::{Digest, Sha256};

pub(super) async fn serve(ctx: &Ctx, id: &str, method: &str, p: Value) -> Result<Value> {
    match method {
        "folder_list" | "folder_get" => {
            let mut req = json!({"folder_peer":id});
            if method == "folder_get" {
                let folder = p["folder"]
                    .as_str()
                    .filter(|s| partner_plan::folder_id(s))
                    .ok_or_else(bad)?;
                let offset = p["offset"]
                    .as_u64()
                    .filter(|n| *n <= 500_000)
                    .ok_or_else(bad)?;
                req["folder"] = json!(folder);
                req["offset"] = json!(offset);
            }
            ok(ctx.ask("library", "partner_summary", req).await)
        }
        "song_meta" if p["summary"] == true => partner_screen::summary(ctx, id).await,
        "song_meta" => {
            let song = p["id"].as_str().ok_or_else(bad)?;
            let meta = ok(ctx
                .ask("library", "partner_summary", json!({"id":song}))
                .await)?;
            if meta["visibility"] != "public" {
                partner_screen::grant(ctx, id, song, 0)?;
            }
            let raw = ok(ctx.ask("library", "song", json!({"id":song})).await)?;
            let ext = Path::new(raw["path"].as_str().ok_or_else(bad)?)
                .extension()
                .and_then(|s| s.to_str())
                .ok_or_else(bad)?
                .to_ascii_lowercase();
            Ok(
                json!({"title":meta["title"],"size":meta["size"],"ext":ext,"public":meta["visibility"]=="public"}),
            )
        }
        "playlist_get" if p["playlist"].is_string() => {
            let row = ok(ctx
                .ask(
                    "playlists",
                    "get",
                    json!({"id":p["playlist"],"partner_public":true}),
                )
                .await)?;
            ok(ctx
                .ask("library", "partner_summary", json!({"ids":row["song_ids"]}))
                .await)
        }
        "access_request" => partner_screen::incoming(ctx, id, &p).await,
        "catalog" => {
            if p.get("scope").is_some_and(|s| *s != json!({"all":true})) {
                return Err(ApiError::new(
                    ErrorCode::NotImplemented,
                    "This server only supports the complete partner catalog.",
                ));
            }
            let offset = p
                .get("offset")
                .map(|v| v.as_u64().ok_or_else(bad))
                .transpose()?
                .unwrap_or(0);
            let limit = p
                .get("limit")
                .map(|v| v.as_u64().filter(|n| (1..=100).contains(n)).ok_or_else(bad))
                .transpose()?
                .unwrap_or(100);
            let mut page = ok(ctx
                .ask(
                    "library",
                    "partner_catalog",
                    json!({"offset":offset,"limit":limit,"query":p["query"]}),
                )
                .await)?;
            if p["want_cues"] == true && limit <= 25 {
                let settings = ctx.settings().get();
                let peer = &settings["partners"][id];
                if peer["sharing"] == "on" && peer["share"]["analysis"] == true {
                    let songs = page["songs"].as_array().ok_or_else(bad)?;
                    let ids = songs
                        .iter()
                        .filter_map(|r| r["id"].as_str())
                        .collect::<Vec<_>>();
                    let unlisted = ids
                        .iter()
                        .filter(|song| partner_screen::grant(ctx, id, song, 0).is_ok())
                        .collect::<Vec<_>>();
                    let request = json!({
                      "scope":"partner","analysis":true,"ids":ids,
                      "unlisted":unlisted,"tuning":offset==0
                    });
                    if let Outcome::Ok(bundle) = ctx.ask("library", "cue_share", request).await {
                        page["cue_bundle"] = bundle;
                    }
                }
            }
            Ok(page)
        }
        "fetch_file" | "public_piece" => {
            let song_id = p["song_id"].as_str().ok_or_else(bad)?;
            let offset = p
                .get("offset")
                .map(|v| v.as_u64().ok_or_else(bad))
                .transpose()?
                .unwrap_or(0);
            let limit = p
                .get("limit")
                .map(|v| {
                    v.as_u64()
                        .filter(|n| (1..=262144).contains(n))
                        .ok_or_else(bad)
                })
                .transpose()?
                .unwrap_or(262144);
            let (song, once) = match ctx
                .ask("library", "partner_song", json!({"id":song_id}))
                .await
            {
                Outcome::Ok(v) => (v, false),
                Outcome::Error(e) if method == "fetch_file" && e.code == ErrorCode::NotFound => {
                    let once = partner_screen::grant(ctx, id, song_id, offset)?;
                    let song = ok(ctx.ask("library", "song", json!({"id":song_id})).await)?;
                    (song, once)
                }
                Outcome::Error(e) => return Err(e),
            };
            let mut reply = stream_song(
                song,
                json!({"offset":offset,"sha256":p["sha256"]==true}),
                limit,
            )
            .await?;
            if let Some(data) = reply["data"].as_str() {
                let bytes = STANDARD.decode(data).map_err(|_| failed())?;
                if once {
                    partner_screen::consumed(
                        ctx,
                        id,
                        song_id,
                        offset + bytes.len() as u64,
                        reply["length"].as_u64().ok_or_else(bad)?,
                    )?;
                }
                reply["sha256"] = json!(format!("{:x}", Sha256::digest(bytes)));
            }
            Ok(reply)
        }
        "playlist_list" | "playlist_get" => super::partner_send::serve(ctx, id, p).await,
        _ => Err(denied()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cue_sharing_only_uses_verified_grants_and_explicit_opt_in() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), tmp.path().into());
        fake.replies.lock().unwrap().insert(
            "library.partner_catalog".into(),
            Outcome::Ok(json!({"songs":[{"id":"denied"},{"id":"ok"}]})),
        );
        fake.replies
            .lock()
            .unwrap()
            .insert("library.cue_share".into(), Outcome::Ok(json!({"sets":[]})));
        let input = json!({"want_cues":true,"limit":25,"unlisted":["denied"]});
        assert!(
            serve(&ctx, "peer", "catalog", input.clone())
                .await
                .unwrap()
                .get("cue_bundle")
                .is_none()
        );
        ctx.settings().set(json!({"partners":{"peer":{"sharing":"on","share":{"analysis":true}}},"partner_grants":{"peer":{"ok":"always"}}})).unwrap();
        assert!(serve(&ctx, "peer", "catalog", input).await.unwrap()["cue_bundle"].is_object());
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.last().unwrap().params["unlisted"], json!(["ok"]));
    }
    #[tokio::test]
    async fn ranges_are_bounded_hashed_and_reauthorized() {
        let temp = tempfile::tempdir().unwrap();
        let tone = amp_pcm::tone();
        let bytes = std::fs::read(tone.path()).unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), temp.path().into());
        fake.replies.lock().unwrap().insert(
            "library.partner_song".into(),
            Outcome::Ok(json!({"path":tone.path()})),
        );
        let args = json!({"song_id":"tone","offset":7,"limit":31});
        let reply = serve(&ctx, "peer", "fetch_file", args.clone())
            .await
            .unwrap();
        assert_eq!(reply["length"], bytes.len());
        assert_eq!(reply["offset"], 7);
        assert_eq!(reply["data"], STANDARD.encode(&bytes[7..38]));
        assert_eq!(
            reply["sha256"],
            format!("{:x}", Sha256::digest(&bytes[7..38]))
        );
        assert!(reply.get("path").is_none());
        assert_eq!(
            serve(
                &ctx,
                "peer",
                "fetch_file",
                json!({"song_id":"tone","sha256":true})
            )
            .await
            .unwrap(),
            format!("{:x}", Sha256::digest(&bytes))
        );
        for p in [
            json!({"song_id":"tone","limit":262145}),
            json!({"song_id":"tone","offset":bytes.len()+1}),
        ] {
            assert!(serve(&ctx, "peer", "fetch_file", p).await.is_err());
        }
        fake.replies
            .lock()
            .unwrap()
            .insert("library.partner_song".into(), Outcome::Error(denied()));
        assert!(
            serve(&ctx, "peer", "fetch_file", args.clone())
                .await
                .is_err()
        );
        // Even an explicit one-time grant must never be spent on a background helper.
        fake.replies.lock().unwrap().insert(
            "library.partner_song".into(),
            Outcome::error(ErrorCode::NotFound, "Not public"),
        );
        fake.replies.lock().unwrap().insert(
            "library.song".into(),
            Outcome::Ok(json!({"path":tone.path()})),
        );
        ctx.settings()
            .set(json!({"partner_grants":{"peer":{"tone":{"offset":7}}}}))
            .unwrap();
        assert!(serve(&ctx, "peer", "public_piece", args).await.is_err());
        assert_eq!(
            ctx.settings().get()["partner_grants"]["peer"]["tone"]["offset"],
            7
        );
        assert!(
            serve(
                &ctx,
                "peer",
                "catalog",
                json!({"scope":{"playlists":["one"]}})
            )
            .await
            .is_err()
        );
    }
}
