//! Shared compressed prefixes only. Decoder and all authorization requests stay in Reader.
use super::*;
use std::time::Instant;

const CAP: usize = 8 * 1024 * 1024;
const WINDOW: usize = 5;
const FRESH: Duration = Duration::from_secs(10);
const GRACE: Duration = Duration::from_secs(90);

#[derive(Default)]
struct Prefix {
    key: String,
    length: u64,
    token: String,
    data: Vec<u8>,
    verified: Option<Instant>,
}

#[derive(Default, Clone)]
pub(crate) struct Cache(Arc<Mutex<Vec<Prefix>>>);

#[derive(Default)]
pub(crate) struct Rolling {
    cache: Cache,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Rolling {
    fn drop(&mut self) {
        self.cancel();
        self.cache.0.lock().unwrap().clear();
    }
}

impl Rolling {
    fn cancel(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
    pub(crate) fn focus(&mut self, key: &str) -> Cache {
        self.cancel();
        let mut entries = self.cache.0.lock().unwrap();
        if !entries.iter().any(|e| e.key == key) {
            entries.truncate(WINDOW - 1);
            entries.insert(
                0,
                Prefix {
                    key: key.into(),
                    ..Default::default()
                },
            );
        }
        self.cache.clone()
    }
    pub(crate) fn sync(
        &mut self,
        ctx: &Ctx,
        ids: &[String],
        index: usize,
        wrap: bool,
        playing: bool,
    ) {
        let keys: Vec<_> = ids
            .iter()
            .skip(index)
            .chain(ids.iter().take(if wrap { index } else { 0 }))
            .take(WINDOW)
            .filter(|id| id.starts_with("server:"))
            .collect();
        {
            let mut entries = self.cache.0.lock().unwrap();
            if entries.iter().map(|e| &e.key).eq(keys.iter().copied())
                && playing == self.task.as_ref().is_some_and(|t| !t.is_finished())
            {
                return;
            }
            let mut updated = Vec::new();
            for key in keys {
                if updated.iter().any(|e: &Prefix| e.key == *key) {
                    continue;
                }
                let part = entries
                    .iter()
                    .position(|e| e.key == *key)
                    .map(|i| entries.swap_remove(i))
                    .unwrap_or_else(|| Prefix {
                        key: key.clone(),
                        ..Default::default()
                    });
                updated.push(part);
            }
            *entries = updated;
        }
        self.cancel();
        if playing && !self.cache.0.lock().unwrap().is_empty() {
            let cache = self.cache.clone();
            let route = ctx.clone();
            self.task = Some(tokio::spawn(async move { cache.warm(route).await }));
        }
    }
}

impl Cache {
    fn key(r: &Reader) -> String {
        format!("server:{}:{}", r.source, r.id)
    }
    pub(super) fn deny(&self, source: &str) {
        let start = format!("server:{source}:");
        self.0
            .lock()
            .unwrap()
            .retain(|e| !e.key.starts_with(&start));
    }
    pub(super) fn read(&self, r: &mut Reader, grace: bool) -> bool {
        let key = Self::key(r);
        let entries = self.0.lock().unwrap();
        let Some(e) = entries.iter().find(|e| e.key == key) else {
            return false;
        };
        if e.verified
            .is_none_or(|t| t.elapsed() > if grace { GRACE } else { FRESH })
            || r.offset >= e.data.len() as u64
            || r.variant
                .as_ref()
                .is_some_and(|v| v != &e.token || r.length != e.length)
        {
            return false;
        }
        let start = r.offset as usize;
        let end = (start + r.window).min(e.data.len());
        r.chunk = e.data[start..end].to_vec();
        r.chunk_start = r.offset;
        r.variant = Some(e.token.clone());
        r.length = e.length;
        true
    }
    pub(super) fn store(&self, r: &Reader) {
        let key = Self::key(r);
        let mut entries = self.0.lock().unwrap();
        let Some(e) = entries.iter_mut().find(|e| e.key == key) else {
            return;
        };
        let Some(token) = &r.variant else { return };
        if r.offset == 0
            && (e.token != *token
                || e.length != r.length
                || !e.data.iter().zip(&r.chunk).all(|(a, b)| a == b))
        {
            e.data.clear();
            e.token = token.clone();
            e.length = r.length;
        }
        if e.token != *token || e.length != r.length {
            return;
        }
        e.verified = Some(Instant::now());
        if r.offset <= e.data.len() as u64 {
            let overlap = e.data.len() - r.offset as usize;
            if let Some(tail) = r.chunk.get(overlap..) {
                let count = tail.len().min(CAP - e.data.len());
                if e.data.len() + count > e.data.capacity() {
                    let cap = (e.data.len() + count).next_power_of_two();
                    e.data.reserve_exact(cap - e.data.len());
                }
                e.data.extend_from_slice(&tail[..count]);
            }
        }
    }
    async fn warm(&self, ctx: Ctx) {
        loop {
            let keys: Vec<_> = self
                .0
                .lock()
                .unwrap()
                .iter()
                .map(|e| e.key.clone())
                .collect();
            if keys.is_empty() {
                return;
            }
            for key in keys {
                let Ok(mut r) = Reader::new(&ctx, &key, self.clone()) else {
                    continue;
                };
                if matches!(
                    ctx.ask("library", "download_path", json!({"id":key})).await,
                    Outcome::Ok(Value::String(_))
                ) {
                    continue;
                }
                r.background = true;
                {
                    let entries = self.0.lock().unwrap();
                    let Some(e) = entries.iter().find(|e| e.key == key) else {
                        continue;
                    };
                    if !e.data.is_empty() {
                        r.offset = e.data.len() as u64;
                        r.length = e.length;
                        r.variant = Some(e.token.clone());
                        if r.offset >= r.length || r.offset >= CAP as u64 {
                            if e.verified
                                .is_some_and(|t| t.elapsed() < Duration::from_secs(40))
                            {
                                continue;
                            }
                            r.offset = 0;
                        }
                    }
                }
                loop {
                    if r.offset > 0 {
                        r.window = CHUNK
                    }
                    if r.fetch().await.is_err() {
                        break;
                    }
                    r.offset += r.chunk.len() as u64;
                    if r.offset >= r.length
                        || r.offset >= CAP as u64
                        || self
                            .0
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|e| e.key == key)
                            .is_none_or(|e| e.data.len() as u64 != r.offset)
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn queue() -> Vec<String> {
        (0..7)
            .map(|i| format!("server:{}:song{i}", "a".repeat(64)))
            .collect()
    }
    fn answer(core: &FakeCore, out: Outcome) {
        core.replies
            .lock()
            .unwrap()
            .insert("server.stream_read".into(), out);
    }
    fn ok(offset: u64) -> Outcome {
        Outcome::Ok(
            json!({"variant":"mp3-fixture","offset":offset,"length":1024,"data":STANDARD.encode(vec![11;1024-offset as usize])}),
        )
    }
    #[tokio::test]
    async fn current_then_four_next_and_no_copies_after_queue_replacement() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let ids = queue();
        let mut window = Rolling::default();
        answer(&core, ok(0));
        window.sync(&ctx, &ids, 0, false, true);
        tokio::time::timeout(Duration::from_secs(3), async {
            while window
                .cache
                .0
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.data.len() == 1024)
                .count()
                != 5
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let order: Vec<_> = core
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == "stream_read")
            .map(|r| r.params["id"].clone())
            .collect();
        assert_eq!(order, vec!["song0", "song1", "song2", "song3", "song4"]);
        let cache = window.focus(&ids[1]);
        answer(
            &core,
            Outcome::Error(ApiError::new(ErrorCode::Timeout, "Offline")),
        );
        let mut r = Reader::open(&ctx, &ids[1], cache.clone()).await.unwrap();
        r.offset = 97;
        r.fetch().await.unwrap();
        assert_eq!((r.offset, r.chunk_start, r.chunk.len()), (97, 97, 927));
        window.sync(&ctx, &ids, 1, false, false);
        assert_eq!(cache.0.lock().unwrap()[0].data.len(), 1024);
        cache.0.lock().unwrap()[0].verified = Some(Instant::now() - GRACE - Duration::from_secs(1));
        assert!(!cache.read(&mut r, true));
        answer(
            &core,
            Outcome::Error(ApiError::new(ErrorCode::Denied, "Unpaired")),
        );
        assert!(Reader::open(&ctx, &ids[2], cache.clone()).await.is_err());
        assert!(cache.0.lock().unwrap().is_empty());
        window.sync(&ctx, &ids, 2, false, false);
        window.sync(&ctx, &[], 0, false, false);
        assert!(cache.0.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    #[tokio::test]
    async fn network_retry_preserves_offset_and_rejects_mixed_variants() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut r = Reader::new(&ctx, &queue()[0], Cache::default()).unwrap();
        r.variant = Some("mp3-fixture".into());
        r.length = 1024;
        r.offset = 300;
        answer(
            &core,
            Outcome::Error(ApiError::new(ErrorCode::Busy, "Changing network")),
        );
        let (retried, ()) = tokio::join!(r.fetch(), async {
            tokio::task::yield_now().await;
            answer(&core, ok(300));
        });
        retried.unwrap();
        assert_eq!(r.chunk.len(), 724);
        let calls = core.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].params, calls[1].params);
        assert_eq!(calls[1].params["offset"], 300);
        r.variant = Some("original".into());
        assert!(r.fetch().await.is_err());
    }
    #[tokio::test]
    async fn retained_compressed_data_never_exceeds_the_track_budget() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut window = Rolling::default();
        let key = &queue()[0];
        let cache = window.focus(key);
        let mut r = Reader::new(&ctx, key, cache.clone()).unwrap();
        r.variant = Some("original".into());
        r.length = (CAP * 2) as u64;
        r.chunk = vec![1; FIRST];
        cache.store(&r);
        r.offset = FIRST as u64;
        r.chunk = vec![2; CHUNK];
        while r.offset < r.length {
            cache.store(&r);
            r.offset += CHUNK as u64;
        }
        let entries = cache.0.lock().unwrap();
        assert_eq!(entries[0].data.len(), CAP);
        assert!(entries[0].data.capacity() <= CAP);
    }
}
