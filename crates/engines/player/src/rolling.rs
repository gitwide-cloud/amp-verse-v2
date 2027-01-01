//! Shared compressed prefixes with bounded lookahead for the active decoder.
use super::*;
use std::io::Write;
use std::time::Instant;

const CAP: usize = 8 * 1024 * 1024;
const RING: u64 = (CAP - CHUNK) as u64;
const LOOKAHEAD: usize = 5;
const WINDOW: usize = LOOKAHEAD + 1;
const REFRESH: Duration = Duration::from_secs(40);
const GRACE: Duration = Duration::from_secs(90);

#[derive(Default)]
struct Prefix {
    label: Option<(String, String)>,
    key: String,
    length: u64,
    token: String,
    file: Option<std::fs::File>,
    cached: u64,
    consumed: u64,
    verified: Option<Instant>,
}

impl Prefix {
    // Keep the opening chunk for replay. Reuse the rest only after the decoder passes it.
    fn physical(offset: u64) -> u64 {
        if offset < CHUNK as u64 {
            offset
        } else {
            CHUNK as u64 + (offset - CHUNK as u64) % RING
        }
    }

    fn limit(&self) -> u64 {
        (self.consumed + RING).max(CAP as u64).min(self.length)
    }

    fn progress(&mut self, reader: &Reader, wake: &tokio::sync::Notify) {
        if reader.cancelled.is_some()
            && reader.offset <= self.cached
            && reader.offset >= self.consumed + CHUNK as u64
        {
            self.consumed = reader.offset;
            if self.cached >= CAP as u64 && self.cached < self.limit() {
                wake.notify_one();
            }
        }
    }

    fn read_at(&self, offset: u64, count: usize) -> io::Result<Vec<u8>> {
        let mut file = self.file.as_ref().ok_or_else(invalid)?;
        if offset >= CHUNK as u64 && offset + RING < self.cached {
            return Err(invalid());
        }
        let at = Self::physical(offset);
        let mut count = count.min(CAP - at as usize);
        if self.cached > CAP as u64 && offset < CHUNK as u64 {
            count = count.min(CHUNK - offset as usize);
        }
        file.seek(SeekFrom::Start(at))?;
        let mut data = vec![0; count];
        file.read_exact(&mut data)?;
        Ok(data)
    }

    fn append(&mut self, ctx: &Ctx, bytes: &[u8]) -> io::Result<()> {
        if self.file.is_none() {
            let dir = super::super::cache_dir(ctx);
            std::fs::create_dir_all(&dir)?;
            self.file = Some(tempfile::tempfile_in(dir)?);
        }
        let file = self.file.as_mut().ok_or_else(invalid)?;
        let at = Self::physical(self.cached);
        let split = bytes.len().min(CAP - at as usize);
        file.seek(SeekFrom::Start(at))?;
        file.write_all(&bytes[..split])?;
        if split < bytes.len() {
            file.seek(SeekFrom::Start(CHUNK as u64))?;
            file.write_all(&bytes[split..])?;
        }
        self.cached += bytes.len() as u64;
        Ok(())
    }
}

#[derive(Default, Clone)]
pub(crate) struct Cache(Arc<Mutex<Vec<Prefix>>>, Arc<tokio::sync::Notify>);

#[derive(Default)]
pub(crate) struct Rolling {
    paused: bool,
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
    pub(crate) fn shared(&self) -> Cache {
        self.cache.clone()
    }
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
        status: &Status,
    ) {
        let paused = matches!(status, Status::Paused);
        let playing = paused || matches!(status, Status::Playing);
        let target =
            LOOKAHEAD + usize::from(ids.get(index).is_some_and(|id| id.starts_with("server:")));
        let mut keys = Vec::with_capacity(target);
        for key in ids
            .iter()
            .skip(index)
            .chain(ids.iter().take(if wrap { index } else { 0 }))
            .filter(|id| id.starts_with("server:"))
        {
            if !keys.contains(&key) {
                keys.push(key);
                if keys.len() == target {
                    break;
                }
            }
        }
        self.window(ctx, keys, paused, playing);
    }
    pub(crate) fn decks(&mut self, ctx: &Ctx, ids: &[String], offline: &[String]) -> usize {
        let mut keys = Vec::new();
        for id in ids {
            if id.starts_with("server:") && !offline.contains(id) && !keys.contains(&id) {
                keys.push(id);
            }
        }
        self.window(ctx, keys, false, true);
        let entries = self.cache.0.lock().unwrap();
        ids.iter()
            .take_while(|id| {
                !id.starts_with("server:")
                    || offline.contains(id)
                    || entries.iter().any(|e| {
                        &e.key == *id
                            && e.cached > 0
                            && e.token.starts_with("opus-")
                            && e.verified.is_some_and(|t| t.elapsed() <= GRACE)
                    })
            })
            .count()
    }
    fn window(&mut self, ctx: &Ctx, keys: Vec<&String>, paused: bool, playing: bool) {
        {
            let mut entries = self.cache.0.lock().unwrap();
            if entries.iter().map(|e| &e.key).eq(keys.iter().copied())
                && paused == self.paused
                && playing == self.task.as_ref().is_some_and(|t| !t.is_finished())
            {
                return;
            }
            let mut updated = Vec::new();
            for key in keys {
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
        self.paused = paused;
        if playing && !self.cache.0.lock().unwrap().is_empty() {
            self.start(ctx, false);
        }
    }

    pub(crate) fn network_changed(&mut self, ctx: &Ctx) {
        if self.task.is_some() {
            self.cancel();
            self.start(ctx, true);
        }
    }

    fn start(&mut self, ctx: &Ctx, probe_current: bool) {
        let cache = self.cache.clone();
        let route = ctx.clone();
        let paused = self.paused;
        self.task = Some(tokio::spawn(async move {
            tokio::join!(
                cache.refresh(route.clone(), probe_current),
                cache.warm(route, paused)
            );
        }));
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
    pub(super) fn read(&self, r: &mut Reader) -> bool {
        let key = Self::key(r);
        let mut entries = self.0.lock().unwrap();
        let Some(e) = entries.iter_mut().find(|e| e.key == key) else {
            return false;
        };
        if !e.token.starts_with("opus-")
            || e.verified.is_none_or(|t| t.elapsed() > GRACE)
            || r.offset >= e.cached
            || r.variant
                .as_ref()
                .is_some_and(|v| v != &e.token || r.length != e.length)
        {
            return false;
        }
        e.progress(r, &self.1);
        let count = (e.cached - r.offset).min(r.window as u64) as usize;
        let Ok(data) = e.read_at(r.offset, count) else {
            return false;
        };
        if r.offset == 0 {
            r.label.clone_from(&e.label);
        }
        r.chunk = data;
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
                || (e.cached > 0
                    && !e
                        .read_at(0, e.cached.min(r.chunk.len() as u64) as usize)
                        .is_ok_and(|prefix| r.chunk.starts_with(&prefix))))
        {
            e.file = None;
            e.cached = 0;
            e.consumed = 0;
            e.token = token.clone();
            e.length = r.length;
        }
        if e.token != *token || e.length != r.length {
            return;
        }
        e.verified = Some(Instant::now());
        if r.offset == 0 {
            e.label.clone_from(&r.label);
        }
        e.progress(r, &self.1);
        if r.offset <= e.cached {
            let overlap = e.cached - r.offset;
            if let Some(tail) = r.chunk.get(overlap as usize..) {
                let count = (tail.len() as u64).min(e.limit() - e.cached) as usize;
                if count > 0 && e.append(&r.ctx, &tail[..count]).is_err() {
                    // A full or inaccessible working folder must not stop live playback.
                    e.file = None;
                    e.cached = 0;
                    e.consumed = 0;
                }
            }
        }
    }
    // A signed read exactly at EOF checks the same per-song access and
    // representation as playback and returns no audio on old and new servers.
    async fn probe(&self, ctx: Ctx, key: String, length: u64, variant: String) -> io::Result<()> {
        let reader = Reader::new(&ctx, &key, self.clone()).map_err(|_| invalid())?;
        let response = ctx
            .ask(
                "server",
                "stream_read",
                json!({"source":reader.source,"id":reader.id,
           "offset":length,"bytes":16384,"variant":variant,"playback":true}),
            )
            .await;
        match response {
            Outcome::Ok(v)
                if v["offset"] == length
                    && v["length"] == length
                    && v["data"] == ""
                    && v["variant"].as_str().unwrap_or("original") == variant =>
            {
                if let Some(e) = self
                    .0
                    .lock()
                    .unwrap()
                    .iter_mut()
                    .find(|e| e.key == key && e.length == length && e.token == variant)
                {
                    e.verified = Some(Instant::now());
                    return Ok(());
                }
                Err(invalid())
            }
            Outcome::Error(e)
                if matches!(
                    e.code,
                    ErrorCode::Busy | ErrorCode::Timeout | ErrorCode::Failed
                ) =>
            {
                Ok(())
            }
            _ => {
                self.deny(&reader.source);
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Server playback denied",
                ))
            }
        }
    }
    pub(super) async fn resume(&self, reader: &mut Reader) -> io::Result<bool> {
        if !self.read(reader) {
            return Ok(false);
        }
        let key = Self::key(reader);
        let variant = reader.variant.clone().ok_or_else(invalid)?;
        let length = reader.length;
        let ctx = reader.ctx.clone();
        let cache = self.clone();
        // A delayed denial must purge the window even after the decoder
        // has crossed a track boundary during a network handoff.
        let check = tokio::spawn(async move { cache.probe(ctx, key, length, variant).await });
        if let Ok(result) = tokio::time::timeout(Duration::from_millis(300), check).await {
            result.map_err(|_| invalid())??;
        }
        if !self.read(reader) {
            return Err(invalid());
        }
        Ok(true)
    }
    async fn refresh(&self, ctx: Ctx, probe_current: bool) {
        if probe_current {
            let current = self
                .0
                .lock()
                .unwrap()
                .first()
                .filter(|e| e.verified.is_some() && e.token.starts_with("opus-"))
                .map(|e| (e.key.clone(), e.length, e.token.clone()));
            if let Some((key, length, token)) = current {
                let _ = self.probe(ctx.clone(), key, length, token).await;
            }
        }
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let stale: Vec<_> = self
                .0
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.verified.is_some_and(|t| t.elapsed() >= REFRESH))
                .map(|e| (e.key.clone(), e.length, e.token.clone()))
                .collect();
            for (key, length, token) in stale {
                let _ = self.probe(ctx.clone(), key, length, token).await;
            }
        }
    }
    async fn warm(&self, ctx: Ctx, paused: bool) {
        let mut backoff = Duration::from_secs(2);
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
            // Prime every track before filling any one of them. A queue
            // change aborts this task, including any in-flight range.
            let mut readers = Vec::with_capacity(keys.len());
            let mut retry = false;
            for key in keys {
                let Ok(mut r) = Reader::new(&ctx, &key, self.clone()) else {
                    continue;
                };
                if matches!(
                    tokio::time::timeout(
                        Duration::from_millis(150),
                        ctx.ask("library", "download_path", json!({"id":key}))
                    )
                    .await,
                    Ok(Outcome::Ok(Value::String(_)))
                ) {
                    continue;
                }
                r.background = true;
                {
                    let entries = self.0.lock().unwrap();
                    let Some(e) = entries.iter().find(|e| e.key == key) else {
                        continue;
                    };
                    if e.cached > 0 {
                        r.offset = e.cached;
                        r.length = e.length;
                        r.variant = Some(e.token.clone());
                    }
                }
                if r.offset == 0 {
                    if r.fetch().await.is_err() {
                        retry = true;
                        continue;
                    }
                    r.offset = r.chunk.len() as u64;
                }
                if r.offset < r.length {
                    readers.push((key, r));
                }
            }
            let deadline = Instant::now() + backoff;
            for (key, mut r) in readers {
                while r.offset < r.length {
                    if !paused && retry && Instant::now() >= deadline {
                        break;
                    }
                    {
                        let entries = self.0.lock().unwrap();
                        let Some(e) = entries.iter().find(|e| e.key == key) else {
                            break;
                        };
                        if e.cached < r.offset
                            || e.cached >= e.limit()
                            || r.variant.as_ref() != Some(&e.token)
                            || r.length != e.length
                        {
                            break;
                        }
                        // A foreground fetch can extend the prefix while this worker primes other tracks.
                        r.offset = e.cached;
                        r.window = (e.limit() - e.cached).clamp(16384, CHUNK as u64) as usize;
                    }
                    if r.fetch().await.is_err() {
                        retry = true;
                        break;
                    }
                    r.offset += r.chunk.len() as u64;
                    if !paused {
                        tokio::time::sleep(Duration::from_millis(15)).await;
                    }
                }
            }
            if retry {
                tokio::time::sleep(deadline.saturating_duration_since(Instant::now())).await;
                if !paused {
                    backoff = (backoff * 2).min(Duration::from_secs(15));
                }
            } else {
                backoff = Duration::from_secs(2);
                tokio::select! {
                    _ = self.1.notified() => (),
                    _ = tokio::time::sleep(Duration::from_secs(15)) => (),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Delayed {
        release: tokio::sync::Notify,
        requests: Mutex<Vec<Value>>,
    }
    #[async_trait::async_trait]
    impl Backend for Delayed {
        fn announce(&self, _: &EngineId, _: &str, _: Value) {}
        fn get(&self, _: &EngineId) -> Value {
            json!({})
        }
        fn set(&self, _: &EngineId, _: Value) -> Result<(), ApiError> {
            Ok(())
        }
        async fn ask(&self, _: &EngineId, _: EngineId, _: &str, params: Value) -> Outcome {
            self.requests.lock().unwrap().push(params);
            self.release.notified().await;
            Outcome::Error(ApiError::new(ErrorCode::Denied, "Revoked"))
        }
    }
    #[tokio::test]
    async fn deck_window_counts_contiguous_opus_and_keeps_local_files_off_network() {
        let backend = Arc::new(Delayed {
            release: Default::default(),
            requests: Mutex::default(),
        });
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx::new("player".parse().unwrap(), dir.path().into(), backend);
        let mut window = Rolling::default();
        let mut ids = vec![String::from("local")];
        ids.extend((0..9).map(|i| format!("server:{}:{i}", "a".repeat(64))));
        let offline = &ids[1..2];
        assert_eq!(window.decks(&ctx, &ids, offline), 2);
        let cache = window.shared();
        assert_eq!(cache.0.lock().unwrap().len(), 8);
        for id in ids[2..].iter().rev() {
            let mut r = Reader::new(&ctx, id, cache.clone()).unwrap();
            r.variant = Some("opus-example".into());
            r.length = 3;
            r.chunk = vec![1, 2, 3];
            cache.store(&r);
        }
        assert_eq!(window.decks(&ctx, &ids, offline), 10);
        assert_eq!(window.decks(&ctx, &[], &[]), 0);
        assert!(cache.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn delayed_authorization_does_not_stall_cached_playback_and_late_denial_purges() {
        let backend = Arc::new(Delayed {
            release: Default::default(),
            requests: Mutex::default(),
        });
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx::new(
            "player".parse().unwrap(),
            dir.path().into(),
            backend.clone(),
        );
        let mut window = Rolling::default();
        let key = &queue()[0];
        let cache = window.focus(key);
        let mut r = Reader::new(&ctx, key, cache.clone()).unwrap();
        r.variant = Some("opus-fixture".into());
        r.length = 1024;
        r.chunk = vec![11; 1024];
        cache.store(&r);
        cache.0.lock().unwrap()[0].verified = Some(Instant::now() - REFRESH);
        let mut reader = tokio::time::timeout(
            Duration::from_secs(3),
            Reader::open(&ctx, key, cache.clone()),
        )
        .await
        .unwrap()
        .unwrap();
        reader.offset = 300;
        tokio::time::timeout(Duration::from_secs(1), reader.fetch())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reader.chunk.len(), 724);
        let requests = backend.requests.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["offset"], 1024);
        assert_eq!(requests[0]["bytes"], 16384);
        backend.release.notify_one();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !cache.0.lock().unwrap().is_empty() {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
        assert!(!cache.read(&mut reader));
    }
    #[tokio::test]
    async fn pause_keeps_five_upcoming_tracks_warming_until_stop() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut mixer = Mixer {
            ids: queue(),
            status: Status::Playing,
            ..Default::default()
        };
        mixer.changed(&ctx, false);
        let task = mixer.rolling.task.as_ref().unwrap().id();
        answer(&core, ok(0));
        mixer.status = Status::Paused;
        mixer.changed(&ctx, false);
        assert_ne!(mixer.rolling.task.as_ref().unwrap().id(), task);
        tokio::time::timeout(Duration::from_secs(3), async {
            while !mixer
                .rolling
                .cache
                .0
                .lock()
                .unwrap()
                .iter()
                .all(|e| e.cached == 1024)
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(mixer.rolling.cache.0.lock().unwrap().len(), 6);
        mixer.reset();
        mixer.changed(&ctx, false);
        assert!(mixer.rolling.task.is_none());
    }

    #[tokio::test]
    async fn repeated_song_does_not_restart_prefetch_and_opus_eof_has_no_payload() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut window = Rolling::default();
        let ids = vec![queue()[0].clone(); 4];
        window.sync(&ctx, &ids, 0, false, &Status::Playing);
        let first = window.task.as_ref().unwrap().id();
        window.sync(&ctx, &ids, 0, false, &Status::Playing);
        assert_eq!(window.task.as_ref().unwrap().id(), first);
        window.cancel();
        let mut r = Reader::new(&ctx, &ids[0], window.cache.clone()).unwrap();
        r.variant = Some("opus-fixture".into());
        r.length = 1024;
        r.chunk = vec![11; 1024];
        window.cache.store(&r);
        answer(
            &core,
            Outcome::Ok(json!({"variant":"opus-fixture","length":1024,"offset":1024,"data":""})),
        );
        assert!(window.cache.resume(&mut r).await.unwrap());
        assert_eq!(r.chunk.len(), 1024);
        assert_eq!(core.calls.lock().unwrap()[0].params["offset"], 1024);
    }
    #[tokio::test]
    async fn established_range_survives_a_vpn_reconnect_and_stop_cancels_an_inflight_read() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let key = &queue()[0];
        let mut r = Reader::new(&ctx, key, Cache::default()).unwrap();
        r.length = 1024;
        r.variant = Some("opus-fixture".into());
        r.offset = 300;
        let _lease = r.playback_lease();
        answer(
            &core,
            Outcome::Error(ApiError::new(ErrorCode::Failed, "Network unavailable")),
        );
        let (result, ()) = tokio::join!(r.fetch(), async {
            tokio::time::timeout(Duration::from_secs(8), async {
                while core.calls.lock().unwrap().len() < 4 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            answer(&core, ok(300));
        });
        result.unwrap();
        let calls = core.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 5);
        assert!(calls.iter().all(|req| req.params == calls[0].params));
        assert_eq!(r.chunk_start, 300);
        assert_eq!(r.chunk.len(), 724);
        let backend = Arc::new(Delayed {
            release: Default::default(),
            requests: Mutex::default(),
        });
        let ctx = Ctx::new(
            "player".parse().unwrap(),
            dir.path().into(),
            backend.clone(),
        );
        let mut r = Reader::new(&ctx, key, Cache::default()).unwrap();
        let lease = r.playback_lease();
        let active = tokio::spawn(async move { r.fetch().await });
        tokio::time::timeout(Duration::from_secs(2), async {
            while backend.requests.lock().unwrap().is_empty() {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
        drop(lease);
        let error = tokio::time::timeout(Duration::from_secs(2), active)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
    }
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
            json!({"variant":"opus-fixture","offset":offset,"length":1024,"data":STANDARD.encode(vec![11;1024-offset as usize])}),
        )
    }
    #[tokio::test]
    async fn prefetches_all_starts_before_any_second_range() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut window = Rolling::default();
        answer(
            &core,
            Outcome::Ok(json!({
                "variant":"opus-fixture","offset":0,"length":FIRST * 2,
                "data":STANDARD.encode(vec![11;FIRST])
            })),
        );
        window.sync(&ctx, &queue(), 0, false, &Status::Playing);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let offsets: Vec<_> = core
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|r| r.method == "stream_read")
                    .take(WINDOW + 1)
                    .map(|r| r.params["offset"].as_u64().unwrap())
                    .collect();
                if offsets.len() == WINDOW + 1 {
                    assert_eq!(&offsets[..WINDOW], &[0; WINDOW]);
                    assert_eq!(offsets[WINDOW], FIRST as u64);
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test]
    async fn retries_pending_compression_and_cancels_on_stop() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut window = Rolling::default();
        answer(
            &core,
            Outcome::Error(ApiError::new(ErrorCode::Busy, "Preparing")),
        );
        window.sync(&ctx, &queue()[..1], 0, false, &Status::Playing);
        tokio::time::timeout(Duration::from_secs(5), async {
            while !core
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.method == "stream_read")
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            answer(&core, ok(0));
            while window.cache.0.lock().unwrap()[0].cached == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            core.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.method == "stream_read")
                .count(),
            2
        );
        window.sync(&ctx, &[], 0, false, &Status::Stopped);
        assert!(window.task.is_none());
        assert!(window.cache.0.lock().unwrap().is_empty());
    }
    #[tokio::test]
    async fn mixed_queue_prefetches_five_distinct_server_tracks() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut ids = queue();
        ids.insert(1, ids[0].clone());
        ids.insert(0, "local".into());
        let mut window = Rolling::default();
        window.sync(&ctx, &ids, 0, false, &Status::Stopped);
        let entries = window.cache.0.lock().unwrap();
        assert_eq!(
            entries.iter().map(|e| &e.key).collect::<Vec<_>>(),
            queue().iter().take(5).collect::<Vec<_>>()
        );
    }
    #[tokio::test]
    async fn current_then_five_next_and_no_copies_after_queue_replacement() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let ids = queue();
        let mut window = Rolling::default();
        answer(&core, ok(0));
        window.sync(&ctx, &ids, 0, false, &Status::Playing);
        tokio::time::timeout(Duration::from_secs(3), async {
            while window
                .cache
                .0
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.cached == 1024)
                .count()
                != WINDOW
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
        assert_eq!(
            order,
            vec!["song0", "song1", "song2", "song3", "song4", "song5"]
        );
        let cache = window.focus(&ids[1]);
        answer(
            &core,
            Outcome::Error(ApiError::new(ErrorCode::Timeout, "Offline")),
        );
        let mut r = Reader::open(&ctx, &ids[1], cache.clone()).await.unwrap();
        r.offset = 97;
        r.fetch().await.unwrap();
        assert_eq!((r.offset, r.chunk_start, r.chunk.len()), (97, 97, 927));
        window.sync(&ctx, &ids, 1, false, &Status::Stopped);
        assert_eq!(cache.0.lock().unwrap()[0].cached, 1024);
        cache.0.lock().unwrap()[0].verified = Some(Instant::now() - GRACE - Duration::from_secs(1));
        assert!(!cache.read(&mut r));
        answer(
            &core,
            Outcome::Error(ApiError::new(ErrorCode::Denied, "Unpaired")),
        );
        assert!(Reader::open(&ctx, &ids[2], cache.clone()).await.is_err());
        assert!(cache.0.lock().unwrap().is_empty());
        window.sync(&ctx, &ids, 2, false, &Status::Stopped);
        window.sync(&ctx, &[], 0, false, &Status::Stopped);
        assert!(cache.0.lock().unwrap().is_empty());
        assert_eq!(
            std::fs::read_dir(super::super::super::cache_dir(&ctx))
                .unwrap()
                .count(),
            0
        );
    }
    #[tokio::test]
    async fn network_retry_preserves_offset_and_rejects_mixed_variants() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut r = Reader::new(&ctx, &queue()[0], Cache::default()).unwrap();
        r.variant = Some("opus-fixture".into());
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
        r.variant = Some("opus-other".into());
        assert!(r.fetch().await.is_err());
    }
    #[tokio::test]
    async fn warmup_follows_foreground_progress_without_restarting() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut window = Rolling::default();
        let ids = queue();
        let cache = window.focus(&ids[0]);
        let mut r = Reader::new(&ctx, &ids[0], cache.clone()).unwrap();
        r.variant = Some("opus-fixture".into());
        r.length = (4 * CHUNK) as u64;
        r.chunk = vec![1; CHUNK];
        cache.store(&r);
        let reply = |offset| {
            Outcome::Ok(json!({
                "variant":"opus-fixture","offset":offset,"length":4 * CHUNK,
                "data":STANDARD.encode(vec![2;CHUNK])
            }))
        };
        answer(&core, reply(CHUNK));
        window.sync(&ctx, &ids[..1], 0, false, &Status::Playing);
        tokio::time::timeout(Duration::from_secs(2), async {
            while cache.0.lock().unwrap()[0].cached < (2 * CHUNK) as u64 {
                tokio::task::yield_now().await;
            }
            r.offset = (2 * CHUNK) as u64;
            cache.store(&r);
            answer(&core, reply(3 * CHUNK));
            while cache.0.lock().unwrap()[0].cached < r.length {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn network_change_rechecks_cached_opus_without_refetching_audio() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut window = Rolling::default();
        let ids = queue();
        let cache = window.focus(&ids[0]);
        answer(&core, ok(0));
        let mut r = Reader::open(&ctx, &ids[0], cache.clone()).await.unwrap();
        core.calls.lock().unwrap().clear();
        answer(&core, ok(1024));
        window.sync(&ctx, &ids[..1], 0, false, &Status::Playing);
        window.network_changed(&ctx);
        tokio::time::timeout(Duration::from_secs(2), async {
            while !core
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.method == "stream_read")
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(cache.read(&mut r));
        assert!(
            core.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.method == "stream_read")
                .all(|c| c.params["offset"] == 1024 && c.params["variant"] == "opus-fixture")
        );
        window.sync(&ctx, &ids[..1], 0, false, &Status::Stopped);
        window.network_changed(&ctx);
        assert!(window.task.is_none());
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
        r.variant = Some("opus-fixture".into());
        r.length = (CAP * 2) as u64;
        r.chunk = vec![1; FIRST];
        cache.store(&r);
        r.offset = FIRST as u64;
        r.chunk = vec![2; CHUNK];
        while r.offset < r.length {
            cache.store(&r);
            r.offset += CHUNK as u64;
        }
        let _lease = r.playback_lease();
        r.offset = (2 * CHUNK) as u64;
        r.fetch().await.unwrap();
        answer(
            &core,
            Outcome::Ok(json!({
                "variant":"opus-fixture","offset":CAP,"length":CAP * 2,
                "data":STANDARD.encode(vec![3;CHUNK])
            })),
        );
        window.sync(&ctx, &queue()[..1], 0, false, &Status::Playing);
        tokio::time::timeout(Duration::from_secs(2), async {
            while cache.0.lock().unwrap()[0].cached == CAP as u64 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        r.offset = CAP as u64;
        assert!(cache.read(&mut r));
        assert_eq!(r.chunk, vec![3; r.window]);
        r.offset = CHUNK as u64;
        assert!(!cache.read(&mut r));
        r.offset = 0;
        assert!(cache.read(&mut r));
        assert_eq!(r.chunk, vec![1; FIRST]);
        let entries = cache.0.lock().unwrap();
        assert_eq!(entries[0].cached, (CAP + CHUNK) as u64);
        let file = entries[0].file.as_ref().unwrap();
        assert_eq!(file.metadata().unwrap().len(), CAP as u64);
        assert_eq!(entries[0].read_at((FIRST - 1) as u64, 2).unwrap(), [1, 2]);
    }
}
