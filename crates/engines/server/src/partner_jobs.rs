//! Copy tasks pull only, and recheck the partner before each chunk.
use super::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
type Shared = Arc<Mutex<TransferJob>>;

#[derive(Default)]
pub(super) struct Jobs {
    active: BTreeMap<u32, (Shared, JoinHandle<()>)>,
}
impl Drop for Jobs {
    fn drop(&mut self) {
        for (_, task) in self.active.values() {
            task.abort();
        }
    }
}
fn done(j: &TransferJob) -> bool {
    matches!(j.state.as_str(), "done" | "cancelled" | "failed")
}
fn change(shared: &Shared, op: impl FnOnce(&mut TransferJob)) -> Result<TransferJob> {
    let mut j = shared.lock().map_err(|_| failed())?;
    if !done(&j) {
        op(&mut j);
        j.updated_at = now() * 1000;
    }
    Ok(j.clone())
}
fn notify(ctx: &Ctx, j: &TransferJob) {
    ctx.announce("server.job", j);
    let state = match j.state.as_str() {
        "done" => "finished",
        "cancelled" => "canceled",
        s => s,
    };
    ctx.announce("server.copy",json!({"partner":j.from,"job":j.job,"done":j.songs_done,"total":j.songs_total,"bytes":j.bytes_done,"state":state,"message":j.message}));
}
fn in_window(start: &str, end: &str, clock: &str) -> bool {
    if start < end {
        start <= clock && clock < end
    } else {
        clock >= start || clock < end
    }
}
fn local_clock() -> Result<String> {
    rusqlite::Connection::open_in_memory()
        .and_then(|db| {
            db.query_row("SELECT strftime('%H:%M','now','localtime')", [], |r| {
                r.get(0)
            })
        })
        .map_err(|_| failed())
}
impl Jobs {
    pub(super) fn snapshot(&self, id: u32) -> Result<TransferJob> {
        let (job, _) = self.active.get(&id).ok_or_else(bad)?;
        let value = job.lock().map_err(|_| failed())?.clone();
        if !done(&value) {
            return Err(bad());
        }
        Ok(value)
    }
    pub(super) fn recover(&mut self, ctx: &Ctx) -> Result<()> {
        for saved in partner_recovery::recover(ctx)? {
            let job = saved.job;
            if self
                .launch(ctx, saved.request, saved.mirror, Some((job, saved.paused)))
                .is_err()
            {
                partner_recovery::discard(ctx, job)?;
            }
        }
        Ok(())
    }
    pub(super) fn cancel_mirror(&self, ctx: &Ctx, id: &str) {
        for (shared, _) in self.active.values() {
            let _ = change(shared, |j| {
                if j.kind == "mirror" && j.from == id {
                    j.state = "cancelled".into();
                    let _ = partner_recovery::discard(ctx, j.job);
                }
            });
        }
    }
    pub(super) fn cancel_partner(&self, ctx: &Ctx, id: &str) {
        for (shared, _) in self.active.values() {
            let _ = change(shared, |j| {
                if j.from == id {
                    j.state = "cancelled".into();
                    let _ = partner_recovery::discard(ctx, j.job);
                }
            });
        }
    }
    pub(super) fn call(&mut self, ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
        match m {
            "jobs" => Ok(json!(
                self.active
                    .values()
                    .map(|(j, _)| j.lock().unwrap_or_else(|e| e.into_inner()).clone())
                    .collect::<Vec<_>>()
            )),
            "copy" => self.start(ctx, p, false),
            _ => {
                let id: u32 = parse(p["job"].clone())?;
                let (j, _) = self.active.get(&id).ok_or_else(bad)?;
                let action = m
                    .strip_prefix("copy_")
                    .or_else(|| p["action"].as_str())
                    .ok_or_else(bad)?;
                if !matches!(action, "pause" | "resume" | "cancel") {
                    return Err(bad());
                }
                if action == "cancel" {
                    partner_recovery::discard(ctx, id)?;
                } else {
                    partner_recovery::pause(ctx, id, action == "pause")?;
                }
                let value = change(j, |j| match action {
                    "pause" => j.state = "paused".into(),
                    "resume" if j.state == "paused" => j.state = "running".into(),
                    "cancel" => j.state = "cancelled".into(),
                    _ => {}
                })?;
                Ok(json!(value))
            }
        }
    }
    pub(super) fn start(&mut self, ctx: &Ctx, p: Value, mirror: bool) -> Result<Value> {
        self.launch(ctx, p, mirror, None)
    }
    fn launch(
        &mut self,
        ctx: &Ctx,
        p: Value,
        mirror: bool,
        saved: Option<(u32, bool)>,
    ) -> Result<Value> {
        let (id, scope) = partner_plan::selection(&p)?;
        let cfg = ctx.settings().get();
        let row = &cfg["partners"][id];
        if row["sharing"] != "on" {
            return Err(denied());
        }
        if self
            .active
            .values()
            .any(|(j, _)| j.lock().is_ok_and(|j| !done(&j) && j.from == id))
        {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "This partner already has a copy running.",
            ));
        }
        if self.active.len() >= 100 {
            let key = self
                .active
                .iter()
                .find(|(_, (_, task))| task.is_finished())
                .map(|(i, _)| *i)
                .ok_or_else(failed)?;
            self.active.remove(&key);
        }
        let window = match p["schedule"].as_str() {
            Some("window") => true,
            None | Some("now") => false,
            _ => return Err(bad()),
        };
        let title = row["name"].as_str().ok_or_else(bad)?.to_owned();
        let (job, paused) = match saved {
            Some(pair) => pair,
            None => (
                partner_recovery::create(ctx, id, &scope, window, mirror, row)?,
                false,
            ),
        };
        let schedule = row["sync"].clone();
        let j = TransferJob {
            job,
            kind: if mirror { "mirror" } else { "copy" }.into(),
            from: id.into(),
            to: discovery::name(ctx),
            title,
            state: if paused { "paused" } else { "queued" }.into(),
            songs_done: 0,
            songs_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            rate_bps: 0,
            eta_s: None,
            sources: vec![],
            message: None,
            started_at: now() * 1000,
            updated_at: now() * 1000,
        };
        let shared = Arc::new(Mutex::new(j));
        let entry = shared.clone();
        let ctx = ctx.clone();
        let id = id.to_owned();
        let task = tokio::spawn(async move {
            let mut worker = Worker {
                shared,
                ctx,
                id,
                window,
                checkpoint: None,
                announced: Instant::now() - Duration::from_secs(1),
            };
            let result = worker.run(p).await;
            let _ = partner_recovery::discard(&worker.ctx, job);
            let _ = change(&worker.shared, |j| {
                j.state = if result.is_ok() { "done" } else { "failed" }.into();
                if let Err(e) = result {
                    j.message = Some(e.message);
                }
                j.rate_bps = 0;
                j.eta_s = None;
            });
            let _ = worker
                .ctx
                .ask(
                    "server",
                    "partner_tick",
                    json!({"finished":job,"schedule":schedule}),
                )
                .await;
            tokio::time::sleep(
                Duration::from_millis(500).saturating_sub(worker.announced.elapsed()),
            )
            .await;
            if let Ok(job) = worker.shared.lock() {
                notify(&worker.ctx, &job);
            }
        });
        self.active.insert(job, (entry, task));
        Ok(json!({"job":job}))
    }
}
pub(super) struct Worker {
    shared: Shared,
    ctx: Ctx,
    id: String,
    window: bool,
    pub(super) checkpoint: Option<u32>,
    announced: Instant,
}
impl Worker {
    #[cfg(test)]
    pub(super) fn staged_test_worker(ctx: &Ctx) -> Self {
        let mut jobs = Jobs::default();
        let reply = jobs
            .start(ctx, json!({"from":"peer","songs":["fixture"]}), false)
            .unwrap();
        let job = reply["job"].as_u64().unwrap() as u32;
        let (shared, task) = jobs.active.remove(&job).unwrap();
        task.abort();
        Self {
            shared,
            ctx: ctx.clone(),
            id: "peer".into(),
            window: false,
            checkpoint: Some(job),
            announced: Instant::now(),
        }
    }
    fn update(&mut self, op: impl FnOnce(&mut TransferJob)) -> Result<()> {
        let j = change(&self.shared, op)?;
        if self.announced.elapsed() >= Duration::from_millis(500) {
            notify(&self.ctx, &j);
            self.announced = Instant::now();
        }
        Ok(())
    }
    pub(super) async fn ready(&mut self) -> Result<Value> {
        loop {
            let cfg = self.ctx.settings().get();
            let row = &cfg["partners"][&self.id];
            if row["sharing"] != "on" {
                return Err(denied());
            }
            let in_time = if self.window {
                let window = &row["sync"]["window"];
                in_window(
                    window["start"].as_str().ok_or_else(bad)?,
                    window["end"].as_str().ok_or_else(bad)?,
                    &local_clock()?,
                )
            } else {
                true
            };
            self.update(|j| {
                if j.state != "paused" {
                    j.state = if in_time { "running" } else { "waiting_window" }.into();
                }
            })?;
            let state = self.shared.lock().map_err(|_| failed())?.state.clone();
            match state.as_str() {
                "cancelled" => return Err(denied()),
                "paused" | "waiting_window" => tokio::time::sleep(Duration::from_millis(500)).await,
                _ => return Ok(row.clone()),
            }
        }
    }
    pub(super) fn verifying(&mut self) -> Result<()> {
        self.update(|job| {
            if job.state == "running" {
                job.state = "verifying".into();
            }
        })
    }
    pub(super) fn progress(&mut self, id: &str, name: &str, bytes: u64) -> Result<()> {
        self.update(|j| {
            j.bytes_done += bytes;
            j.rate_bps = j.bytes_done / now().saturating_sub(j.started_at / 1000).max(1);
            j.eta_s = j
                .bytes_total
                .saturating_sub(j.bytes_done)
                .checked_div(j.rate_bps);
            if let Some(s) = j.sources.iter_mut().find(|s| s.partner == id) {
                s.bytes += bytes;
            } else {
                j.sources.push(JobSource {
                    partner: id.into(),
                    name: name.into(),
                    bytes,
                })
            }
        })
    }
    async fn run(&mut self, p: Value) -> Result<()> {
        self.ready().await?;
        let (summary, files) = partner_plan::plan(&self.ctx, p).await?;
        if !summary.fits {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "The copy exceeds available space or the partner limit.",
            ));
        }
        self.update(|j| {
            j.songs_total = summary.songs;
            j.bytes_total = summary.bytes;
        })?;
        let ctx = self.ctx.clone();
        let id = self.id.clone();
        for (song, hash, size) in files {
            self.ready().await?;
            let meta = partner::request(&ctx, &id, "song_meta", json!({"id":song})).await?;
            let track = partner_send::Track {
                song,
                hash,
                size,
                title: parse(meta["title"].clone())?,
                ext: parse(meta["ext"].clone())?,
            };
            let job = self.shared.lock().map_err(|_| failed())?.job;
            self.checkpoint = (meta["public"] == true).then_some(job);
            if self.checkpoint.is_none() {
                partner_recovery::clear(&ctx, job)?;
            }
            partner_send::fetch(&ctx, &id, &track, Some(self)).await?;
            partner_recovery::clear(&ctx, job)?;
            self.update(|j| j.songs_done += 1)?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn explicit_jobs_accept_both_control_contracts_and_cancel_on_unpair() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), tmp.path().into());
        ctx.settings()
            .set(json!({"partners":{"p":{"name":"Peer","sharing":"on"}}}))
            .unwrap();
        let mut jobs = Jobs::default();
        let query = json!({"partner":"p","scope":{"playlists":["one"]}});
        let job = jobs.call(&ctx, "copy", query.clone()).unwrap();
        assert!(jobs.call(&ctx, "copy", query).is_err());
        assert_eq!(
            jobs.call(&ctx, "copy_pause", job.clone()).unwrap()["state"],
            "paused"
        );
        assert_eq!(
            jobs.call(
                &ctx,
                "job_control",
                json!({"job":job["job"],"action":"resume"})
            )
            .unwrap()["state"],
            "running"
        );
        jobs.cancel_partner(&ctx, "p");
        assert_eq!(
            jobs.call(&ctx, "jobs", json!({})).unwrap()[0]["state"],
            "cancelled"
        );
        assert_eq!(
            jobs.call(&ctx, "copy_resume", job).unwrap()["state"],
            "cancelled"
        );
    }
    #[test]
    fn windows_cross_midnight() {
        assert!(in_window("23:00", "04:00", "00:15"));
        assert!(!in_window("23:00", "04:00", "04:00"));
        assert!(in_window("10:00", "12:00", "10:00"));
    }
}
