use super::*;

// Only the authenticated transport supplies device. The UI supplies IDs, never roles.
fn social_enabled(ctx: &Ctx) -> bool {
    ctx.settings()
        .get()
        .get("icq_enabled")
        .is_none_or(|v| v == true)
}

impl Server {
    pub(super) async fn icq_request(
        &mut self,
        ctx: &Ctx,
        device: &str,
        p: &Value,
        host: bool,
    ) -> Result<Value> {
        let op = p["op"].as_str().ok_or_else(bad)?;
        if !matches!(op, "page" | "recommend" | "m3u") {
            return handle(ctx, device, p, host).await;
        }
        if !social_enabled(ctx) {
            return Err(denied());
        }
        let input = &p["input"];
        let method = if op == "recommend" {
            "icq_recommend"
        } else {
            "icq_page"
        };
        let page=ok(ctx.ask("remote","profile_dispatch",json!({"method":method,"device":device,"params":{"id":input["id"],"owner":input["owner"],"on":input["on"]}})).await)?;
        if op != "m3u" {
            return Ok(page);
        }
        let key = input["id"].as_str().ok_or_else(bad)?;
        if !page["lists"]
            .as_array()
            .is_some_and(|items| items.iter().any(|i| i["id"] == key))
        {
            return Err(denied());
        }
        let (source, id) = key.split_once(':').ok_or_else(bad)?;
        let data=self.device_playlists(ctx,Some(device),&json!({"device":source,"from_profile":input["owner"],"id":id,"offset":input["offset"],"limit":200})).await?;
        if data["visibility"] != "public" {
            return Err(denied());
        }
        let ids = data["song_ids"].as_array().ok_or_else(bad)?;
        let mut body = String::from("#EXTM3U\n");
        for song in ids.iter().filter_map(Value::as_str) {
            body.push_str("amp://song/");
            use std::fmt::Write as _;
            for byte in song.bytes() {
                write!(body, "%{byte:02X}").map_err(|_| failed())?;
            }
            body.push('\n');
        }
        Ok(json!({"m3u":body,"total":data["total"],"revision":data["revision"],"count":ids.len()}))
    }
}

pub(super) async fn handle(ctx: &Ctx, device: &str, p: &Value, host: bool) -> Result<Value> {
    dispatch(
        ctx,
        device,
        p,
        if host {
            server_shares::Access::Host
        } else {
            server_shares::Access::Paired
        },
    )
    .await
}

pub(super) async fn dispatch(
    ctx: &Ctx,
    device: &str,
    p: &Value,
    access: server_shares::Access,
) -> Result<Value> {
    let host = matches!(access, server_shares::Access::Host);
    let op = p["op"].as_str().ok_or_else(bad)?;
    // Included with the server. Pairing must never override an administrator's explicit opt-out.
    let mut enabled = social_enabled(ctx);
    match op {
        "directory" => (),
        "enable" if host => (),
        "request" | "accept" | "decline" | "approve" | "contacts" | "send" | "history"
        | "offer" | "respond" | "upload" | "download" | "received" | "folder" | "integrations"
        | "albums" | "album_add" | "album_remove" | "shares" | "forum"
            if enabled =>
        {
            ()
        }
        _ => return Err(denied()),
    }
    let roster = ok(ctx
        .ask(
            "remote",
            "profile_dispatch",
            json!({"method":"icq_roster","device":device,"params":{}}),
        )
        .await)?;
    let profiles = roster["profiles"].as_array().ok_or_else(denied)?;
    let resolve = |id: &Value| {
        let key = id.as_str().filter(|s| !s.is_empty()).ok_or_else(bad)?;
        profiles.iter().find(|r| r["id"] == key).ok_or_else(denied)
    };
    let actor = resolve(&roster["me"])?;
    if op == "shares" {
        return server_shares::request(ctx, access, actor, profiles, &p["input"]).await;
    }
    if op == "forum"
        && p["input"]["action"] == "save_topic"
        && let Some(members) = p["input"]["members"].as_array()
    {
        if members.len() > profiles.len() {
            return Err(bad());
        }
        for id in members {
            resolve(id)?;
        }
    }
    if op == "enable" {
        if actor["admin"] != true || actor["child"] != false {
            return Err(denied());
        }
        enabled = p["input"]["enabled"].as_bool().ok_or_else(bad)?;
        let mut config = ctx.settings().get();
        config["icq_enabled"] = json!(enabled);
        ctx.settings().set(config)?;
    }
    if matches!(op, "directory" | "enable") {
        let list: Vec<_> = profiles
            .iter()
            .filter(|r| enabled && r["id"] != actor["id"])
            .map(|r| {
                json!({
                    "id":r["id"],"uin":r["uin"],"name":r["name"],"child":r["child"],"mine":r["mine"]
                })
            })
            .collect();
        return Ok(json!({"enabled":enabled,"host":host,"profiles":list,"me":{
            "id":actor["id"],"uin":actor["uin"],"name":actor["name"],"child":actor["child"],"admin":actor["admin"]
        }}));
    }
    let peer = p
        .get("peer")
        .filter(|v| !v.is_null())
        .map(resolve)
        .transpose()?;
    let child = p
        .get("child")
        .filter(|v| !v.is_null())
        .map(resolve)
        .transpose()?;
    ok(ctx
        .ask(
            "icq",
            op,
            json!({"actor":actor,"peer":peer,"child":child,"input":p["input"]}),
        )
        .await)
}

#[cfg(test)]
#[tokio::test]
async fn icq_paired_default_respects_opt_out_and_authoritative_envelope() {
    let dir = tempfile::tempdir().unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("server".parse().unwrap(), dir.path().into());
    let set_actor = |id: &str| {
        core.replies.lock().unwrap().insert("remote.profile_dispatch".into(),Outcome::Ok(json!({
            "me":id,"profiles":[{"id":"dad","admin":true,"child":false},{"id":"kid","admin":false,"child":true,"parents":["dad"]}]
        })));
    };
    let toggle = json!({"op":"enable","input":{"enabled":true}});
    let msg = json!({"op":"send","peer":"dad","actor":{"id":"dad"},"device":"host","input":{"text":"Hi"}});
    let directory_request = json!({"op":"directory"});
    set_actor("kid");
    assert_eq!(
        handle(&ctx, "phone", &directory_request, false)
            .await
            .unwrap()["enabled"],
        true
    );
    assert!(handle(&ctx, "host", &toggle, true).await.is_err());
    set_actor("dad");
    handle(
        &ctx,
        "host",
        &json!({"op":"enable","input":{"enabled":false}}),
        true,
    )
    .await
    .unwrap();
    set_actor("kid");
    assert_eq!(
        handle(&ctx, "phone", &directory_request, false)
            .await
            .unwrap()["enabled"],
        false
    );
    assert!(handle(&ctx, "phone", &msg, false).await.is_err());
    let mut disabled = Server::new(true);
    for op in [
        "page",
        "recommend",
        "m3u",
        "folder",
        "forum",
        "download",
        "send",
        "shares",
    ] {
        let result = disabled
            .icq_request(&ctx, "phone", &json!({"op":op}), false)
            .await;
        assert!(matches!(result, Err(e) if e.code == ErrorCode::Denied));
    }
    set_actor("dad");
    assert!(handle(&ctx, "phone", &toggle, false).await.is_err());
    let directory = handle(&ctx, "host", &toggle, true).await.unwrap();
    assert_eq!(directory["enabled"], true);
    assert!(directory["profiles"][0].get("parents").is_none());
    set_actor("kid");
    assert!(
        handle(&ctx, "phone", &json!({"op":"profile_dispatch"}), false)
            .await
            .is_err()
    );
    assert!(
        handle(
            &ctx,
            "phone",
            &json!({"op":"send","peer":{"id":"dad"}}),
            false
        )
        .await
        .is_err()
    );
    core.replies
        .lock()
        .unwrap()
        .insert("icq.send".into(), Outcome::Ok(Value::Null));
    core.replies
        .lock()
        .unwrap()
        .insert("icq.forum".into(), Outcome::Ok(Value::Null));
    let index = json!({"op":"forum","actor":{"admin":true},"input":{"action":"index"}});
    handle(&ctx, "phone", &index, false).await.unwrap();
    assert_eq!(
        core.calls.lock().unwrap().last().unwrap().params["actor"]["admin"],
        false
    );
    let unknown = json!({"op":"forum","input":{"action":"save_topic","members":["unpaired"]}});
    assert!(handle(&ctx, "phone", &unknown, false).await.is_err());
    let mut server = Server::new(true);
    server.auth = Some(auth::Auth::open(&ctx.data_dir()).unwrap());
    let key = auth::device_key().unwrap();
    let device = server
        .registry()
        .unwrap()
        .register(
            &STANDARD.encode(key.verifying_key().to_bytes()),
            Some("Phone"),
            now(),
        )
        .unwrap();
    let signed = || auth::sign(&key, &device, "icq", msg.clone(), now());
    let addr = "127.0.0.1:18791".parse().unwrap();
    assert!(server.incoming(&ctx, addr, &msg).await.is_err());
    server.incoming(&ctx, addr, &signed()).await.unwrap();
    server
        .registry()
        .unwrap()
        .set_controller_media(&device, false)
        .unwrap();
    assert!(server.incoming(&ctx, addr, &signed()).await.is_err());
    let calls = core.calls.lock().unwrap();
    assert_eq!(calls[calls.len() - 2].params["device"], device);
    let envelope = &calls.last().unwrap().params;
    assert_eq!(envelope["actor"]["id"], "kid");
    assert_eq!(envelope["peer"]["id"], "dad");
}
