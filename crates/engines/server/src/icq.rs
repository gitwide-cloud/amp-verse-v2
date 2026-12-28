use super::*;

// Only the authenticated transport supplies device. The UI supplies IDs, never roles.
pub(super) async fn handle(ctx: &Ctx, device: &str, p: &Value, host: bool) -> Result<Value> {
    let op = p["op"].as_str().ok_or_else(bad)?;
    let mut enabled = ctx.settings().get()["icq_enabled"] == true;
    match op {
        "directory" => (),
        "enable" if host => (),
        "request" | "accept" | "decline" | "approve" | "contacts" | "send" | "history"
        | "offer" | "respond" | "integrations" | "albums" | "album_add" | "album_remove"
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
async fn icq_opt_in_and_authoritative_envelope() {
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
    set_actor("kid");
    assert!(handle(&ctx, "host", &toggle, true).await.is_err());
    assert!(handle(&ctx, "phone", &msg, false).await.is_err());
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
