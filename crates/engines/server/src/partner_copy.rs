//! The library checks effective visibility again on every chunk and hash request.
use super::*;
use sha2::{Digest, Sha256};

pub(super) async fn serve(ctx: &Ctx, id: &str, method: &str, p: Value) -> Result<Value> {
    match method {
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
            ok(ctx
                .ask(
                    "library",
                    "partner_catalog",
                    json!({"offset":offset,"limit":limit}),
                )
                .await)
        }
        "fetch_file" => {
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
            let song = ok(ctx
                .ask("library", "partner_song", json!({"id":song_id}))
                .await)?;
            let mut reply = stream_song(
                song,
                json!({"offset":offset,"sha256":p["sha256"]==true}),
                limit,
            )
            .await?;
            if let Some(data) = reply["data"].as_str() {
                let bytes = STANDARD.decode(data).map_err(|_| failed())?;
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
        assert!(serve(&ctx, "peer", "fetch_file", args).await.is_err());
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
