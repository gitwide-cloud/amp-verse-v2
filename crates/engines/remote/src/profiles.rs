use super::*;
pub(super) const METHODS: &[&str] = &[
    "profiles",
    "profile_dispatch",
    "profile_capabilities",
    "profile_create",
    "profile_link",
    "profile_unlink",
    "profile_set_parents",
    "profile_set_child",
    "profile_set_limits",
    "profile_set_role",
    "profile_set_visibility",
    "profile_set_password",
    "profile_reset_password",
    "profile_rename",
    "profile_remove",
    "profile_item_visibility",
    "profile_visibility_overview",
    "profile_set_notifications",
    "requests",
    "share_items",
    "share_grant",
    "share_decline",
    "share_revoke",
    "share_request",
    "share_grants",
    "share_register",
    "share_check",
];
fn forbidden() -> ApiError {
    ApiError::new(ErrorCode::Denied, "This device cannot manage that profile.")
}
fn label<'a>(p: &'a Value, k: &str) -> Result<&'a str> {
    p[k].as_str().filter(|x| valid(x)).ok_or_else(bad)
}
fn owns(row: &Value, dev: &str) -> bool {
    row["devices"]
        .as_array()
        .is_some_and(|d| d.iter().any(|x| x["id"] == dev))
}
fn parent(row: &Value, me: &str) -> bool {
    row["child"] == true
        && row["parents"]
            .as_array()
            .is_some_and(|a| a.iter().any(|id| id == me))
}
fn why(row: &Value, me: &str, server: bool) -> Option<&'static str> {
    if row["id"] == me {
        Some("self")
    } else if server {
        Some("server_admin")
    } else if parent(row, me) {
        Some("parent")
    } else if row["visibility"] == "public" {
        Some("household")
    } else {
        None
    }
}
fn visibility(v: &Value) -> Result<()> {
    if matches!(v.as_str(), Some("public" | "private" | "unlisted")) {
        Ok(())
    } else {
        Err(bad())
    }
}
fn record(row: &mut Value, event: &str, name: &str) {
    let mut list = row["activity"]
        .take()
        .as_array()
        .cloned()
        .unwrap_or_default();
    list.insert(0, json!({"at":now_ms(),"event":event,"name":name}));
    list.truncate(20);
    row["activity"] = json!(list);
}
pub(super) async fn handle(
    ctx: &Ctx,
    g: &mut access::Guard,
    o: &Origin,
    m: &str,
    p: Value,
) -> Result<Value> {
    let call = match o {
        Origin::Engine { engine } if engine.as_str() == "server" && m == "profile_dispatch" => p,
        Origin::Engine { engine }
            if matches!(engine.as_str(), "library" | "playlists" | "bookshelf")
                && matches!(m, "share_check" | "share_register") =>
        {
            json!({"method":m,"params":p,"device":"host","local":true})
        }
        _ if (matches!(o, Origin::LocalUi)
            && !matches!(m, "profile_dispatch" | "share_check" | "share_register"))
            || (matches!(o,Origin::Engine{engine} if engine.as_str()=="playlists")
                && m == "share_items") =>
        {
            let response = ok(ctx
                .ask("server", "profile_call", json!({"method":m,"params":p}))
                .await)?;
            if response["local"] != true {
                return response.get("reply").cloned().ok_or_else(forbidden);
            }
            json!({"method":m,"params":p,"device":"host","local":true,"admin":true,"server":response["server"],"name":response["name"],"ip":"127.0.0.1"})
        }
        _ => return Err(forbidden()),
    };
    dispatch(ctx, g, &call)
}
fn dispatch(ctx: &Ctx, g: &mut access::Guard, c: &Value) -> Result<Value> {
    let file = ctx.data_dir().join("household.json");
    let mut rows: Vec<Value> = match std::fs::read(&file) {
        Ok(data) => serde_json::from_slice(&data).map_err(|_| failed())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(_) => return Err(failed()),
    };
    let old = rows.clone();
    let result = apply(ctx, g, c, &mut rows)?;
    if rows != old {
        std::fs::create_dir_all(ctx.data_dir()).map_err(|_| failed())?;
        atomic(
            &ctx.data_dir(),
            "household.json",
            &serde_json::to_vec(&rows).map_err(|_| failed())?,
        )?;
    }
    Ok(result)
}
fn apply(ctx: &Ctx, g: &mut access::Guard, c: &Value, rows: &mut Vec<Value>) -> Result<Value> {
    let dev = label(c, "device")?;
    let m = label(c, "method")?;
    let p = &c["params"];
    let name = c["name"].as_str().unwrap_or("Device");
    let own = rows.iter().find(|r| owns(r, dev));
    let me = own
        .and_then(|r| r["id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let server = c["server"] == true && c["local"] == true;
    if m == "handshake" {
        if let Some(row) = rows.iter_mut().find(|r| owns(r, dev))
            && let Value::Object(pending) = row["pending"].take()
        {
            for (k, v) in pending {
                row[k] = v;
            }
        }
        return Ok(Value::Null);
    }
    let linked_admin = own.is_some_and(|r| {
        r["role"] == "admin" && r["child"] != true && r["pending"]["role"] != "user"
    });
    if m == "admin_authority" {
        return Ok(
            json!({"linked":own.is_some(),"admin":linked_admin,"configured":!rows.is_empty()}),
        );
    }
    let admin = linked_admin || (c["admin"] == true && (c["local"] == true || own.is_none()));
    // Only the server engine can dispatch these operations. Neither is on the wire allowlist.
    if m == "restrict_pair" || m == "unlock_pair" {
        let unlock = m == "unlock_pair";
        if unlock && c["admin"] != true {
            return Err(forbidden());
        }
        if own.is_some() {
            if !unlock {
                return Ok(Value::Null);
            }
            let row = rows
                .iter_mut()
                .find(|r| owns(r, dev))
                .ok_or_else(forbidden)?;
            row["pending"] = Value::Null;
            row["role"] = json!("admin");
            row["parents"] = json!([]);
            row["child"] = json!(false);
            row["provisional"] = json!(false);
            row["max_rating"] = json!("adult");
            row["allow_unrated"] = json!(true);
            record(row, "admin_unlock", name);
            return Ok(Value::Null);
        }
        if rows.len() >= 256 {
            return Err(forbidden());
        }
        let id = format!("{:032x}", rand::random::<u128>());
        let mut label = name
            .chars()
            .filter(|c| !c.is_control())
            .take(32)
            .collect::<String>();
        if label.trim().is_empty() {
            label = "Device".into()
        }
        if rows.iter().any(|r| r["name"] == label) {
            label = format!("{} {}", label, &id[..6]);
        }
        rows.push(json!({"id":id,"name":label,"color":"#00cfff","avatar_letter":label.chars().next(),"avatar":{"kind":"letter"},"visibility":"private","devices":[{"id":dev,"name":label,"kind":"paired","last_seen":now_ms()}],"items":[],"share_requests":[],"role":if unlock{"admin"}else{"user"},"parents":[],"child":!unlock,"provisional":!unlock,"max_rating":if unlock{"adult"}else{"all"},"allow_unrated":unlock,"notify_requests":true,"badges":[]}));
        return Ok(Value::Null);
    }
    if m == "identity" {
        if own.is_none() && rows.iter().any(|r| r["child"] == true) {
            return Err(forbidden());
        }
        let view = p["as_profile"].as_str().unwrap_or(&me);
        let limits=own.map(|r|json!({"max_rating":r["max_rating"],"allow_unrated":r["allow_unrated"],"unrated_as":"teen","admin":admin})).unwrap_or_else(||json!({"max_rating":"adult","allow_unrated":true,"unrated_as":"teen","admin":false,"no_profiles":rows.is_empty()}));
        let mut hidden = vec![];
        if !view.is_empty() && view != me {
            let viewer = own.map(|r| r["name"].clone()).unwrap_or_default();
            let r = rows
                .iter_mut()
                .find(|r| r["id"] == view)
                .ok_or_else(forbidden)?;
            if parent(r, &me) {
                record(r, "parent", viewer.as_str().unwrap_or_default());
            } else {
                if why(r, &me, false).is_none() {
                    return Err(forbidden());
                }
                for item in r["items"].as_array().into_iter().flatten() {
                    if matches!(item["kind"].as_str(), Some("book" | "books"))
                        && matches!(item["visibility"].as_str(), Some("private" | "unlisted"))
                        && !shares::allowed(
                            std::slice::from_ref(r),
                            &me,
                            view,
                            "book",
                            item["id"].as_str().ok_or_else(bad)?,
                        )
                    {
                        hidden.push(item["id"].clone());
                    }
                }
            }
        }
        return Ok(
            json!({"profile":(!me.is_empty()).then_some(&me),"view_profile":(!view.is_empty()).then_some(view),"limits":limits,"hidden":hidden}),
        );
    }
    if m == "profile_capabilities" {
        return Ok(json!({"manage_children":server,"create":admin}));
    }
    if m == "profiles" {
        let mut list = vec![];
        for r in rows.iter() {
            let reason = why(r, &me, server);
            if reason.is_none() && r["visibility"] == "unlisted" {
                continue;
            }
            let mut out = json!({"devices":[],"manage":server,"this_device":r["id"]==me,"me":r["id"]==me,"why":reason,"can_view":reason.is_some()});
            for k in [
                "id",
                "name",
                "color",
                "avatar_letter",
                "visibility",
                "avatar",
                "border",
                "child",
                "role",
                "badges",
            ] {
                out[k] = r[k].clone()
            }
            if reason.is_some() || admin {
                for k in [
                    "parents",
                    "devices",
                    "max_rating",
                    "allow_unrated",
                    "notify_requests",
                ] {
                    out[k] = r[k].clone()
                }
            }
            if r["id"] == me || server {
                out["activity"] = r["activity"].clone()
            }
            out["has_password"] = json!(
                ctx.data_dir()
                    .join(label(r, "id")?)
                    .join(PASSWORD_FILE)
                    .try_exists()
                    .map_err(|_| failed())?
            );
            if server || r["id"] == me {
                out["pending"] = r["pending"].clone()
            }
            let counts = shares::counts(ctx, &me, label(r, "id")?, server, rows)?;
            out["counts"] = counts["counts"].clone();
            out["unlisted_count"] = counts["unlisted_count"].clone();
            list.push(out);
        }
        return Ok(Value::Array(list));
    }
    if m == "playlist_access" {
        return shares::playlist_access(&me, rows, server, p);
    }
    if m.starts_with("share_") || m == "requests" {
        return shares::run(ctx, m, p, &me, rows, server);
    }
    if p["as_profile"].as_str().is_some_and(|s| s != me) {
        return Err(forbidden());
    }
    if m == "profile_create" {
        if !admin || (!server && p["child"] == true) {
            return Err(forbidden());
        }
        let n = label(p, "name")?.trim();
        if rows.len() >= 256 || rows.iter().any(|r| r["name"] == n) {
            return Err(bad());
        }
        let id = format!("{:032x}", rand::random::<u128>());
        let child = server && p["child"] == true;
        rows.push(json!({"id":id,"name":n,"color":p["color"].as_str().unwrap_or("#00cfff"),"avatar_letter":n.chars().next(),"avatar":{"kind":"letter"},"visibility":"public","devices":[],"items":[],"share_requests":[],"role":"user","parents":[],"child":child,"max_rating":if child{"all"}else{"adult"},"allow_unrated":!child,"notify_requests":true,"badges":[]}));
        return Ok(json!({"id":id}));
    }
    let id = p["profile"]
        .as_str()
        .or_else(|| {
            if m == "profile_unlink" {
                rows.iter()
                    .find(|r| owns(r, p["device"].as_str().unwrap_or_default()))
                    .and_then(|r| r["id"].as_str())
            } else if m == "profile_item_visibility" {
                Some(me.as_str())
            } else {
                p["id"].as_str()
            }
        })
        .unwrap_or(&me);
    let id = id.to_owned();
    let idx = rows
        .iter()
        .position(|r| r["id"] == id)
        .ok_or_else(forbidden)?;
    let mine = me == id;
    let dir = ctx.data_dir().join(&id);
    let password = dir.join(PASSWORD_FILE);
    if matches!(
        m,
        "profile_set_limits" | "profile_set_child" | "profile_set_parents" | "profile_set_role"
    ) && !server
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Parental controls are set on the server.",
        ));
    }
    if m == "profile_set_parents" {
        for parent in p["parents"].as_array().ok_or_else(bad)? {
            if parent == &id
                || !rows.iter().any(|r| {
                    r["id"] == *parent && r["child"] == false && r["pending"]["child"] != true
                })
            {
                return Err(bad());
            }
        }
    }
    if m == "profile_link" {
        if mine {
            return Ok(json!({"profile":id}));
        }
        if !admin && (rows[idx]["child"] != true || rows[idx]["pending"]["child"] == false) {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Unlock admin on the server card to link a full profile.",
            ));
        }
        if own.is_some_and(|r| r["child"] == true && r["provisional"] != true) && !admin {
            return Err(forbidden());
        }
        if !admin
            && ((own.is_some_and(|r| r["provisional"] != true)) || rows[idx]["role"] == "admin")
        {
            return Err(forbidden());
        }
        if password.try_exists().map_err(|_| failed())? {
            if admin {
                record(&mut rows[idx], "admin_link", name)
            } else {
                g.check(
                    &dir,
                    parse(c["ip"].clone())?,
                    p["password"].as_str().unwrap_or_default(),
                    now_ms() / 1000,
                )?
            }
        }
        for r in rows.iter_mut() {
            r["devices"]
                .as_array_mut()
                .ok_or_else(failed)?
                .retain(|d| d["id"] != dev)
        }
        rows[idx]["devices"].as_array_mut().ok_or_else(failed)?.push(json!({"id":dev,"name":name,"kind":if c["local"]==true{"host"}else{"paired"},"last_seen":now_ms()}));
        return Ok(json!({"profile":id}));
    }
    if matches!(m, "profile_set_child" | "profile_set_parents") && server && p["child"] == true {
        for profile in rows.iter_mut() {
            if let Some(parents) = profile["pending"]["parents"].as_array() {
                let mut parents = parents.clone();
                parents.retain(|v| v != &id);
                profile["pending"]["parents"] = json!(parents);
            }
            profile["parents"]
                .as_array_mut()
                .ok_or_else(failed)?
                .retain(|v| v != &id);
        }
    }
    let current = &mut rows[idx];
    let queued = matches!(
        m,
        "profile_set_role" | "profile_set_child" | "profile_set_parents"
    ) || (m == "profile_set_limits" && current["pending"].is_object());
    let r = if queued {
        if !current["pending"].is_object() {
            let mut values = json!({});
            for k in [
                "role",
                "child",
                "parents",
                "allow_unrated",
                "max_rating",
                "provisional",
            ] {
                values[k] = current[k].clone()
            }
            current["pending"] = values;
        }
        &mut current["pending"]
    } else {
        current
    };
    match m {
        "profile_set_visibility" if mine => {
            visibility(&p["visibility"])?;
            r["visibility"] = p["visibility"].clone()
        }
        "profile_set_notifications" if mine => {
            r["notify_requests"] = json!(p["notify_requests"].as_bool().ok_or_else(bad)?)
        }
        "profile_visibility_overview" if mine => return Ok(r["items"].clone()),
        "profile_item_visibility" if mine => {
            if !p["visibility"].is_null() {
                visibility(&p["visibility"])?
            }
            let kind = label(p, "kind")?;
            if !matches!(kind, "playlist" | "crate" | "book") {
                return Err(bad());
            }
            let default = r["visibility"].clone();
            let item = r["items"]
                .as_array_mut()
                .ok_or_else(failed)?
                .iter_mut()
                .find(|i| i["kind"] == kind && i["id"] == p["id"])
                .ok_or_else(bad)?;
            item["override"] = p["visibility"].clone();
            item["visibility"] = if p["visibility"].is_null() {
                default
            } else {
                p["visibility"].clone()
            };
        }
        "profile_set_role" if matches!(p["role"].as_str(), Some("admin" | "user")) => {
            r["child"] = json!(false);
            r["provisional"] = json!(false);
            r["parents"] = json!([]);
            r["max_rating"] = json!("adult");
            r["allow_unrated"] = json!(true);
            r["role"] = p["role"].clone()
        }
        "profile_set_child" | "profile_set_parents" => {
            let child = match p.get("child") {
                Some(v) => v.as_bool().ok_or_else(bad)?,
                None if m == "profile_set_parents" && r["child"] == true => true,
                _ => return Err(bad()),
            };
            if child && m == "profile_set_parents" {
                r["parents"] = p["parents"].clone()
            }
            if child && r["child"] != true {
                r["max_rating"] = json!("all");
                r["allow_unrated"] = json!(false);
                r["role"] = json!("user")
            } else if !child {
                r["parents"] = json!([])
            }
            if !child && r["child"] == true {
                r["max_rating"] = json!("adult");
                r["allow_unrated"] = json!(true);
            }
            r["provisional"] = json!(false);
            r["child"] = json!(child);
        }
        "profile_set_limits"
            if matches!(
                p["max_rating"].as_str(),
                Some("all" | "teen" | "explicit" | "adult")
            ) =>
        {
            r["max_rating"] = p["max_rating"].clone();
            r["allow_unrated"] = json!(p["allow_unrated"].as_bool().ok_or_else(bad)?)
        }
        "profile_set_password" | "profile_reset_password"
            if admin || (mine && m == "profile_set_password") =>
        {
            if m == "profile_reset_password" || p.get("password") == Some(&Value::Null) {
                if password.try_exists().map_err(|_| failed())? {
                    std::fs::remove_file(password).map_err(|_| failed())?
                }
                if admin {
                    record(r, "password_reset", name)
                }
            } else {
                std::fs::create_dir_all(&dir).map_err(|_| failed())?;
                access::Guard::set(&dir, p["password"].as_str().ok_or_else(bad)?)?
            }
        }
        "profile_unlink" if admin || (mine && r["child"] != true) => {
            let d = label(p, "device")?;
            r["devices"]
                .as_array_mut()
                .ok_or_else(failed)?
                .retain(|v| v["id"] != d)
        }
        "profile_rename" if mine || admin => {
            let n = label(p, "name")?;
            r["name"] = json!(n);
            r["avatar_letter"] = json!(n.chars().next())
        }
        "profile_remove" if server => {
            rows.remove(idx);
            for r in rows {
                r["parents"]
                    .as_array_mut()
                    .ok_or_else(failed)?
                    .retain(|v| v != &id)
            }
        }
        _ => return Err(forbidden()),
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn profile_deadlines_cover_server_calls_without_extending_internal_dispatch() {
        let manifest = Remote::default().manifest();
        let deadline = |name: &str| {
            manifest
                .methods
                .iter()
                .find(|s| s.name == name)
                .unwrap()
                .timeout_ms
        };
        for name in ["profiles", "profile_create", "profile_link"] {
            assert!(deadline(name) > 130_000);
        }
        assert_eq!(deadline("profile_dispatch"), 5000);
    }

    #[tokio::test]
    async fn new_controllers_are_restricted_until_admin_unlock() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = std::sync::Arc::new(FakeCore::default())
            .ctx("remote".parse().unwrap(), dir.path().into());
        let mut guard = access::Guard::default();
        let mut send = |dev: &str, m: &str, admin: bool| {
            dispatch(
                &ctx,
                &mut guard,
                &json!({"method":m,"device":dev,"params":{},"admin":admin}),
            )
        };
        for dev in ["first", "second"] {
            send(dev, "restrict_pair", false).unwrap();
            let identity = send(dev, "identity", false).unwrap();
            assert_eq!(identity["limits"]["max_rating"], "all");
            assert_eq!(identity["limits"]["allow_unrated"], false);
        }
        assert!(send("first", "unlock_pair", false).is_err());
        send("first", "unlock_pair", true).unwrap();
        let full = send("first", "identity", false).unwrap();
        assert_eq!(full["limits"]["max_rating"], "adult");
        assert_eq!(full["limits"]["admin"], true);
        assert_eq!(
            send("first", "admin_authority", false).unwrap(),
            json!({"linked":true,"admin":true,"configured":true})
        );
        assert_eq!(
            send("second", "admin_authority", true).unwrap()["admin"],
            false
        );
        assert_eq!(
            send("second", "identity", false).unwrap()["limits"]["max_rating"],
            "all"
        );
    }
    #[tokio::test]
    async fn authority_follows_the_profile_after_manual_demotion() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = std::sync::Arc::new(FakeCore::default())
            .ctx("remote".parse().unwrap(), dir.path().into());
        let mut guard = access::Guard::default();
        let mut send = |m: &str, admin: bool, local: bool, params: Value| {
            dispatch(
                &ctx,
                &mut guard,
                &json!({"device":"one","method":m,"admin":admin,"local":local,"server":local,"params":params}),
            )
        };
        assert_eq!(
            send("admin_authority", true, false, json!({"admin":true})).unwrap(),
            json!({"linked":false,"configured":false,"admin":false})
        );
        send("restrict_pair", false, false, json!({})).unwrap();
        send("profile_set_child", true, true, json!({"child":true})).unwrap();
        send("handshake", false, false, json!({})).unwrap();
        assert!(send("unlock_pair", false, false, json!({"admin":true})).is_err());
        send("unlock_pair", true, false, json!({})).unwrap();
        assert_eq!(
            send("admin_authority", false, false, json!({})).unwrap()["admin"],
            true
        );
        send("profile_set_role", true, true, json!({"role":"user"})).unwrap();
        assert_eq!(
            send("admin_authority", true, false, json!({})).unwrap()["admin"],
            false
        );
        send("handshake", false, false, json!({})).unwrap();
        assert_eq!(
            send("identity", true, false, json!({})).unwrap()["limits"]["allow_unrated"],
            true
        );
        assert!(
            send(
                "profile_set_role",
                true,
                false,
                json!({"role":"admin","server":true})
            )
            .is_err()
        );
        send("profile_set_child", true, true, json!({"child":true})).unwrap();
        send("handshake", false, false, json!({})).unwrap();
        assert_eq!(
            send("identity", false, false, json!({})).unwrap()["limits"]["max_rating"],
            "all"
        );
    }
    #[tokio::test]
    async fn device_identity_privacy_and_child_limits_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("remote".parse().unwrap(), dir.path().into());
        let mut g = access::Guard::default();
        assert!(
            handle(
                &ctx,
                &mut g,
                &Origin::LocalUi,
                "profile_dispatch",
                json!({"server":true})
            )
            .await
            .is_err()
        );
        let unlocked = std::cell::Cell::new(false);
        let mut send = |device: &str, method: &str, params: Value| {
            dispatch(
                &ctx,
                &mut g,
                &json!({"device":device,"name":device,"ip":"127.0.0.1","method":method,"params":params,"local":device=="host","server":device=="host","admin":device=="host" || (device=="other" && unlocked.get())}),
            )
        };
        let kid = send("host", "profile_create", json!({"name":"Kid","child":true})).unwrap()["id"]
            .clone();
        let adult = send("host", "profile_create", json!({"name":"Parent"})).unwrap()["id"].clone();
        assert!(send("unknown", "identity", json!({})).is_err());
        assert_eq!(
            send("phone", "profile_capabilities", json!({"admin":true})).unwrap()["manage_children"],
            false
        );
        send("phone", "profile_link", json!({"profile":kid})).unwrap();
        assert!(send("phone", "profile_link", json!({"profile":adult})).is_err());
        assert!(send("phone", "profile_unlink", json!({"device":"phone"})).is_err());
        send(
            "phone",
            "profile_set_visibility",
            json!({"visibility":"private"}),
        )
        .unwrap();
        assert!(
            send(
                "phone",
                "profile_set_limits",
                json!({"profile":kid,"max_rating":"adult","allow_unrated":true,"server":true})
            )
            .is_err()
        );
        assert_eq!(
            send("phone", "identity", json!({})).unwrap()["limits"]["max_rating"],
            "all"
        );
        assert!(send("other", "profile_link", json!({"profile":adult})).is_err());
        unlocked.set(true);
        send("other", "profile_link", json!({"profile":adult})).unwrap();
        unlocked.set(false);
        send("phone", "handshake", json!({})).unwrap();
        assert!(send("other", "identity", json!({"as_profile":kid})).is_err());
        send(
            "host",
            "profile_set_parents",
            json!({"profile":kid,"parents":[adult]}),
        )
        .unwrap();
        send("phone", "handshake", json!({})).unwrap();
        let view = send("other", "identity", json!({"as_profile":kid})).unwrap();
        assert_eq!(view["profile"], adult);
        assert_eq!(view["view_profile"], kid);
        assert!(send("other", "profile_reset_password", json!({"profile":kid})).is_err());
        send(
            "phone",
            "profile_set_password",
            json!({"password":"test-only"}),
        )
        .unwrap();
        assert!(
            send(
                "unknown",
                "profile_link",
                json!({"profile":kid,"password":"wrong!"})
            )
            .is_err()
        );
        send(
            "new",
            "profile_link",
            json!({"profile":kid,"password":"test-only"}),
        )
        .unwrap();
        send("host", "profile_reset_password", json!({"profile":kid})).unwrap();
        let result = send("phone", "profiles", json!({})).unwrap();
        assert_eq!(result[0]["devices"].as_array().unwrap().len(), 2);
        assert!(!result.to_string().contains("test-only"));
        assert_eq!(result[0]["this_device"], true);
        assert_eq!(result[0]["manage"], false);
        assert_eq!(
            send("host", "profiles", json!({})).unwrap()[0]["manage"],
            true
        );
        send(
            "host",
            "profile_set_parents",
            json!({"profile":kid,"child":false,"parents":[adult]}),
        )
        .unwrap();
        send("phone", "handshake", json!({})).unwrap();
        assert!(send("other", "identity", json!({"as_profile":kid})).is_err());
        send(
            "host",
            "profile_set_parents",
            json!({"profile":kid,"child":true,"parents":[adult]}),
        )
        .unwrap();
        send(
            "host",
            "profile_set_limits",
            json!({"profile":kid,"max_rating":"teen","allow_unrated":false}),
        )
        .unwrap();
        send(
            "host",
            "profile_set_parents",
            json!({"profile":kid,"child":true,"parents":[adult]}),
        )
        .unwrap();
        send("phone", "handshake", json!({})).unwrap();
        assert_eq!(
            send("phone", "identity", json!({})).unwrap()["limits"]["max_rating"],
            "teen"
        );
        send("host", "profile_remove", json!({"profile":kid})).unwrap();
        assert_eq!(
            send("host", "profiles", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
