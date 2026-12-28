use super::{Ctx, Value, advisory_lookup, json, ok};
#[cfg(test)]
use super::{FakeCore, Outcome};
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default, serde::Serialize)]
struct Progress {
    checked: u64,
    applied: u64,
    unmatched: u64,
    errors: u64,
    running: bool,
}
#[derive(Default)]
pub(super) struct Job {
    task: Option<tokio::task::JoinHandle<()>>,
    progress: Arc<Mutex<Progress>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}
impl Job {
    pub fn status(&self) -> Value {
        json!({"enabled": self.task.as_ref().is_some_and(|t|!t.is_finished()), "progress":*self.progress.lock().unwrap()})
    }
    pub fn set(&mut self, ctx: &Ctx, enabled: bool) {
        if !enabled {
            *self = Self::default();
            return;
        }
        if self.task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let ctx = ctx.clone();
        let state = self.progress.clone();
        self.task = Some(tokio::spawn(async move {
            loop {
                *state.lock().unwrap() = Progress {
                    running: true,
                    ..Default::default()
                };
                if run(&ctx, &state).await.is_err() {
                    state.lock().unwrap().errors += 1
                }
                state.lock().unwrap().running = false;
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        }));
    }
}
async fn run(ctx: &Ctx, state: &Mutex<Progress>) -> Result<(), ()> {
    let db = Connection::open(ctx.data_dir().join("advisories.sqlite3")).map_err(|_| ())?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS lookups (key BLOB PRIMARY KEY, rating TEXT, checked INTEGER)",
    )
    .map_err(|_| ())?;
    let mut offsets = [Some(0u64); 2];
    let mut delay = tokio::time::interval(Duration::from_millis(3200));
    delay.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    while offsets.iter().any(Option::is_some) {
        for (index, offset) in offsets.iter_mut().enumerate() {
            let Some(start) = offset.take() else { continue };
            let book = index == 1;
            let mut p = json!({"offset":start,"limit":20});
            if book {
                let Ok(ratings) = ok(ctx.ask("library", "book_ratings", json!({})).await) else {
                    state.lock().unwrap().errors += 1;
                    continue;
                };
                p["_ratings"] = ratings;
                p["include_private"] = json!(true);
            }
            let engine = if book { "bookshelf" } else { "library" };
            let Ok(page) = ok(ctx.ask(engine, "advisory_candidates", p).await) else {
                state.lock().unwrap().errors += 1;
                continue;
            };
            *offset = page["next"].as_u64().filter(|n| *n > start);
            let mut batch = vec![];
            for item in page["items"].as_array().ok_or(())? {
                let title = item["title"].as_str().ok_or(())?;
                let creator = item["creator"].as_str().ok_or(())?;
                let key = Sha256::digest(json!([book, title, creator]).to_string()).to_vec();
                let cached: Option<Option<String>> = db
                    .query_row(
                        "SELECT rating FROM lookups WHERE key=? AND checked > unixepoch()-2592000",
                        [&key],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|_| ())?;
                let rating = if let Some(value) = cached {
                    value
                } else {
                    delay.tick().await;
                    let result = advisory_lookup::lookup(book, title, creator).await;
                    delay.reset();
                    let Ok(value) = result else {
                        state.lock().unwrap().errors += 1;
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        continue;
                    };
                    db.execute(
                        "INSERT OR REPLACE INTO lookups VALUES(?,?,unixepoch())",
                        rusqlite::params![key, value],
                    )
                    .map_err(|_| ())?;
                    value.map(str::to_owned)
                };
                state.lock().unwrap().checked += 1;
                if let Some(rating) = rating {
                    batch.push(json!({"id":item["id"],"title":title,"creator":creator,"rating":rating,"book":book}));
                } else {
                    state.lock().unwrap().unmatched += 1;
                }
            }
            if !batch.is_empty() {
                let result = ok(ctx
                    .ask("library", "apply_advisories", json!({"items":batch}))
                    .await)
                .map_err(|_| ())?;
                state.lock().unwrap().applied += result["applied"].as_u64().ok_or(())?;
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn advisory_cache_reuses_results_for_both_media_without_network() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("server".parse().unwrap(), dir.path().into());
    let state = Mutex::new(Progress::default());
    for engine in ["library", "bookshelf"] {
        core.replies.lock().unwrap().insert(
            format!("{engine}.advisory_candidates"),
            Outcome::Ok(json!({"items":[]})),
        );
    }
    for (key, value) in [
        ("library.book_ratings", json!({})),
        ("library.apply_advisories", json!({"applied":1})),
    ] {
        core.replies
            .lock()
            .unwrap()
            .insert(key.into(), Outcome::Ok(value));
    }
    run(&ctx, &state).await.unwrap();
    let db = Connection::open(ctx.data_dir().join("advisories.sqlite3")).unwrap();
    for (book, engine, rating) in [(true, "bookshelf", "adult"), (false, "library", "explicit")] {
        let key = Sha256::digest(json!([book, "Example", "Author"]).to_string()).to_vec();
        db.execute(
            "INSERT INTO lookups VALUES(?,?,unixepoch())",
            rusqlite::params![key, rating],
        )
        .unwrap();
        core.replies.lock().unwrap().insert(
            format!("{engine}.advisory_candidates"),
            Outcome::Ok(json!({"items":[{"id":"id","title":"Example","creator":"Author"}]})),
        );
    }
    run(&ctx, &state).await.unwrap();
    assert_eq!(state.lock().unwrap().applied, 2);
    let calls = core.calls.lock().unwrap();
    let applied: Vec<_> = calls
        .iter()
        .filter(|r| r.method == "apply_advisories")
        .map(|r| &r.params["items"][0]["rating"])
        .collect();
    assert_eq!(applied, vec!["explicit", "adult"]);
}
