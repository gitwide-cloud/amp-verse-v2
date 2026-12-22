use super::*;
use reqwest::{Client, Response};
use sha2::{Digest, Sha256};
use std::{fs, time::Duration};
use tokio::{
    sync::Mutex,
    time::{Instant, sleep_until},
};

static MB: Mutex<Option<Instant>> = Mutex::const_new(None);
static ACOUSTIC: Mutex<Option<Instant>> = Mutex::const_new(None);
const MAX: usize = 2 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(30 * 86400);
const BASE: &str = "https://musicbrainz.org/ws/2/recording";

fn client() -> Result<Client, ApiError> {
    Client::builder()
        .user_agent(concat!(
            "AMPVerse/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/gitwide-cloud/amp-verse-v2)"
        ))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| failed())
}

async fn limit(clock: &Mutex<Option<Instant>>, ms: u64) {
    wait_for_slot(clock, ms, Instant::now, sleep_until).await;
}

async fn wait_for_slot<F: Future<Output = ()>>(
    clock: &Mutex<Option<Instant>>,
    ms: u64,
    now: impl FnOnce() -> Instant,
    wait: impl FnOnce(Instant) -> F,
) {
    let mut guard = clock.lock().await;
    if let Some(next) = *guard {
        wait(next).await;
    }
    *guard = Some(now() + Duration::from_millis(ms));
}

#[cfg(test)]
#[tokio::test]
async fn musicbrainz_uses_one_slot_per_second_without_bursting_after_idle() {
    let slots = Mutex::new(None);
    let start = Instant::now();
    let time = &std::cell::Cell::new(start);
    for seconds in [0, 1, 2, 10, 11] {
        if seconds == 10 {
            time.set(start + Duration::from_secs(10));
        }
        wait_for_slot(
            &slots,
            1000,
            || time.get(),
            |deadline| async move {
                time.set(time.get().max(deadline));
            },
        )
        .await;
        assert_eq!(time.get(), start + Duration::from_secs(seconds));
    }
}
async fn parse(mut res: Response) -> Result<Value, ApiError> {
    let mut bytes = vec![];
    while let Some(data) = res.chunk().await.map_err(|_| failed())? {
        if bytes.len() + data.len() > MAX {
            return Err(failed());
        }
        bytes.extend_from_slice(&data);
    }
    serde_json::from_slice(&bytes).map_err(|_| failed())
}

pub(super) struct Lookup {
    pub dir: PathBuf,
    #[cfg(test)]
    pub fixtures: std::collections::VecDeque<(&'static str, Value)>,
}
impl Lookup {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            #[cfg(test)]
            fixtures: Default::default(),
        }
    }

    #[cfg(test)]
    fn fixture(&mut self, expected: &str) -> Result<Value, ApiError> {
        let (kind, body) = self.fixtures.pop_front().expect("unexpected request");
        assert_eq!(kind, expected);
        Ok(body)
    }

    pub async fn brainz(
        &mut self,
        query: &str,
        duration: Option<f64>,
        direct: bool,
    ) -> Result<Value, ApiError> {
        let key = if direct {
            query.to_ascii_lowercase()
        } else {
            format!(
                "{:x}",
                Sha256::digest(format!(
                    "{}:{:.0}",
                    normalize(query),
                    duration.unwrap_or_default()
                ))
            )
        };
        let path = self.dir.join(key);
        if let Ok(meta) = fs::metadata(&path)
            && meta.len() <= MAX as u64
            && meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < TTL)
            && let Ok(bytes) = fs::read(&path)
            && let Ok(value) = serde_json::from_slice(&bytes)
        {
            return Ok(value);
        }
        let value = if cfg!(test) {
            #[cfg(test)]
            {
                self.fixture(if direct { "recording" } else { "search" })?
            }
            #[cfg(not(test))]
            unreachable!()
        } else {
            let req = if direct {
                client()?
                    .get(format!("{BASE}/{query}"))
                    .query(&[("inc", "artists+releases+isrcs+genres"), ("fmt", "json")])
            } else {
                client()?
                    .get(BASE)
                    .query(&[("query", query), ("limit", "10"), ("fmt", "json")])
            };
            limit(&MB, 1000).await;
            parse(
                req.send()
                    .await
                    .and_then(Response::error_for_status)
                    .map_err(|_| failed())?,
            )
            .await?
        };
        if direct && value["id"].as_str() != Some(query)
            || !direct && !value["recordings"].is_array()
        {
            return Err(failed());
        }
        if let Ok(bytes) = serde_json::to_vec(&value)
            && fs::create_dir_all(&self.dir).is_ok()
        {
            let _ = fs::write(path, bytes);
        }
        Ok(value)
    }

    pub async fn acoustic(
        &mut self,
        key: &str,
        fp: &str,
        duration: f64,
    ) -> Result<Value, ApiError> {
        if key.is_empty()
            || key.len() > 256
            || fp.is_empty()
            || fp.len() > 65536
            || !duration.is_finite()
            || duration <= 0.
        {
            return Err(bad());
        }
        #[cfg(test)]
        if cfg!(test) {
            return self.fixture("acoustic");
        }
        let req = client()?.post("https://api.acoustid.org/v2/lookup").form(&[
            ("client", key),
            ("duration", &duration.round().to_string()),
            ("fingerprint", fp),
            ("meta", "recordings releasegroups"),
        ]);
        limit(&ACOUSTIC, 334).await;
        parse(req.send().await.map_err(|_| failed())?).await
    }
}
