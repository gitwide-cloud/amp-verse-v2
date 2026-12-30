use super::*;

pub(super) fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// Notify only after the vault is updated. Never put credentials on the event bus.
// Avoid re-entering Server from within an incoming paired request.
pub(super) fn changed(ctx: &Ctx, role: Role) {
    let present = if role == Role::Desktop {
        ctx.settings().get()["server_has_key"].as_bool()
    } else {
        Some(vault::read(&ctx.data_dir(), role).is_some())
    };
    let payload = json!({"has_acoustid_key":present});
    let ctx = ctx.clone();
    tokio::spawn(async move {
        ctx.ask("server", "keys_changed", payload).await;
    });
}

pub(super) async fn exchange(ctx: &Ctx, p: &Value) -> Result<Value> {
    let mut s = ctx.settings().get();
    let dir = ctx.data_dir();
    let role = Role::Server;
    let key = vault::read(&dir, role);
    let enabled = s["share_keys"] != false;
    let updated = s["key_updated"].as_u64().unwrap_or_default();
    match p["op"].as_str() {
        Some("key_status") => {
            Ok(json!({"has_acoustid_key":key.is_some(),"enabled":enabled,"updated":updated}))
        }
        Some("shared_keys") if enabled => {
            Ok(json!({"acoustid":key,"from":p["name"],"updated":updated}))
        }
        Some("offer_key") if enabled && key.is_none() => {
            let incoming = p["acoustid"].as_str().ok_or_else(bad)?;
            vault::validate(ctx, incoming).await?;
            if vault::read(&dir, role).is_some() {
                return Err(denied());
            }
            vault::store(&dir, role, incoming, true)?;
            s["key_from"] = source(p, incoming);
            s["key_updated"] = json!(
                timestamp().max(
                    s["key_updated"]
                        .as_u64()
                        .unwrap_or_default()
                        .saturating_add(1)
                )
            );
            ctx.settings().set(s)?;
            changed(ctx, role);
            Ok(json!(true))
        }
        _ => Err(denied()),
    }
}
fn source(p: &Value, key: &str) -> Value {
    json!(
        p["from"]
            .as_str()
            .filter(|s| s.len() <= 192 && !s.contains(key) && !s.chars().any(char::is_control))
            .unwrap_or("Paired device")
    )
}

pub(super) async fn sync(ctx: &Ctx) -> Result<()> {
    let role = Role::Desktop;
    let dir = ctx.data_dir();
    let mut s = ctx.settings().get();
    let before = s.clone();
    let connected = s["paired"] == true && s["share_keys"] != false;
    let status = if connected {
        match ask(ctx, "server", "key_status", json!({})).await {
            Ok(v) => v,
            Err(e) if e.code == ErrorCode::Denied => Value::Null,
            Err(e) => return Err(e),
        }
    } else {
        Value::Null
    };
    s["server_has_key"] = json!(status["has_acoustid_key"].as_bool());
    s["key_admin"] = json!(status["admin"] == true);
    let granted = status["granted"] == true && status["enabled"] == true;
    s["key_grant"] = json!(granted);
    let mut updated = false;
    if let Some(own) = vault::slot(&dir, role, false) {
        if granted && status["has_acoustid_key"] == false && status["admin"] == true {
            ask(ctx, "server", "offer_key", json!({"acoustid":own})).await?;
            s["server_has_key"] = json!(true);
            updated = true;
        }
    } else if granted && status["has_acoustid_key"] == true {
        let revision = status["updated"].as_u64().unwrap_or_default();
        if revision != 0
            && s["shared_revision"] == revision
            && s["shared_pin"] == status["peer_pin"]
            && vault::slot(&dir, role, true).is_some()
        {
            if s != before {
                ctx.settings().set(s)?
            }
            return Ok(());
        }
        let reply = ask(ctx, "server", "shared_keys", json!({})).await?;
        let received = reply["acoustid"]
            .as_str()
            .filter(|k| {
                !k.is_empty()
                    && k.len() <= 256
                    && !k.chars().any(|c| c.is_whitespace() || c.is_control())
            })
            .ok_or_else(bad)?;
        if vault::slot(&dir, role, true).as_deref() != Some(received) {
            vault::store(&dir, role, received, true)?;
            updated = true;
        }
        s["key_from"] = source(&reply, received);
        s["shared_revision"] = json!(revision);
        s["shared_pin"] = status["peer_pin"].clone();
    } else if vault::slot(&dir, role, true).is_some() {
        vault::remove(&dir, role, true)?;
        s["key_from"] = Value::Null;
        updated = true;
    }
    if s != before {
        ctx.settings().set(s)?
    }
    if updated {
        changed(ctx, role)
    }
    Ok(())
}
pub(super) struct Watch(tokio::task::JoinHandle<()>);
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.abort()
    }
}
pub(super) fn watch(ctx: &Ctx) -> Watch {
    let ctx = ctx.clone();
    Watch(tokio::spawn(async move {
        // The paired transport is request/reply. Observe key changes without
        // placing key material on the ordinary sync pages.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        use tokio::time::{Duration, Instant};
        let mut sync_at = Instant::now();
        let mut expires = sync_at;
        let mut batch = Vec::new();
        let mut poll_at = sync_at;
        loop {
            if Instant::now() >= sync_at {
                if ctx.settings().get()["paired"] == true {
                    ctx.ask("genius", "key_sync", json!({})).await;
                }
                sync_at = Instant::now() + Duration::from_secs(60);
            }
            if Instant::now() >= poll_at {
                let _ = assist::poll(&ctx, &mut batch, &mut expires).await;
                poll_at =
                    Instant::now() + Duration::from_secs(if batch.is_empty() { 30 } else { 4 });
            }
            tokio::time::sleep_until(sync_at.min(poll_at)).await;
        }
    }))
}
