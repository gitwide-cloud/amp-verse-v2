use super::{ApiError, Ctx, ErrorCode, Result, Value, bad, failed, json};

fn denied() -> ApiError {
    ApiError::new(
        ErrorCode::Denied,
        "This item isn't available to this profile.",
    )
}
fn manages(p: &Value, me: &str, admin: bool) -> bool {
    admin
        || (!me.is_empty()
            && (p["id"] == me
                || (p["child"] == true && rows(&p["parents"]).iter().any(|v| v == me))))
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn matches_item(i: &Value, kind: &str, id: &str) -> bool {
    i["kind"] == kind && i["id"] == id
}
fn status(p: &Value, me: &str, kind: &str, id: &str) -> bool {
    rows(&p["share_requests"])
        .iter()
        .any(|r| r["from_profile"] == me && matches_item(r, kind, id) && r["status"] == "pending")
}
fn visible(p: &Value, me: &str, i: &Value) -> bool {
    match i["visibility"].as_str() {
        Some("public") => true,
        Some("unlisted") => rows(&p["share_requests"]).iter().any(|r| {
            r["from_profile"] == me
                && r["kind"] == i["kind"]
                && r["id"] == i["id"]
                && r["status"] == "allowed"
        }),
        _ => false,
    }
}
pub(super) fn allowed(profiles: &[Value], me: &str, owner: &str, kind: &str, id: &str) -> bool {
    !me.is_empty()
        && profiles.iter().any(|p| {
            p["id"] == owner
                && (manages(p, me, false)
                    || (matches!(p["visibility"].as_str(), Some("public" | "household"))
                        && rows(&p["items"])
                            .iter()
                            .any(|i| matches_item(i, kind, id) && visible(p, me, i))))
        })
}
pub(super) fn counts(
    _ctx: &Ctx,
    me: &str,
    owner: &str,
    admin: bool,
    profiles: &[Value],
) -> Result<Value> {
    let p = profiles
        .iter()
        .find(|p| p["id"] == owner)
        .ok_or_else(denied)?;
    let mut counts = json!({"playlists":0,"crates":0,"books":0});
    let mut unlisted = 0;
    let privileged = manages(p, me, admin);
    if privileged
        || (!me.is_empty() && matches!(p["visibility"].as_str(), Some("public" | "household")))
    {
        for i in rows(&p["items"]) {
            let key = match i["kind"].as_str() {
                Some("playlist") => "playlists",
                Some("crate") => "crates",
                Some("book") => "books",
                _ => continue,
            };
            if privileged || visible(p, me, i) {
                counts[key] = json!(counts[key].as_u64().unwrap_or(0) + 1)
            } else if i["visibility"] == "unlisted" {
                unlisted += 1
            }
        }
    }
    Ok(json!({"counts":counts,"unlisted_count":unlisted}))
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 577)
        .ok_or_else(bad)
}
fn array<'a>(p: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    if p[key].is_null() {
        p[key] = json!([])
    }
    p[key].as_array_mut().ok_or_else(failed)
}
fn device_owner(profiles: &[Value], device: &str) -> Option<usize> {
    profiles
        .iter()
        .position(|p| rows(&p["devices"]).iter().any(|d| d["id"] == device))
        .or_else(|| {
            if device == "host" {
                profiles
                    .iter()
                    .position(|p| p["role"] == "admin" && p["child"] != true)
            } else {
                None
            }
        })
}
pub(super) fn playlist_access(
    me: &str,
    profiles: &[Value],
    admin: bool,
    params: &Value,
) -> Result<Value> {
    let device = field(params, "owner_device")?;
    let Some(p) = device_owner(profiles, device).map(|i| &profiles[i]) else {
        let mode = if !admin && profiles.iter().any(|r| r["child"] == true) {
            "hidden"
        } else {
            "public"
        };
        return Ok(json!({"mode":mode}));
    };
    let mode = if manages(p, me, admin) {
        "all"
    } else if me.is_empty() || p["visibility"] != "public" {
        "hidden"
    } else {
        "public"
    };
    let grants = rows(&p["share_requests"])
        .iter()
        .filter(|r| r["from_profile"] == me && r["status"] == "allowed" && r["device"] == device)
        .map(|r| r["id"].clone())
        .collect::<Vec<_>>();
    let overrides = rows(&p["items"])
        .iter()
        .filter(|i| i["device"] == device && i["override"].is_string())
        .filter_map(|i| Some((i["id"].as_str()?.to_owned(), i["override"].clone())))
        .collect::<serde_json::Map<_, _>>();
    Ok(json!({"mode":mode,"owner":p["id"],"grants":grants,"overrides":overrides}))
}
pub(super) fn run(
    _ctx: &Ctx,
    method: &str,
    params: &Value,
    me: &str,
    profiles: &mut [Value],
    admin: bool,
) -> Result<Value> {
    if method == "share_register" && params["snapshot"].is_array() {
        // Only the authenticated Server dispatch can supply snapshot metadata.
        let dev = field(params, "device")?;
        let Some(idx) = device_owner(profiles, dev) else {
            return Ok(json!({"linked":false}));
        };
        if dev != "host" && profiles[idx]["id"] != me {
            return Err(denied());
        }
        for (i, profile) in profiles.iter_mut().enumerate() {
            if i != idx {
                for k in ["items", "share_requests"] {
                    if let Some(values) = profile[k].as_array_mut() {
                        values.retain(|r| r["device"] != dev);
                    }
                }
            }
        }
        let p = &mut profiles[idx];
        let mut next = rows(&p["items"])
            .iter()
            .filter(|i| i["device"] != dev)
            .cloned()
            .collect::<Vec<_>>();
        let overrides = rows(&p["items"])
            .iter()
            .filter(|i| i["device"] == dev && i["override"].is_string())
            .map(|i| (&i["id"], &i["override"]))
            .collect::<Vec<_>>();
        for i in rows(&params["snapshot"]) {
            if !matches!(i["kind"].as_str(), Some("crate" | "playlist")) || i["device"] != dev {
                return Err(bad());
            }
            let mut entry = i.clone();
            entry["original"] = i["visibility"].clone();
            if let Some((_, level)) = overrides.iter().find(|(id, _)| **id == i["id"]) {
                entry["visibility"] = (*level).clone();
                entry["override"] = (*level).clone();
            }
            next.push(entry);
        }
        array(p, "share_requests")?.retain(|r| {
            r["device"] != dev
                || next.iter().any(|i| {
                    i["device"] == dev
                        && i["visibility"] == "unlisted"
                        && i["id"] == r["id"]
                        && i["kind"] == r["kind"]
                })
        });
        p["items"] = Value::Array(next);
        return Ok(json!({"linked":true}));
    }
    if me.is_empty() && !admin {
        return Err(denied());
    }
    match method {
        "share_items" => {
            let owner = field(params, "from_profile")?;
            let p = profiles
                .iter()
                .find(|p| p["id"] == owner)
                .ok_or_else(denied)?;
            let full = manages(p, me, admin);
            if !full && p["visibility"] != "public" {
                return Err(denied());
            }
            let mut out = Vec::new();
            for i in rows(&p["items"]) {
                if let Some(device) = i["device"].as_str()
                    && device_owner(profiles, device).is_none_or(|idx| profiles[idx]["id"] != owner)
                {
                    continue;
                }
                if full || visible(p, me, i) {
                    let mut item = i.clone();
                    if let Some(obj) = item.as_object_mut() {
                        obj.remove("override");
                        obj.remove("original");
                    }
                    item["owner"] = json!(owner);
                    item["can_copy"] = json!(true);
                    out.push(item)
                } else if i["visibility"] == "unlisted" {
                    out.push(json!({"id":i["id"],"name":i["name"],"kind":i["kind"],"requested":status(p,me,field(i,"kind")?,field(i,"id")?)}))
                }
            }
            return Ok(json!(out));
        }
        "requests" | "share_grants" => {
            let mut out = Vec::new();
            for p in profiles.iter().filter(|p| manages(p, me, admin)) {
                for r in rows(&p["share_requests"]) {
                    let include = if method == "share_grants" {
                        r["status"] == "allowed"
                    } else {
                        params["status"] == "all" || r["status"] == "pending"
                    };
                    if include {
                        let mut item = r.clone();
                        if let Some(sender) = profiles.iter().find(|s| s["id"] == r["from_profile"])
                        {
                            item["from_name"] = sender["name"].clone();
                        }
                        out.push(item)
                    }
                }
            }
            return Ok(json!(out));
        }
        "share_grant" | "share_decline" | "share_revoke" => {
            let request = field(params, "request")?;
            for p in profiles.iter_mut().filter(|p| manages(p, me, admin)) {
                if let Some(r) = array(p, "share_requests")?
                    .iter_mut()
                    .find(|r| r["request"] == request)
                {
                    let next = match (method, r["status"].as_str()) {
                        ("share_grant", Some("pending")) => "allowed",
                        ("share_decline", Some("pending")) => "declined",
                        ("share_revoke", Some("allowed")) => "revoked",
                        _ => return Ok(json!({"status":r["status"],"unchanged":true})),
                    };
                    r["status"] = json!(next);
                    return Ok(json!({"status":next}));
                }
            }
            return Err(denied());
        }
        _ => (),
    }
    let kind = field(params, "kind")?;
    if !matches!(kind, "playlist" | "crate" | "book") {
        return Err(bad());
    }
    let id = field(params, "id")?;
    if method == "share_register" {
        let p = profiles
            .iter_mut()
            .find(|p| p["id"] == me)
            .ok_or_else(denied)?;
        let remove = params["removed"] == true;
        if !remove
            && !matches!(
                params["visibility"].as_str(),
                Some("public" | "private" | "unlisted")
            )
        {
            return Err(bad());
        }
        let items = array(p, "items")?;
        if remove {
            items.retain(|i| !matches_item(i, kind, id))
        } else {
            let item = json!({"kind":kind,"id":id,"name":field(params,"name")?,"visibility":params["visibility"],"count":params["count"].as_u64().unwrap_or(0)});
            if let Some(i) = items.iter_mut().find(|i| matches_item(i, kind, id)) {
                *i = item
            } else {
                items.push(item)
            }
        }
        if remove || params["visibility"] != "unlisted" {
            array(p, "share_requests")?.retain(|r| !matches_item(r, kind, id))
        }
        return Ok(json!({}));
    }
    let owner = field(params, "from_profile")?;
    let access = allowed(profiles, me, owner, kind, id);
    let p = profiles
        .iter_mut()
        .find(|p| p["id"] == owner)
        .ok_or_else(denied)?;
    if method == "share_check" {
        return Ok(json!({"allowed":admin||access,"requested":status(p,me,kind,id)}));
    }
    if method != "share_request" || me.is_empty() || access || p["visibility"] != "public" {
        return Err(denied());
    }
    if params
        .as_object()
        .ok_or_else(bad)?
        .keys()
        .any(|k| !matches!(k.as_str(), "kind" | "id" | "from_profile"))
    {
        return Err(bad());
    }
    let selected = rows(&p["items"])
        .iter()
        .find(|i| matches_item(i, kind, id) && i["visibility"] == "unlisted")
        .ok_or_else(denied)?;
    let name = selected["name"].clone();
    let device = selected["device"].clone();
    let requests = array(p, "share_requests")?;
    let mut pending = 0;
    for r in requests
        .iter()
        .filter(|r| r["from_profile"] == me && r["status"] == "pending")
    {
        if matches_item(r, kind, id) {
            return Ok(r.clone());
        }
        pending += 1;
    }
    if pending >= 5 {
        return Err(ApiError::new(
            ErrorCode::RateLimited,
            "You already have five requests waiting for this person.",
        ));
    }
    requests.retain(|r| r["from_profile"] != me || !matches_item(r, kind, id));
    let r = json!({"request":format!("{:032x}",rand::random::<u128>()),"kind":kind,"id":id,"name":name,"from_profile":me,"owner":owner,"device":device,"status":"pending"});
    requests.push(r.clone());
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use amp_engine_sdk::FakeCore;
    #[test]
    fn legacy_snapshot_needs_owner_in_child_household() {
        let params = json!({"owner_device":"old"});
        assert_eq!(
            playlist_access("", &[], false, &params).unwrap()["mode"],
            "public"
        );
        let profiles = [json!({"id":"kid","child":true})];
        assert_eq!(
            playlist_access("kid", &profiles, false, &params).unwrap()["mode"],
            "hidden"
        );
    }
    #[test]
    fn only_owner_can_approve_and_revocation_is_immediate() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = std::sync::Arc::new(FakeCore::default())
            .ctx("remote".parse().unwrap(), tmp.path().into());
        let mut profiles = vec![
            json!({"id":"a","visibility":"public"}),
            json!({"id":"b"}),
            json!({"id":"c"}),
        ];
        let mut call =
            |method: &str, p: Value, me: &str| run(&ctx, method, &p, me, &mut profiles, false);
        let item = json!({"kind":"crate","id":"one","from_profile":"a"});
        let mut entry = json!({"kind":"crate","id":"one","name":"test","visibility":"private"});
        call("share_register", entry.clone(), "a").unwrap();
        assert!(call("share_request", item.clone(), "b").is_err());
        entry["visibility"] = json!("unlisted");
        call("share_register", entry, "a").unwrap();
        let r = call("share_request", item.clone(), "b").unwrap();
        assert_eq!(call("share_request", item.clone(), "b").unwrap(), r);
        let grant = json!({"request":r["request"]});
        assert!(call("share_grant", grant.clone(), "c").is_err());
        call("share_grant", grant.clone(), "a").unwrap();
        assert_eq!(
            call("share_decline", grant.clone(), "a").unwrap()["status"],
            "allowed"
        );
        assert_eq!(
            call("share_check", item.clone(), "b").unwrap()["allowed"],
            true
        );
        assert_eq!(
            call("share_check", item.clone(), "c").unwrap()["allowed"],
            false
        );
        call("share_revoke", grant, "a").unwrap();
        assert_eq!(call("share_check", item, "b").unwrap()["allowed"], false);
    }
    #[test]
    fn five_pending_per_owner_and_no_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = std::sync::Arc::new(FakeCore::default())
            .ctx("remote".parse().unwrap(), tmp.path().into());
        let mut profiles = vec![json!({"id":"a","visibility":"public"}), json!({"id":"b"})];
        for n in 0..6 {
            let id = n.to_string();
            run(
                &ctx,
                "share_register",
                &json!({"kind":"book","id":id,"name":"test","visibility":"unlisted"}),
                "a",
                &mut profiles,
                false,
            )
            .unwrap();
            let mut item = json!({"kind":"book","id":id,"from_profile":"a"});
            let r = run(&ctx, "share_request", &item, "b", &mut profiles, false);
            if n == 5 {
                assert_eq!(r.unwrap_err().code, ErrorCode::RateLimited);
            } else {
                r.unwrap();
            }
            item["note"] = json!("no");
            assert!(run(&ctx, "share_request", &item, "b", &mut profiles, false).is_err());
        }
        assert_eq!(
            counts(&ctx, "b", "a", false, &profiles).unwrap()["unlisted_count"],
            6
        );
    }
}

#[test]
fn host_playlists_follow_linked_owner_and_hide_stale_items() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = std::sync::Arc::new(amp_engine_sdk::FakeCore::default())
        .ctx("remote".parse().unwrap(), tmp.path().into());
    let mut profiles = vec![
        json!({"id":"admin","role":"admin","visibility":"public"}),
        json!({"id":"viewer","visibility":"public"}),
    ];
    let register = json!({"device":"host","snapshot":[{"id":"host:mix","device":"host","name":"Mix","kind":"playlist","visibility":"public"},{"id":"host:private","device":"host","name":"Private","kind":"playlist","visibility":"private"}]});
    run(&ctx, "share_register", &register, "", &mut profiles, false).unwrap();
    let list = json!({"from_profile":"admin"});
    let rows = run(&ctx, "share_items", &list, "viewer", &mut profiles, false).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["owner"], "admin");
    profiles[1]["devices"] = json!([{"id":"host"}]);
    assert_eq!(
        run(&ctx, "share_items", &list, "viewer", &mut profiles, false).unwrap(),
        json!([])
    );
    run(
        &ctx,
        "share_register",
        &register,
        "viewer",
        &mut profiles,
        false,
    )
    .unwrap();
    assert_eq!(profiles[0]["items"], json!([]));
}

#[test]
fn access_request_survives_unchanged_playlist_sync_and_reaches_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = std::sync::Arc::new(amp_engine_sdk::FakeCore::default())
        .ctx("remote".parse().unwrap(), tmp.path().into());
    let mut profiles = vec![
        json!({"id":"dad","name":"Dad","role":"admin","visibility":"public"}),
        json!({"id":"kenny","name":"Kenny","visibility":"public"}),
        json!({"id":"other","name":"Other","visibility":"public"}),
    ];
    let snapshot = json!({"device":"host","snapshot":[{"id":"host:mix","device":"host","name":"Mix","kind":"playlist","visibility":"unlisted"}]});
    run(&ctx, "share_register", &snapshot, "", &mut profiles, false).unwrap();
    let ask = json!({"kind":"playlist","id":"host:mix","from_profile":"dad"});
    let request = run(&ctx, "share_request", &ask, "kenny", &mut profiles, false).unwrap();
    // Repeated registration cannot erase a still-unlisted item's pending request.
    run(&ctx, "share_register", &snapshot, "", &mut profiles, false).unwrap();
    let pending = json!({"status":"pending"});
    let inbox = run(&ctx, "requests", &pending, "dad", &mut profiles, false).unwrap();
    assert_eq!(inbox[0]["request"], request["request"]);
    assert_eq!(inbox[0]["from_name"], "Kenny");
    assert_eq!(
        run(&ctx, "requests", &pending, "other", &mut profiles, false).unwrap(),
        json!([])
    );
    run(
        &ctx,
        "share_grant",
        &json!({"request":request["request"]}),
        "dad",
        &mut profiles,
        false,
    )
    .unwrap();
    assert_eq!(
        run(&ctx, "requests", &pending, "dad", &mut profiles, false).unwrap(),
        json!([])
    );
    assert_eq!(
        run(&ctx, "share_check", &ask, "kenny", &mut profiles, false).unwrap()["allowed"],
        true
    );
}
