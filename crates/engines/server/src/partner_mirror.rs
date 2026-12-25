//! Only explicit schedules produce mirror jobs. The next due instant is
//! persisted after completion so a restart can retry interrupted transfers.
use super::*;

pub(super) struct Timer(tokio::task::JoinHandle<()>);
impl Drop for Timer {
    fn drop(&mut self) {
        self.0.abort();
    }
}
pub(super) fn timer(ctx: Ctx) -> Timer {
    Timer(tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            let cfg = ctx.settings().get();
            if cfg["partners"]
                .as_object()
                .is_some_and(|rows| rows.values().any(|row| scope(row).is_some()))
            {
                let _ = ctx.ask("server", "partner_tick", json!({})).await;
            }
        }
    }))
}
fn scope(row: &Value) -> Option<Value> {
    if row["sharing"] != "on" {
        return None;
    }
    let sync = &row["sync"];
    match sync["mode"].as_str()? {
        "all" => Some(json!({"all":true})),
        "playlists" => {
            let mut filter = json!({});
            for field in ["playlists", "folders"] {
                if sync[field].as_array().is_some_and(|v| !v.is_empty()) {
                    filter[field] = sync[field].clone();
                }
            }
            partner_plan::selection(&json!({"from":"mirror","scope":filter}))
                .ok()
                .map(|(_, s)| s)
        }
        _ => None,
    }
}
pub(super) fn changed(row: &mut Value, now_ms: u64) {
    row["stats"]["next_run"] = if scope(row).is_some() {
        json!(now_ms)
    } else {
        Value::Null
    };
}
pub(super) fn tick(
    ctx: &Ctx,
    jobs: &mut partner_jobs::Jobs,
    p: Value,
    now_ms: u64,
) -> Result<Value> {
    let mut cfg = ctx.settings().get();
    if let Some(job) = p["finished"].as_u64() {
        let job = jobs.snapshot(u32::try_from(job).map_err(|_| bad())?)?;
        let row = &mut cfg["partners"][&job.from];
        if !row.is_object() {
            return Ok(Value::Null);
        }
        let stats = &mut row["stats"];
        for (key, added) in [
            ("songs_copied", job.songs_done as u64),
            ("bytes_copied", job.bytes_done),
        ] {
            stats[key] = json!(
                stats[key]
                    .as_u64()
                    .unwrap_or_default()
                    .saturating_add(added)
            );
        }
        if job.kind == "mirror" && row["sync"] == p["schedule"] && scope(row).is_some() {
            let days = row["sync"]["every_days"]
                .as_u64()
                .filter(|d| (1..=60).contains(d))
                .ok_or_else(bad)?;
            let wait = if job.state == "failed" {
                900_000
            } else {
                days * 86_400_000
            };
            row["stats"]["last_run"] = json!(now_ms);
            row["stats"]["next_run"] = json!(now_ms.saturating_add(wait));
        }
        ctx.settings().set(cfg)?;
        ctx.announce("server.partners", json!({"id":job.from}));
        return Ok(Value::Null);
    }
    let Some(rows) = cfg["partners"].as_object() else {
        return Ok(Value::Null);
    };
    for (id, row) in rows {
        let Some(scope) = scope(row) else {
            continue;
        };
        if row["stats"]["next_run"]
            .as_u64()
            .is_some_and(|due| due > now_ms)
        {
            continue;
        }
        let p = json!({"partner":id,"scope":scope,"schedule":"window"});
        match jobs.start(ctx, p, true) {
            Ok(_) => {}
            Err(e) if e.code == ErrorCode::Busy => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partner_folder_mirror_never_widens_invalid_scope() {
        let id = "abc123abc123abc123abc123abc123ab";
        let mut row = json!({"sharing":"on","sync":{"mode":"playlists","folders":[id]}});
        assert_eq!(scope(&row), Some(json!({"folders":[id]})));
        row["sync"]["playlists"] = json!(["songs"]);
        assert_eq!(
            scope(&row),
            Some(json!({"folders":[id],"playlists":["songs"]}))
        );
        row["sync"]["folders"] = json!(["/not/a/folder/id"]);
        assert!(scope(&row).is_none());
    }
    #[tokio::test]
    async fn disabled_empty_paused_and_future_mirrors_never_expand_to_all() {
        let temp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), temp.path().into());
        let mut jobs = partner_jobs::Jobs::default();
        let mut cfg = json!({"partners":{"peer":{"name":"Remote","sharing":"on","sync":{"mode":"off","every_days":7,"playlists":[]},"stats":{}}}});
        for (mode, sharing) in [("off", "on"), ("playlists", "on"), ("all", "paused")] {
            cfg["partners"]["peer"]["sync"]["mode"] = json!(mode);
            cfg["partners"]["peer"]["sharing"] = json!(sharing);
            ctx.settings().set(cfg.clone()).unwrap();
            tick(&ctx, &mut jobs, json!({}), 100).unwrap();
            assert_eq!(jobs.call(&ctx, "jobs", json!({})).unwrap(), json!([]));
        }
        let row = &mut cfg["partners"]["peer"];
        row["sharing"] = json!("on");
        row["sync"]["mode"] = json!("playlists");
        row["sync"]["playlists"] = json!(["list"]);
        assert_eq!(scope(row), Some(json!({"playlists":["list"]})));
        changed(row, 200);
        ctx.settings().set(cfg.clone()).unwrap();
        tick(&ctx, &mut jobs, json!({}), 199).unwrap();
        assert_eq!(jobs.call(&ctx, "jobs", json!({})).unwrap(), json!([]));
        for _ in 0..2 {
            tick(&ctx, &mut jobs, json!({}), 200).unwrap();
        }
        let result = jobs.call(&ctx, "jobs", json!({})).unwrap();
        assert_eq!(result.as_array().unwrap().len(), 1);
        assert_eq!(result[0]["kind"], "mirror");
        let job = &result[0]["job"];
        jobs.call(&ctx, "copy_cancel", json!({"job":job})).unwrap();
        tick(
            &ctx,
            &mut jobs,
            json!({"finished":job,"schedule":cfg["partners"]["peer"]["sync"]}),
            300,
        )
        .unwrap();
        assert_eq!(
            ctx.settings().get()["partners"]["peer"]["stats"]["next_run"],
            300 + 7 * 86400000
        );
    }
}
