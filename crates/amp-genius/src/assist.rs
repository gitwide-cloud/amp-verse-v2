use super::*;
use tokio::time::{Duration, Instant};

const LEASE: Duration = Duration::from_secs(120);

#[cfg(windows)]
fn idle() -> bool {
    #[repr(C)]
    struct Input {
        size: u32,
        tick: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetLastInputInfo(info: *mut Input) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
    }
    let mut input = Input {
        size: std::mem::size_of::<Input>() as u32,
        tick: 0,
    };
    // SAFETY: LASTINPUTINFO is two DWORDs and lives through the synchronous call.
    unsafe {
        GetLastInputInfo(&mut input) != 0 && GetTickCount().wrapping_sub(input.tick) >= 120_000
    }
}

#[cfg(not(windows))]
fn idle() -> bool {
    false
}

impl Genius {
    pub(super) fn assist(&mut self, caller: &str, p: &Value) -> Result<Value> {
        if caller == "genius" && self.role == Role::Desktop {
            if self.paused || !self.paired || self.live || !self.jobs.is_empty() || !idle() {
                return Ok(json!(false));
            }
            if let Some(id) = p["id"].as_str() {
                self.enqueue(vec![id.to_owned()], Priority::Normal)?;
                self.assisting = Some(id.to_owned());
            }
            return Ok(json!(true));
        }
        if caller != "server" || self.role != Role::Server {
            return Err(denied());
        }
        let now = Instant::now();
        if let Some(id) = p["returned"].as_str() {
            // Only accelerate verification. Library reads the locked NAS result itself.
            if self
                .checkout_backoff
                .get(id)
                .is_some_and(|entry| entry.0 == 0)
                && let Some(pos) = self.jobs.iter().position(|j| j.id == id)
                && pos > 0
            {
                self.checkout_backoff.remove(id);
                let job = self.jobs.remove(pos);
                let at = self
                    .jobs
                    .iter()
                    .skip(1)
                    .take_while(|j| !matches!(j.priority, Priority::Normal))
                    .count()
                    + 1;
                self.jobs.insert(at, job);
            }
            return Ok(json!(true));
        }
        let mut pending = self.jobs.iter().skip(1).rev().filter(|j| {
            j.stage == "quick"
                && matches!(j.priority, Priority::Normal)
                && !transfer::uploaded(&j.id)
                && self.checkout_backoff.get(&j.id).is_none_or(|b| b.1 <= now)
        });
        if let Some(ids) = p.get("ids") {
            let ids = ids.as_array().filter(|a| a.len() <= 5).ok_or_else(bad)?;
            let claimed: Vec<_> = pending
                .filter(|j| ids.iter().any(|id| id == &j.id))
                .map(|j| j.id.clone())
                .collect();
            // Keep jobs queued. The shared file lock is authoritative if a lease expires.
            for id in &claimed {
                self.checkout_backoff.insert(id.clone(), (0, now + LEASE));
            }
            return Ok(json!(claimed));
        }
        let ids: Vec<_> = pending
            .by_ref()
            .skip(self.offer_offset)
            .take(64)
            .map(|j| &j.id)
            .collect();
        self.offer_offset = if ids.len() == 64 {
            self.offer_offset + 64
        } else {
            0
        };
        Ok(json!(ids))
    }
}

pub(super) async fn poll(ctx: &Ctx, batch: &mut Vec<String>, expires: &mut Instant) -> Result<()> {
    let available = idle() && ctx.settings().get()["paired"] == true;
    if !available || Instant::now() >= *expires {
        batch.clear();
    }
    if !available || ask(ctx, "genius", "assist", json!({})).await? != true {
        return Ok(());
    }
    if !matches!(
        ask(ctx, "player", "state", json!({})).await?["state"].as_str(),
        Some("paused" | "stopped")
    ) {
        return Ok(());
    }
    if batch.is_empty() {
        let offered: Vec<String> = parse(forward(ctx, "assist", json!({})).await?)?;
        if offered.is_empty() || offered.len() > 64 {
            return Ok(());
        }
        let present: Vec<bool> = parse(
            ask(
                ctx,
                "library",
                "has_songs",
                json!({"ids":offered,"assist":true}),
            )
            .await?,
        )?;
        let ids: Vec<_> = offered
            .into_iter()
            .zip(present)
            .filter_map(|(id, yes)| yes.then_some(id))
            .take(5)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        *expires = Instant::now() + LEASE;
        let claimed: Vec<String> = parse(forward(ctx, "assist", json!({"ids":ids})).await?)?;
        batch.extend(ids.into_iter().filter(|id| claimed.contains(id)));
    }
    if let Some(id) = batch.last()
        && Instant::now() < *expires
        && ask(ctx, "genius", "assist", json!({"id":id})).await? == true
    {
        batch.pop();
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn assist_leaves_active_and_priority_work_and_recovers_expired_jobs() {
    let mut g = Genius::new(Role::Server);
    g.enqueue(
        vec!["active".into(), "b".into(), "c".into()],
        Priority::Normal,
    )
    .unwrap();
    g.jobs[1].priority = Priority::Deck;
    let p = json!({"ids":["active","b","c","missing"]});
    assert!(g.assist("", &p).is_err());
    assert_eq!(g.assist("server", &p).unwrap(), json!(["c"]));
    assert_eq!(g.assist("server", &p).unwrap(), json!([]));
    g.checkout_backoff.get_mut("c").unwrap().1 = Instant::now();
    assert_eq!(g.assist("server", &p).unwrap(), json!(["c"]));
    g.assist("server", &json!({"returned":"c"})).unwrap();
    assert!(!g.checkout_backoff.contains_key("c"));
    assert_eq!(g.jobs[0].id, "active");
    assert_eq!(g.jobs[1].id, "b");
    assert_eq!(g.jobs.len(), 3);
}
