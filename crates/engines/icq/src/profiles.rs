use super::*;
pub(crate) const METHODS: &[&str] = &[
    "profiles",
    "profile_dispatch",
    "profile_capabilities",
    "profile_create",
    "profile_link",
    "profile_answer_link",
    "profile_unlink",
    "profile_set_parents",
    "profile_set_child",
    "profile_set_limits",
    "profile_set_role",
    "profile_set_visibility",
    "profile_set_password",
    "profile_reset_password",
    "device_rename",
    "profile_rename",
    "profile_remove",
    "profile_item_visibility",
    "profile_visibility_overview",
    "profile_set_notifications",
    "profile_mood",
    "requests",
    "share_items",
    "share_grant",
    "share_decline",
    "share_revoke",
    "share_request",
    "share_delete_station",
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
            json!({"method":m,"params":p,"device":"host","local":true,"admin":true,"installer":true,"server":response["server"],"name":response["name"],"ip":"127.0.0.1"})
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
    assign_uins(&mut rows);
    let result = apply(ctx, g, c, &mut rows)?;
    if rows != old {
        std::fs::create_dir_all(ctx.data_dir()).map_err(|_| failed())?;
        atomic(
            &ctx.data_dir(),
            "household.json",
            &serde_json::to_vec(&rows).map_err(|_| failed())?,
        )?;
        ctx.announce("icq.profiles", json!({}));
    }
    Ok(result)
}
// Server-local public identifiers. Device authentication still uses the existing profile binding.
fn assign_uins(rows: &mut [Value]) {
    let mut used: std::collections::HashSet<_> = rows
        .iter()
        .filter_map(|r| r["uin"].as_str().map(str::to_owned))
        .collect();
    for row in rows
        .iter_mut()
        .filter(|r| r["provisional"] != true && r["uin"].is_null())
    {
        loop {
            let number = format!("{:07}", rand::random::<u32>() % 10_000_000);
            if used.insert(number.clone()) {
                row["uin"] = json!(number);
                row["uin_generated"] = json!(true);
                break;
            }
        }
    }
}

fn cancel_links(rows: &mut [Value], dev: &str) {
    for row in rows {
        if let Some(requests) = row.get_mut("links").and_then(Value::as_array_mut) {
            requests.retain(|v| v["device"] != dev);
        }
    }
}
// An orphaned admin profile still needs an admin to authorize access.
fn needs_approver(row: &Value) -> bool {
    row["role"] == "admin" || row["devices"].as_array().is_none_or(|d| !d.is_empty())
}

fn bind_device(rows: &mut [Value], idx: usize, dev: &str, name: &str, local: bool) -> Result<()> {
    if rows.iter().enumerate().any(|(i, r)| {
        i != idx
            && r["super_admin"] == true
            && owns(r, dev)
            && r["devices"].as_array().is_some_and(|d| d.len() == 1)
    }) {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Link a second device to the Super Admin account first.",
        ));
    }
    cancel_links(rows, dev);
    for row in rows.iter_mut() {
        row["devices"]
            .as_array_mut()
            .ok_or_else(failed)?
            .retain(|d| d["id"] != dev);
    }
    rows[idx]["devices"].as_array_mut().ok_or_else(failed)?.push(json!({"id":dev,"name":name,"kind":if local{"host"}else{"paired"},"last_seen":now_ms()}));
    record(&mut rows[idx], "linked", name);
    Ok(())
}

fn apply(ctx: &Ctx, g: &mut access::Guard, c: &Value, rows: &mut Vec<Value>) -> Result<Value> {
    let dev = label(c, "device")?;
    let m = label(c, "method")?;
    let p = &c["params"];
    let name = c["name"].as_str().unwrap_or("Device");
    let now = now_ms();
    for row in rows.iter_mut() {
        if let Some(requests) = row.get_mut("links").and_then(Value::as_array_mut) {
            requests.retain(|r| r["expires"].as_u64().unwrap_or_default() > now);
        }
    }
    // #337: changes used to wait in "pending" until the device reconnected. They now apply at
    // once; finish any that older versions left queued.
    for row in rows.iter_mut() {
        if let Value::Object(pending) = row["pending"].take() {
            for (k, v) in pending {
                row[k] = v;
            }
        }
        if let Some(o) = row.as_object_mut() {
            o.remove("pending");
        }
    }
    let own = rows.iter().find(|r| owns(r, dev));
    let me = own
        .and_then(|r| r["id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let server = c["server"] == true && c["local"] == true;
    if m == "handshake" {
        if let Some(idx) = rows.iter().position(|row| {
            row["links"].as_array().is_some_and(|links| {
                links
                    .iter()
                    .any(|r| r["device"] == dev && r["approved"] == true && r["from"] == me)
            })
        }) {
            let device_name = rows[idx]["links"]
                .as_array()
                .and_then(|links| links.iter().find(|r| r["device"] == dev))
                .and_then(|r| r["name"].as_str())
                .unwrap_or(name)
                .to_owned();
            bind_device(rows, idx, dev, &device_name, false)?;
        }
        if let Some(row) = rows.iter_mut().find(|r| owns(r, dev))
            && let Value::Object(pending) = row["pending"].take()
        {
            for (k, v) in pending {
                row[k] = v;
            }
        }
        return Ok(json!({"profile":rows.iter().find(|r|owns(r,dev)).map(|r|r["id"].clone())}));
    }
    let linked_admin = own.is_some_and(|r| {
        r["role"] == "admin" && r["child"] != true && r["pending"]["role"] != "user"
    });
    let configured = rows.iter().any(|r| r["super_admin"] == true);
    let installer = server && dev == "host" && c["installer"] == true;
    let owner = linked_admin && own.is_some_and(|r| r["super_admin"] == true);
    // Internal profile_dispatch only. Resolve everyone against one snapshot.
    if matches!(m, "icq_page" | "icq_recommend") {
        let actor = own
            .filter(|r| r["provisional"] != true && !me.is_empty())
            .ok_or_else(forbidden)?;
        if m == "icq_recommend" {
            if actor["child"] == true {
                return Err(forbidden());
            }
            let id = p["id"]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(bad)?;
            let on = p["on"].as_bool().ok_or_else(bad)?;
            let mut books = actor["recommendations"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            books.retain(|v| v != id);
            if on {
                if books.len() >= 100 {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Remove a recommendation first (100 maximum).",
                    ));
                }
                books.push(json!(id));
            }
            rows.iter_mut()
                .find(|r| owns(r, dev))
                .ok_or_else(forbidden)?["recommendations"] = json!(books);
            return Ok(json!({"on":on}));
        }
        let owner = label(p, "owner")?;
        let profile = rows
            .iter()
            .find(|r| {
                r["id"] == owner
                    && r["provisional"] != true
                    && (owner == me || r["visibility"] == "public")
            })
            .ok_or_else(forbidden)?;
        let books = profile["recommendations"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let items = shares::run(
            ctx,
            "share_items",
            &json!({"from_profile":owner}),
            &me,
            rows,
            false,
        )?;
        let lists: Vec<_> = items.as_array().ok_or_else(failed)?.iter()
            .filter(|i| i["visibility"] == "public" && i["can_copy"] == true && matches!(i["kind"].as_str(),Some("playlist"|"crate")))
            .map(|i| json!({"id":i["id"],"name":i["name"],"kind":i["kind"],"smart":i["smart"]==true})).collect();
        return Ok(json!({"lists":lists,"books":books}));
    }
    if m == "icq_roster" {
        let actor = own
            .filter(|r| r["provisional"] != true && !me.is_empty())
            .ok_or_else(forbidden)?;
        let profiles: Vec<_> = rows
            .iter()
            .filter(|r| {
                r["provisional"] != true
                    && (r["visibility"] != "unlisted"
                        || linked_admin
                        || why(r, &me, false).is_some()
                        || parent(actor, r["id"].as_str().unwrap_or_default()))
            })
            .map(|r| {
                json!({
                    "id":r["id"], "uin":r["uin"], "name":r["name"], "child":r["child"] == true,
                    "parents":r["parents"].as_array().cloned().unwrap_or_default(),
                    "admin":r["id"] == me && linked_admin,
                    "super_admin":r["id"] == me && owner,
                    "mine":parent(r,&me)
                })
            })
            .collect();
        return Ok(json!({"me":me,"profiles":profiles}));
    }
    if m == "admin_authority" {
        return Ok(
            json!({"linked":own.is_some(),"admin":linked_admin,"configured":!rows.is_empty()}),
        );
    }
    let admin = linked_admin
        || (!configured && c["admin"] == true && (c["local"] == true || own.is_none()));
    // The server itself, or a device whose admin session the server has unlocked and whose
    // profile is an admin: both may set roles and parental controls (#337).
    let child_device = own.is_some_and(|r| r["child"] == true && r["provisional"] != true);
    let steward = (server && (!configured || linked_admin)) || (c["admin"] == true && linked_admin);
    // Only the server engine can dispatch these operations. Neither is on the wire allowlist.
    if m == "restrict_pair" || m == "unlock_pair" {
        let unlock = m == "unlock_pair";
        if unlock && configured {
            return if linked_admin && c["admin"] == true {
                Ok(Value::Null)
            } else {
                Err(forbidden())
            };
        }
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
        return Ok(json!({"manage_children":steward,"create":true}));
    }
    if m == "profiles" {
        let mut list = vec![];
        for r in rows.iter() {
            let reason = why(r, &me, server);
            if !admin && reason.is_none() && r["visibility"] == "unlisted" {
                continue;
            }
            let mut out = json!({"devices":[],"manage":steward,"this_device":r["id"]==me,"me":r["id"]==me,"why":reason,"can_view":reason.is_some()});
            let protected = r["super_admin"] == true;
            out["can_install_owner"] = json!(
                installer
                    && !configured
                    && r["child"] != true
                    && r["provisional"] != true
                    && r["devices"].as_array().is_some_and(|d| !d.is_empty())
            );
            out["can_promote"] = json!(
                !protected
                    && (if configured {
                        owner && steward
                    } else {
                        steward
                    })
            );
            if protected || (configured && !owner && r["role"] == "admin") {
                out["manage"] = json!(false);
            }
            for k in [
                "super_admin",
                "id",
                "uin",
                "uin_generated",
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
            if !me.is_empty()
                && let Some(moods) = r["moods"].as_array()
            {
                out["mood_revision"] = r["mood_revision"].clone();
                out["moods"] = json!(
                    moods
                        .iter()
                        .filter(|v| r["id"] == me || v["shared"] == true)
                        .collect::<Vec<_>>()
                );
            }
            let bypass = admin && (!protected || owner);
            out["can_bypass"] = json!(bypass);
            for link in r["links"].as_array().into_iter().flatten() {
                if link["device"] == dev {
                    out["link_status"] = json!(if link["approved"] == true {
                        "approved"
                    } else {
                        "pending"
                    });
                }
                if (bypass || r["id"] == me) && link["approved"] != true {
                    if out["link_requests"].is_null() {
                        out["link_requests"] = json!([]);
                    }
                    out["link_requests"].as_array_mut().ok_or_else(failed)?.push(json!({"request":link["request"],"name":link["name"],"expires":link["expires"]}));
                }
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
            for device in out["devices"].as_array_mut().into_iter().flatten() {
                device["this"] = json!(device["id"] == dev);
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
            out["needs_approval"] = json!(
                !bypass && out["has_password"] == false && (child_device || needs_approver(r))
            );
            if out["needs_approval"] == false && out["link_status"] == "pending" {
                out.as_object_mut().unwrap().remove("link_status");
            }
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
    if matches!(m, "profile_create" | "profile_rename") && p.get("uin").is_some() {
        let number = p["uin"].as_str().unwrap_or_default();
        if number.len() != 7 || !number.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Choose exactly seven digits.",
            ));
        }
        if rows.iter().any(|r| r["uin"] == number) {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Account number taken. Choose another.",
            ));
        }
    }
    if m == "profile_create" {
        let n = label(p, "name")?.trim();
        let claim = !admin && own.is_some_and(|r| r["provisional"] == true);
        if n.is_empty()
            || rows
                .iter()
                .any(|r| r["name"] == n && !(claim && r["id"] == me))
        {
            return Err(bad());
        }
        if claim {
            cancel_links(rows, dev);
            let row = rows
                .iter_mut()
                .find(|r| owns(r, dev))
                .ok_or_else(forbidden)?;
            row["name"] = json!(n);
            row["avatar_letter"] = json!(n.chars().next());
            row["provisional"] = json!(false);
            row["uin"] = p["uin"].clone();
            assign_uins(rows);
            return Ok(json!({"id":me,"linked":true}));
        }
        if rows.len() >= 256 {
            return Err(bad());
        }
        let id = format!("{:032x}", rand::random::<u128>());
        let child = !admin || (server && p["child"] == true);
        rows.push(json!({"id":id,"name":n,"color":p["color"].as_str().unwrap_or("#00cfff"),"avatar_letter":n.chars().next(),"avatar":{"kind":"letter"},"visibility":"public","devices":[],"items":[],"share_requests":[],"role":"user","parents":[],"child":child,"max_rating":if child{"all"}else{"adult"},"allow_unrated":!child,"notify_requests":true,"badges":[]}));
        if installer && !configured && !child && rows.len() == 1 {
            rows[0]["super_admin"] = json!(true);
            rows[0]["role"] = json!("admin");
            bind_device(rows, 0, dev, name, true)?;
            record(&mut rows[0], "installer_owner", name);
        } else if !admin {
            let idx = rows.len() - 1;
            rows[idx]["visibility"] = json!("private");
            bind_device(rows, idx, dev, name, false)?;
        }
        rows.last_mut().ok_or_else(failed)?["uin"] = p["uin"].clone();
        assign_uins(rows);
        return Ok(json!({"id":id,"linked":!admin || owns(rows.last().ok_or_else(failed)?,dev)}));
    }
    let id = p["profile"]
        .as_str()
        .or_else(|| {
            if matches!(m, "profile_unlink" | "device_rename") {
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
    // Only the native server console can resolve an installation predating owner records.
    if m == "profile_set_role" && p["role"] == "super_admin" {
        if !installer
            || configured
            || rows[idx]["child"] == true
            || rows[idx]["provisional"] == true
            || rows[idx]["devices"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(forbidden());
        }
        let target = &mut rows[idx];
        target["super_admin"] = json!(true);
        target["role"] = json!("admin");
        target["links"] = json!([]);
        target["pending"] = Value::Null;
        record(target, "installer_owner", name);
        return Ok(Value::Null);
    }
    let protected = rows[idx]["super_admin"] == true;
    if protected
        && (matches!(
            m,
            "profile_set_role"
                | "profile_remove"
                | "profile_set_parents"
                | "profile_set_child"
                | "profile_set_limits"
        ) || (!owner && m != "profile_link"))
    {
        return Err(forbidden());
    }
    if configured
        && !owner
        && (m == "profile_set_role"
            || (rows[idx]["role"] == "admin" && !mine && m != "profile_link")
            || (rows[idx]["role"] == "admin"
                && matches!(
                    m,
                    "profile_set_child" | "profile_set_parents" | "profile_remove"
                )))
    {
        return Err(forbidden());
    }
    let admin = admin && (!protected || owner);
    let dir = ctx.data_dir().join(&id);
    let password = dir.join(PASSWORD_FILE);
    if matches!(
        m,
        "profile_set_limits" | "profile_set_child" | "profile_set_parents" | "profile_set_role"
    ) && !steward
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
    if m == "profile_answer_link" {
        if !mine && !admin {
            return Err(forbidden());
        }
        let request = label(p, "request")?;
        let allow = p["allow"].as_bool().ok_or_else(bad)?;
        let links = rows[idx]["links"].as_array_mut().ok_or_else(forbidden)?;
        let i = links
            .iter()
            .position(|r| r["request"] == request && r["device"] != dev && r["approved"] != true)
            .ok_or_else(forbidden)?;
        if allow {
            links[i]["approved"] = json!(true);
        } else {
            links.remove(i);
        }
        record(
            &mut rows[idx],
            if allow {
                "link_approved"
            } else {
                "link_denied"
            },
            name,
        );
        return Ok(Value::Null);
    }
    if m == "profile_link" {
        if mine {
            return Ok(json!({"profile":id}));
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
        } else if !admin && (child_device || needs_approver(&rows[idx])) {
            if let Some(existing) = rows[idx]["links"]
                .as_array()
                .and_then(|links| links.iter().find(|v| v["device"] == dev))
            {
                return Ok(
                    json!({"profile":id,"pending":true,"approved":existing["approved"]==true}),
                );
            }
            cancel_links(rows, dev);
            if rows[idx]["links"].is_null() {
                rows[idx]["links"] = json!([]);
            }
            let links = rows[idx]["links"].as_array_mut().ok_or_else(failed)?;
            if links.len() >= 64 {
                return Err(bad());
            }
            links.push(json!({"device":dev,"from":me,"name":name,"request":format!("{:032x}", rand::random::<u128>()),"expires":now+600_000,"approved":false}));
            return Ok(json!({"profile":id,"pending":true}));
        }
        bind_device(rows, idx, dev, name, c["local"] == true)?;
        return Ok(json!({"profile":id}));
    }
    if matches!(m, "profile_set_child" | "profile_set_parents") && steward && p["child"] == true {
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
    let r = current;
    match m {
        "profile_set_visibility" if mine => {
            visibility(&p["visibility"])?;
            r["visibility"] = p["visibility"].clone()
        }
        "profile_mood" if mine && r["provisional"] != true => {
            let name = p["name"]
                .as_str()
                .map(str::trim)
                .filter(|n| {
                    !n.is_empty() && n.chars().count() <= 40 && !n.chars().any(char::is_control)
                })
                .ok_or_else(bad)?;
            let mut moods = r["moods"].as_array().cloned().unwrap_or_default();
            let index = match moods.iter().position(|v| v["name"] == name) {
                Some(i) => i,
                None if moods.len() < 16 => {
                    moods.push(json!({"name":name,"shared":false,"skips":[]}));
                    moods.len() - 1
                }
                _ => return Err(bad()),
            };
            let mood = &mut moods[index];
            if let Some(shared) = p.get("shared") {
                mood["shared"] = json!(shared.as_bool().ok_or_else(bad)?);
            }
            if let Some(song) = p.get("song") {
                let id = song
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 256 && !v.chars().any(char::is_control))
                    .ok_or_else(bad)?;
                let skips = mood["skips"].as_array_mut().ok_or_else(bad)?;
                skips.retain(|v| v != id);
                skips.insert(0, json!(id));
                skips.truncate(64);
            }
            r["moods"] = json!(moods);
            r["mood_revision"] = json!(r["mood_revision"].as_u64().unwrap_or(0) + 1);
            return Ok(r["mood_revision"].clone());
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
            // Snapshot registration keeps the Library choice in original.
            // Clearing the ICQ override must agree with the next registration.
            let level = if !p["visibility"].is_null() {
                p["visibility"].clone()
            } else if item["device"].is_string() {
                visibility(&item["original"])?;
                item["original"].clone()
            } else {
                default
            };
            item["override"] = p["visibility"].clone();
            item["visibility"] = level.clone();
            if level != "unlisted"
                && let Some(requests) = r.get_mut("share_requests").and_then(Value::as_array_mut)
            {
                requests.retain(|request| request["kind"] != kind || request["id"] != p["id"]);
            }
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
            // A request made under the old password cannot authorize a later link.
            r["links"] = json!([]);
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
            if protected && r["devices"].as_array().is_none_or(|ds| ds.len() <= 1) {
                return Err(forbidden());
            }
            r["devices"]
                .as_array_mut()
                .ok_or_else(failed)?
                .retain(|v| v["id"] != d);
            cancel_links(rows, d);
        }
        "device_rename" if mine || admin => {
            let target = label(p, "device")?;
            let new_name = label(p, "name")?.trim();
            let linked = r["devices"]
                .as_array_mut()
                .ok_or_else(failed)?
                .iter_mut()
                .find(|d| d["id"] == target)
                .ok_or_else(forbidden)?;
            linked["name"] = json!(new_name);
        }
        "profile_rename" if mine || admin => {
            let n = label(p, "name")?;
            if let Some(number) = p.get("uin") {
                if r["uin_generated"] != true {
                    return Err(forbidden());
                }
                r["uin"] = number.clone();
                r["uin_generated"] = json!(false);
            }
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
    #[test]
    fn clearing_item_override_uses_latest_device_visibility_without_reopening_grants() {
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
        let mut profiles = vec![
            json!({"id":"a","visibility":"public","devices":[{"id":"phone"}]}),
            json!({"id":"b","visibility":"public","devices":[{"id":"other"}]}),
        ];
        let mut send = |device: &str, method: &str, params: Value| {
            apply(
                &ctx,
                &mut access::Guard::default(),
                &json!({"method":method,"device":device,"params":params}),
                &mut profiles,
            )
        };
        let snapshot = |level: &str| {
            json!({"device":"phone","snapshot":[
                {"id":"phone:mix","device":"phone","kind":"playlist","name":"Mix","visibility":level},
                {"id":"phone:set","device":"phone","kind":"crate","name":"Set","visibility":"public"}
            ]})
        };
        let change = |level: Value| json!({"kind":"playlist","id":"phone:mix","visibility":level});
        let query = json!({"from_profile":"a"});
        send("phone", "share_register", snapshot("unlisted")).unwrap();
        send("phone", "profile_item_visibility", change(json!("private"))).unwrap();
        send("phone", "share_register", snapshot("public")).unwrap();
        assert_eq!(
            send("other", "share_items", query.clone())
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let mut forged = change(Value::Null);
        forged["profile"] = json!("a");
        assert!(send("other", "profile_item_visibility", forged).is_err());
        send("phone", "profile_item_visibility", change(Value::Null)).unwrap();
        assert_eq!(
            send("other", "share_items", query.clone()).unwrap()[0]["visibility"],
            "public"
        );
        send("phone", "share_register", snapshot("unlisted")).unwrap();
        let request = send(
            "other",
            "share_request",
            json!({"from_profile":"a","id":"phone:mix","kind":"playlist"}),
        )
        .unwrap();
        send(
            "phone",
            "share_grant",
            json!({"request":request["request"]}),
        )
        .unwrap();
        send("phone", "profile_item_visibility", change(json!("private"))).unwrap();
        send("phone", "profile_item_visibility", change(Value::Null)).unwrap();
        let list = send("other", "share_items", query.clone()).unwrap();
        assert_eq!(
            list[0],
            json!({"id":"phone:mix","kind":"playlist","name":"Mix","requested":false})
        );
        assert_eq!(list[1]["visibility"], "public");
        send("phone", "share_register", snapshot("unlisted")).unwrap();
        assert_eq!(send("other", "share_items", query).unwrap(), list);
    }

    #[tokio::test]
    async fn installer_owns_roles_across_restart_and_host_changes() {
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
        let send = |dev: &str, m: &str, p: Value| {
            dispatch(
                &ctx,
                &mut access::Guard::default(),
                &json!({"method":m,"device":dev,"name":"Console","local":dev=="host","installer":dev=="host","server":dev=="host","admin":true,"params":p}),
            )
        };
        let dad = send("host", "profile_create", json!({"name":"Dad"})).unwrap()["id"].clone();
        let user = send("host", "profile_create", json!({"name":"Adult"})).unwrap()["id"].clone();
        assert_eq!(
            send("host", "profiles", json!({})).unwrap()[0]["super_admin"],
            true
        );
        assert!(
            send(
                "host",
                "profile_set_role",
                json!({"profile":dad,"role":"user"})
            )
            .is_err()
        );
        assert!(
            send(
                "host",
                "profile_set_role",
                json!({"profile":user,"role":"super_admin"})
            )
            .is_err()
        );
        send(
            "host",
            "profile_set_role",
            json!({"profile":user,"role":"admin"}),
        )
        .unwrap();
        assert!(send("host", "profile_link", json!({"profile":user})).is_err());
        let request = send("phone", "profile_link", json!({"profile":dad})).unwrap();
        assert_eq!(request["pending"], true);
        let req =
            send("host", "profiles", json!({})).unwrap()[0]["link_requests"][0]["request"].clone();
        send(
            "host",
            "profile_answer_link",
            json!({"profile":dad,"request":req,"allow":true}),
        )
        .unwrap();
        send("phone", "handshake", json!({})).unwrap();
        send("host", "profile_link", json!({"profile":user})).unwrap();
        assert!(send("host", "profile_remove", json!({"profile":dad})).is_err());
        assert!(send("host", "profile_reset_password", json!({"profile":dad})).is_err());
        assert!(send("guest", "unlock_pair", json!({})).is_err());
        let list = send("host", "profiles", json!({})).unwrap();
        assert_eq!(list[0]["super_admin"], true);
        assert_eq!(list[1]["role"], "admin");
        assert_ne!(list[1]["super_admin"], true);
    }

    #[tokio::test]
    async fn legacy_owner_requires_local_confirmation_and_survives_migration() {
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
        let mut rows = vec![
            json!({"id":"original","name":"Dad","devices":[{"id":"phone"}],"role":"admin","child":false}),
        ];
        let mut claim = |dev: &str, installer: bool| {
            apply(
                &ctx,
                &mut access::Guard::default(),
                &json!({"method":"profile_set_role","device":dev,"local":true,"server":true,"installer":installer,"admin":true,"params":{"profile":"original","role":"super_admin"}}),
                &mut rows,
            )
        };
        assert!(claim("phone", true).is_err());
        assert!(claim("host", false).is_err());
        claim("host", true).unwrap();
        let restored: Vec<Value> =
            serde_json::from_slice(&serde_json::to_vec(&rows).unwrap()).unwrap();
        assert_eq!(restored[0]["super_admin"], true);
        assert!(owns(&restored[0], "phone"));
    }

    #[test]
    fn account_numbers_survive_rename_and_device_changes() {
        let mut rows = [json!({"id":"one"}), json!({"id":"two"})];
        assign_uins(&mut rows);
        let number = rows[0]["uin"].as_str().unwrap().to_owned();
        assert_eq!(number.len(), 7);
        assert_ne!(rows[1]["uin"], number);
        rows[0]["name"] = json!("New name");
        rows[0]["devices"] = json!([{"id":"a"},{"id":"b"}]);
        assign_uins(&mut rows);
        assert_eq!(rows[0]["uin"], number);
    }

    #[tokio::test]
    async fn icq_roster_requires_a_real_link_and_ignores_claimed_identity() {
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
        let mut rows = vec![
            json!({"id":"kid","name":"Kid","devices":[{"id":"phone"}],"parents":["dad"],"child":true,"role":"admin"}),
            json!({"id":"dad","name":"Dad","devices":[{"id":"host"}],"role":"admin","super_admin":true}),
            json!({"id":"new","name":"New","devices":[{"id":"tablet"}],"provisional":true}),
        ];
        let mut read = |dev: &str| {
            apply(
                &ctx,
                &mut access::Guard::default(),
                &json!({"method":"icq_roster","device":dev,"admin":true,"params":{"as_profile":"dad"}}),
                &mut rows,
            )
        };
        assert!(read("tablet").is_err());
        assert!(read("guest").is_err());
        let kid = read("phone").unwrap();
        assert_eq!(kid["me"], "kid");
        assert_eq!(kid["profiles"].as_array().unwrap().len(), 2);
        assert_eq!(kid["profiles"][0]["admin"], false);
        let dad = read("host").unwrap();
        assert_eq!(dad["profiles"][0]["mine"], true);
        assert_eq!(dad["profiles"][1]["admin"], true);
        assert_eq!(dad["profiles"][1]["super_admin"], true);
        assert_eq!(kid["profiles"][1]["super_admin"], false);
        rows[1]["visibility"] = json!("public");
        rows[1]["items"] = json!([{"id":"host:a","kind":"playlist","name":"Music","visibility":"public"},{"id":"host:b","kind":"playlist","visibility":"private"}]);
        let book = "b".repeat(64);
        let mut page = |dev: &str, m: &str, on: bool| {
            apply(
                &ctx,
                &mut access::Guard::default(),
                &json!({"device":dev,"method":m,"params":{"owner":"dad","id":book,"on":on}}),
                &mut rows,
            )
        };
        assert!(page("guest", "icq_page", false).is_err());
        page("host", "icq_recommend", true).unwrap();
        let visible = page("phone", "icq_page", false).unwrap();
        assert_eq!(visible["books"], json!([book]));
        assert_eq!(visible["lists"].as_array().unwrap().len(), 1);
        page("host", "icq_recommend", false).unwrap();
        assert_eq!(
            page("phone", "icq_page", false).unwrap()["books"],
            json!([])
        );
    }

    #[tokio::test]
    async fn profile_deadlines_cover_server_calls_without_extending_internal_dispatch() {
        let manifest = crate::Icq::default().manifest();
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

    #[test]
    fn only_empty_regular_profiles_can_skip_passwordless_approval() {
        assert!(!needs_approver(&json!({"role":"user","devices":[]})));
        assert!(needs_approver(&json!({"role":"admin","devices":[]})));
        assert!(needs_approver(
            &json!({"role":"user","devices":[{"id":"one"}]})
        ));
    }

    #[tokio::test]
    async fn client_claims_restricted_profile_and_any_linked_device_can_answer_once() {
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
        let mut g = access::Guard::default();
        let mut send = |device: &str, method: &str, params: Value| {
            dispatch(
                &ctx,
                &mut g,
                &json!({"device":device,"name":device,"method":method,"params":params}),
            )
        };
        send("phone", "restrict_pair", json!({})).unwrap();
        let id = send(
            "phone",
            "profile_create",
            json!({"name":"Hiro","role":"admin","child":false}),
        )
        .unwrap()["id"]
            .clone();
        let rows = send("phone", "profiles", json!({})).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["name"], "Hiro");
        assert_eq!(rows[0]["role"], "user");
        assert_eq!(rows[0]["child"], true);
        assert_eq!(rows[0]["this_device"], true);
        assert_eq!(rows[0]["devices"][0]["this"], true);
        for (device, approver, allow) in [
            ("tablet", "phone", true),
            ("third", "tablet", false),
            ("third", "tablet", true),
        ] {
            let link = json!({"profile":id});
            send(device, "profile_link", link.clone()).unwrap();
            send(device, "profile_link", link).unwrap();
            let rows = send(approver, "profiles", json!({})).unwrap();
            assert_eq!(rows[0]["link_requests"].as_array().unwrap().len(), 1);
            let answer = json!({"profile":id,"request":rows[0]["link_requests"][0]["request"],"allow":allow});
            assert!(send(device, "profile_answer_link", answer.clone()).is_err());
            assert!(send("stranger", "profile_answer_link", answer.clone()).is_err());
            send(approver, "profile_answer_link", answer.clone()).unwrap();
            assert!(send(approver, "profile_answer_link", answer).is_err());
            assert_eq!(send(device, "profiles", json!({})).unwrap()[0]["me"], false);
            send(device, "handshake", json!({})).unwrap();
            assert_eq!(send(device, "profiles", json!({})).unwrap()[0]["me"], allow);
        }
    }

    #[tokio::test]
    async fn new_controllers_are_restricted_until_admin_unlock() {
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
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
    async fn unlocked_admin_device_manages_profiles_and_changes_apply_at_once() {
        // #337: Dad unlocks admin on his laptop (not the server). He sees manage controls,
        // sets Kenny's limits and Wife's role, and both take effect without a reconnect.
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
        let mut guard = access::Guard::default();
        let mut send = |device: &str, m: &str, admin: bool, params: Value| {
            dispatch(
                &ctx,
                &mut guard,
                &json!({"device":device,"name":device,"method":m,"admin":admin,"local":false,"server":false,"params":params}),
            )
        };
        send("laptop", "restrict_pair", false, json!({})).unwrap();
        send("laptop", "unlock_pair", true, json!({})).unwrap();
        send("kid", "restrict_pair", false, json!({})).unwrap();
        send("wife", "restrict_pair", false, json!({})).unwrap();
        let rows = send("laptop", "profiles", true, json!({})).unwrap();
        let rows = rows.as_array().unwrap();
        assert!(rows.iter().all(|r| r["manage"] == true));
        let id = |n: &str| {
            rows.iter().find(|r| r["name"] == n).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let (kid, wife) = (id("kid"), id("wife"));
        send(
            "laptop",
            "profile_set_limits",
            true,
            json!({"profile":kid,"max_rating":"teen","allow_unrated":false}),
        )
        .unwrap();
        send(
            "laptop",
            "profile_set_role",
            true,
            json!({"profile":wife,"role":"admin"}),
        )
        .unwrap();
        let rows = send("laptop", "profiles", true, json!({})).unwrap();
        let row = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap()
                .clone()
        };
        assert_eq!(row(&kid)["max_rating"], "teen");
        assert_eq!(row(&wife)["role"], "admin");
        assert!(row(&wife)["pending"].is_null());
        assert_eq!(
            send("wife", "admin_authority", false, json!({})).unwrap()["admin"],
            true
        );
        // Without an unlocked admin session the laptop can't change parental controls.
        assert!(
            send(
                "laptop",
                "profile_set_limits",
                false,
                json!({"profile":kid,"max_rating":"adult","allow_unrated":true})
            )
            .is_err()
        );
        assert!(
            send(
                "kid",
                "profile_set_role",
                false,
                json!({"profile":kid,"role":"admin"})
            )
            .is_err()
        );
        let rows = send("kid", "profiles", false, json!({})).unwrap();
        assert!(
            rows.as_array()
                .unwrap()
                .iter()
                .all(|r| r["manage"] == false)
        );
    }
    #[tokio::test]
    async fn authority_follows_the_profile_after_manual_demotion() {
        let dir = tempfile::tempdir().unwrap();
        let ctx =
            std::sync::Arc::new(FakeCore::default()).ctx("icq".parse().unwrap(), dir.path().into());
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
        let ctx = core.ctx("icq".parse().unwrap(), dir.path().into());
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
        let kid = send(
            "host",
            "profile_create",
            json!({"name":"Kid","child":true,"uin":"0123456"}),
        )
        .unwrap()["id"]
            .clone();
        for number in ["0123456", "123456", "12345678", "123456x"] {
            assert!(
                send(
                    "host",
                    "profile_create",
                    json!({"name":"Second","uin":number})
                )
                .is_err()
            );
        }
        let adult = send("host", "profile_create", json!({"name":"Parent"})).unwrap()["id"].clone();
        assert!(send("unknown", "identity", json!({})).is_err());
        assert_eq!(
            send("phone", "profile_capabilities", json!({"admin":true})).unwrap()["manage_children"],
            false
        );
        let request = send("phone", "profile_link", json!({"profile":kid})).unwrap();
        assert_eq!(request["profile"], kid);
        assert!(request.get("pending").is_none());
        send("phone", "handshake", json!({})).unwrap();
        assert_eq!(
            send("phone", "profile_link", json!({"profile":adult})).unwrap()["pending"],
            true
        );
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
        assert_eq!(
            send("other", "profile_link", json!({"profile":adult})).unwrap()["profile"],
            adult
        );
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
        assert_eq!(send("new", "profiles", json!({})).unwrap()[0]["me"], true);
        send("new", "handshake", json!({})).unwrap();
        let mood = json!({"profile":kid,"name":"Sing along","song":"one"});
        assert!(send("other", "profile_mood", mood.clone()).is_err());
        send("new", "profile_mood", mood).unwrap();
        assert_eq!(
            send("phone", "profiles", json!({})).unwrap()[0]["moods"][0]["skips"],
            json!(["one"])
        );
        assert_ne!(
            send("other", "profiles", json!({})).unwrap()[0]["moods"][0]["name"],
            "Sing along"
        );
        send(
            "phone",
            "profile_mood",
            json!({"name":"Sing along","shared":true}),
        )
        .unwrap();
        assert_eq!(
            send("other", "profiles", json!({})).unwrap()[0]["moods"][0]["name"],
            "Sing along"
        );
        send(
            "phone",
            "profile_mood",
            json!({"name":"Sing along","shared":false}),
        )
        .unwrap();
        assert_eq!(
            send("other", "profiles", json!({})).unwrap()[0]["moods"],
            json!([])
        );
        let change = json!({"profile":kid,"name":"Junior"});
        assert!(send("other", "profile_rename", change.clone()).is_err());
        send("new", "profile_rename", change).unwrap();
        assert_eq!(
            send("phone", "profiles", json!({})).unwrap()[0]["name"],
            "Junior"
        );
        let rename = |name: &str| json!({"device":"new","name":name});
        assert!(send("phone", "device_rename", rename("  ")).is_err());
        assert!(send("other", "device_rename", rename("Wrong")).is_err());
        send("host", "device_rename", rename("Bedroom")).unwrap();
        assert_eq!(
            send("phone", "profiles", json!({})).unwrap()[0]["devices"][1]["name"],
            "Bedroom"
        );
        send("phone", "device_rename", rename(" Pixel 7 ")).unwrap();
        send("new", "handshake", json!({})).unwrap();
        assert_eq!(
            send("new", "profiles", json!({})).unwrap()[0]["devices"][1]["name"],
            "Pixel 7"
        );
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
