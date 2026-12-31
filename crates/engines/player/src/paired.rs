//! Seekable, bounded server audio for the decoder thread. Music prefixes use the temporary rolling cache.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::{self, Read, Seek, SeekFrom};
use tokio::runtime::Handle;

#[path = "rolling.rs"]
mod rolling;
pub(crate) use rolling::{Cache, Rolling};

const CHUNK: usize = 256 * 1024;
const FIRST: usize = 32 * 1024;
fn next_window(current: usize, ms: u128) -> usize {
    match ms {
        0..=80 => (current / 2).max(FIRST),
        300.. => (current * 2).min(CHUNK),
        _ => current,
    }
}
pub(super) struct Reader {
    ctx: Ctx,
    runtime: Handle,
    track: Option<u64>,
    pub(super) label: Option<(String, String)>,
    cache: Cache,
    background: bool,
    cancelled: Option<tokio::sync::watch::Receiver<()>>,
    source: String,
    id: String,
    length: u64,
    offset: u64,
    variant: Option<String>,
    window: usize,
    chunk_start: u64,
    chunk: Vec<u8>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid server audio chunk")
}

// A deck may borrow an existing compressed prefix but never take over Player's
// queue or its network-handoff grace period. Each hit requires a live signed
// EOF read of the same song and variant under the current profile.
pub(super) async fn dj_audio(ctx: &Ctx, cache: Cache, p: Value) -> Result<Value, ApiError> {
    let song = p["song"].as_str().ok_or_else(bad)?;
    let offset = p["offset"].as_u64().ok_or_else(bad)?;
    let denied = || {
        ApiError::new(
            ErrorCode::Denied,
            "Refresh the server profile and try again.",
        )
    };
    let scope = match ctx.ask("server", "dj_scope", json!({})).await {
        Outcome::Ok(v) if v.as_str().is_some_and(|s| !s.is_empty()) => v,
        _ => return Err(denied()),
    };
    let compact = p["compact"] == true;
    if (offset != 0 || compact) && p["scope"] != scope {
        return Err(denied());
    }
    if p["local"] == true {
        return local_dj_audio(ctx, song, offset, scope, &p).await;
    }
    let mut reader = Reader::new(ctx, song, cache.clone())?;
    reader.offset = offset;
    reader.window = if offset == 0 { 64 * 1024 } else { CHUNK };
    if offset != 0 {
        reader.length = p["length"]
            .as_u64()
            .filter(|n| *n >= reader.offset)
            .ok_or_else(bad)?;
        reader.variant = Some(
            p["variant"]
                .as_str()
                .filter(|v| v.len() <= 128)
                .ok_or_else(bad)?
                .into(),
        );
    }
    if reader
        .variant
        .as_deref()
        .is_some_and(|v| !v.starts_with("opus-"))
    {
        return Err(bad());
    }
    let hit = !compact && cache.read(&mut reader);
    let offset = if hit { reader.length } else { reader.offset };
    let query = json!({"source":reader.source,"id":reader.id,"offset":offset,"bytes":reader.window,
        "variant":reader.variant,"playback":true,"accept_opus":true,"require_opus":true,"low_bandwidth":true});
    let mut reply = match ctx.ask("server", "stream_read", query).await {
        Outcome::Ok(v) => v,
        Outcome::Error(e) => {
            if e.code == ErrorCode::Denied {
                cache.deny(&reader.source);
            }
            return Err(e);
        }
    };
    if !reply["variant"]
        .as_str()
        .is_some_and(|v| v.starts_with("opus-"))
    {
        return Err(ApiError::new(
            ErrorCode::Failed,
            "DJ needs an Opus stream. Save the song offline or update the server.",
        ));
    }
    if reply["offset"] != offset
        || (reader.length > 0 && reply["length"] != reader.length)
        || reader
            .variant
            .as_ref()
            .is_some_and(|variant| reply["variant"] != *variant)
    {
        return Err(failed());
    }
    if hit {
        if reply["data"] != "" {
            return Err(failed());
        }
        reply["offset"] = json!(reader.offset);
        reply["data"] = json!(STANDARD.encode(reader.chunk));
    }
    reply["scope"] = scope;
    Ok(reply)
}

// The service supplies only an ID. Recheck Library access on every range, including EOF.
async fn local_dj_audio(
    ctx: &Ctx,
    song: &str,
    offset: u64,
    scope: Value,
    p: &Value,
) -> Result<Value, ApiError> {
    let offline = song.starts_with("server:");
    let method = if offline { "download_path" } else { "song" };
    let row = match ctx.ask("library", method, json!({"id":song})).await {
        Outcome::Ok(row) => row,
        Outcome::Error(e) => return Err(e),
    };
    let path = if offline { &row } else { &row["path"] };
    let path = path
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(failed)?
        .to_owned();
    let expected = (p["variant"].clone(), p["length"].clone());
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(path).map_err(|_| failed())?;
        let meta = file.metadata().map_err(|_| failed())?;
        let length = meta.len();
        let modified = meta.modified().map_err(|_| failed())?;
        let variant = format!("local:{modified:?}");
        if !meta.is_file()
            || offset > length
            || (offset != 0 && (expected.0 != variant || expected.1 != length))
        {
            return Err(failed());
        }
        let mut data = vec![0; (length - offset).min(CHUNK as u64) as usize];
        file.seek(SeekFrom::Start(offset)).map_err(|_| failed())?;
        file.read_exact(&mut data).map_err(|_| failed())?;
        Ok(json!({
            "offset": offset, "length": length, "variant": variant,
            "scope": scope, "data": STANDARD.encode(data)
        }))
    })
    .await
    .map_err(|_| failed())?
}

impl Reader {
    pub async fn open(ctx: &Ctx, song: &str, cache: Cache) -> Result<Self, ApiError> {
        let mut reader = Self::new(ctx, song, cache.clone())?;
        if cache.resume(&mut reader).await.map_err(|_| failed())? {
            return Ok(reader);
        }
        reader.fetch().await.map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                ApiError::new(ErrorCode::NotFound, "The server could not find this song.")
            } else {
                failed()
            }
        })?;
        Ok(reader)
    }
    fn new(ctx: &Ctx, song: &str, cache: Cache) -> Result<Self, ApiError> {
        let (source, id) = song
            .strip_prefix("server:")
            .and_then(|s| s.split_once(':'))
            .ok_or_else(bad)?;
        if source.len() != 64
            || !source.bytes().all(|c| c.is_ascii_hexdigit())
            || id.is_empty()
            || id.len() > 256
        {
            return Err(bad());
        }
        Ok(Self {
            ctx: ctx.clone(),
            runtime: Handle::current(),
            label: None,
            track: None,
            cache,
            background: false,
            cancelled: None,
            source: source.into(),
            id: id.into(),
            length: 0,
            offset: 0,
            chunk_start: 0,
            chunk: Vec::new(),
            variant: None,
            window: FIRST,
        })
    }

    pub async fn book(
        ctx: &Ctx,
        stream: &str,
        stop: tokio::sync::watch::Receiver<()>,
    ) -> Result<Self, ApiError> {
        let mut parts = stream.split(':');
        let source = parts.next().ok_or_else(bad)?;
        let id = parts.next().ok_or_else(bad)?;
        let track = parts
            .next()
            .ok_or_else(bad)?
            .parse::<u64>()
            .map_err(|_| bad())?;
        let valid = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if parts.next().is_some() || !valid(id) || (source != "local" && !valid(source)) {
            return Err(bad());
        }
        let mut reader = Self {
            ctx: ctx.clone(),
            runtime: Handle::current(),
            label: None,
            source: source.into(),
            id: id.into(),
            track: Some(track),
            cache: Cache::default(),
            background: false,
            cancelled: None,
            length: 0,
            offset: 0,
            chunk_start: 0,
            chunk: vec![],
            variant: None,
            window: CHUNK,
        };
        reader.fetch().await.map_err(|_| failed())?;
        if source != "local" {
            reader.cancelled = Some(stop);
        }
        Ok(reader)
    }
    pub(super) fn playback_lease(&mut self) -> tokio::sync::watch::Sender<()> {
        let (tx, rx) = tokio::sync::watch::channel(());
        self.cancelled = Some(rx);
        tx
    }

    async fn fetch(&mut self) -> io::Result<()> {
        let Some(mut cancelled) = self.cancelled.take() else {
            return self.range(false).await;
        };
        // The decoder runs on its own thread. During a Wi-Fi to VPN handoff
        // keep it alive at the exact byte offset, while allowing stop, seek
        // or a queue replacement to cancel even an in-flight range.
        let result = tokio::select! {
            biased;
            _=cancelled.changed()=>return Err(io::Error::new(io::ErrorKind::ConnectionAborted,"Playback cancelled")),
            r=tokio::time::timeout(Duration::from_secs(75),self.range(true))=>r
                .map_err(|_|io::Error::new(io::ErrorKind::TimedOut,"Playback connection interrupted"))?,
        };
        self.cancelled = Some(cancelled);
        result
    }

    async fn range(&mut self, established: bool) -> io::Result<()> {
        let cache = self.cache.clone();
        let foreground = self.track.is_none() && !self.background;
        if foreground && self.variant.is_some() && cache.read(self) {
            return Ok(());
        }
        let (engine, method, params) = if let Some(track) = self.track {
            let (e, m) = if self.source == "local" {
                ("bookshelf", "read_track")
            } else {
                ("server", "bookshelf")
            };
            (
                e,
                m,
                json!({"op":"read","id":self.id,"source":self.source,"track":track,"offset":self.offset}),
            )
        } else {
            (
                "server",
                "stream_read",
                json!({"source":self.source,"id":self.id,"offset":self.offset,"bytes":self.window,"variant":self.variant,"playback":true,"accept_opus":true,"require_opus":true,"prefetch":self.background,"low_bandwidth":true}),
            )
        };
        let start = std::time::Instant::now();
        let mut delays = [150, 400, 1000].into_iter();
        let reply = loop {
            match self.ctx.ask(engine, method, params.clone()).await {
                Outcome::Ok(v) => break v,
                Outcome::Error(e)
                    if (self.track.is_none() || self.source != "local")
                        && matches!(
                            e.code,
                            ErrorCode::Timeout | ErrorCode::Busy | ErrorCode::Failed
                        ) =>
                {
                    if foreground && cache.read(self) {
                        return Ok(());
                    }
                    if (foreground || self.track.is_some())
                        && (established
                            || start.elapsed() < Duration::from_secs(4)
                            || (e.code == ErrorCode::Busy
                                && start.elapsed() < Duration::from_secs(25)))
                        && let Some(ms) = delays.next().or_else(|| established.then_some(2000))
                    {
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        if foreground && cache.read(self) {
                            return Ok(());
                        }
                        continue;
                    }
                    return Err(io::Error::other("Server audio unavailable"));
                }
                Outcome::Error(e) if self.track.is_none() && e.code == ErrorCode::NotFound => {
                    return Err(io::ErrorKind::NotFound.into());
                }
                Outcome::Error(_) => {
                    if self.track.is_none() {
                        cache.deny(&self.source);
                    }
                    return Err(io::Error::other("Server audio unavailable"));
                }
            }
        };
        let length = reply["length"]
            .as_u64()
            .filter(|&v| v > self.offset && v <= i64::MAX as u64)
            .ok_or_else(invalid)?;
        if self.length != 0 && self.length != length
            || reply["offset"].as_u64() != Some(self.offset)
        {
            return Err(invalid());
        }
        let encoded = reply["data"]
            .as_str()
            .filter(|s| s.len() <= CHUNK.div_ceil(3) * 4)
            .ok_or_else(invalid)?;
        let chunk = STANDARD.decode(encoded).map_err(|_| invalid())?;
        let mut expected = CHUNK;
        if self.track.is_none() {
            let token = reply["variant"].as_str().ok_or_else(invalid)?;
            if !token.starts_with("opus-")
                || token.len() > 128
                || self.variant.as_deref().is_some_and(|old| old != token)
            {
                return Err(invalid());
            }
            self.variant = Some(token.into());
            expected = self.window;
            self.window = next_window(self.window, start.elapsed().as_millis());
        }
        if chunk.len() as u64 != (length - self.offset).min(expected as u64) {
            return Err(invalid());
        }
        self.length = length;
        self.chunk = chunk;
        self.chunk_start = self.offset;
        if self.track.is_none() {
            if self.offset == 0 {
                let track = &reply["track"];
                self.label = track["title"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && s.len() <= 4096)
                    .map(|title| {
                        let artist = track["artist"]
                            .as_str()
                            .filter(|s| s.len() <= 4096)
                            .unwrap_or_default();
                        (title.to_owned(), artist.to_owned())
                    });
            }
            cache.store(self)
        }
        Ok(())
    }
}

impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.offset >= self.length {
            return Ok(0);
        }
        if self.offset < self.chunk_start
            || self.offset - self.chunk_start >= self.chunk.len() as u64
        {
            self.runtime.clone().block_on(self.fetch())?;
        }
        let from = (self.offset - self.chunk_start) as usize;
        let count = out.len().min(self.chunk.len() - from);
        out[..count].copy_from_slice(&self.chunk[from..from + count]);
        self.offset += count as u64;
        Ok(count)
    }
}
impl Seek for Reader {
    fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
        self.offset = match at {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(delta) => self.offset.checked_add_signed(delta),
            SeekFrom::End(delta) => self.length.checked_add_signed(delta),
        }
        .ok_or_else(invalid)?;
        Ok(self.offset)
    }
}
impl decode::MediaSource for Reader {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn book_retries_same_offset_after_network_change() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut r = Reader::new(
            &ctx,
            &format!("server:{}:book", "a".repeat(64)),
            Cache::default(),
        )
        .unwrap();
        r.track = Some(1);
        r.offset = 42;
        r.length = 45;
        let _lease = r.playback_lease();
        let key = "server.bookshelf".to_string();
        core.replies.lock().unwrap().insert(
            key.clone(),
            Outcome::Error(ApiError::new(ErrorCode::Timeout, "Handoff")),
        );
        let (result, ()) = tokio::join!(r.fetch(), async {
            tokio::time::sleep(Duration::from_millis(70)).await;
            core.replies.lock().unwrap().insert(
                key,
                Outcome::Ok(json!({"offset":42,"length":45,"data":STANDARD.encode([1,2,3])})),
            );
        });
        result.unwrap();
        assert_eq!(r.chunk, [1, 2, 3]);
        assert!(core.calls.lock().unwrap().len() >= 2);
    }
    #[tokio::test]
    async fn android_deck_ranges_read_only_library_paths_and_reauthorize_eof() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("song");
        let audio = vec![17u8; CHUNK + 3];
        std::fs::write(&file, &audio).unwrap();
        for (id, method, row) in [
            ("local", "library.song", json!({"path":file})),
            (
                "server:paired:fixture",
                "library.download_path",
                json!(file),
            ),
        ] {
            let core = Arc::new(FakeCore::default());
            let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
            let cache = Rolling::default().shared();
            core.replies
                .lock()
                .unwrap()
                .insert("server.dj_scope".into(), Outcome::Ok(json!("adult")));
            core.replies
                .lock()
                .unwrap()
                .insert(method.into(), Outcome::Ok(row));
            let mut p = json!({"song":id,"local":true,"offset":0,"path":"untrusted"});
            let first = dj_audio(&ctx, cache.clone(), p.clone()).await.unwrap();
            assert_eq!(first["data"], STANDARD.encode(&audio[..CHUNK]));
            assert!(serde_json::to_vec(&first).unwrap().len() < 512 * 1024);
            for k in ["scope", "variant", "length"] {
                p[k] = first[k].clone();
            }
            p["offset"] = json!(CHUNK);
            let end = dj_audio(&ctx, cache.clone(), p.clone()).await.unwrap();
            assert_eq!(end["data"], STANDARD.encode(&audio[CHUNK..]));
            p["offset"] = json!(audio.len());
            assert_eq!(
                dj_audio(&ctx, cache.clone(), p.clone()).await.unwrap()["data"],
                ""
            );
            core.replies.lock().unwrap().insert(
                method.into(),
                Outcome::error(ErrorCode::Denied, "Restricted"),
            );
            assert_eq!(
                dj_audio(&ctx, cache, p).await.unwrap_err().code,
                ErrorCode::Denied
            );
        }
    }

    #[tokio::test]
    async fn music_requires_opus_even_with_legacy_original_setting_and_cache() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        ctx.settings().set(json!({"low_bandwidth":false})).unwrap();
        let song = format!("server:{}:test", "a".repeat(64));
        let mut rolling = Rolling::default();
        let cache = rolling.focus(&song);
        let mut old = Reader::new(&ctx, &song, cache.clone()).unwrap();
        old.length = 3;
        old.variant = Some("mp3-test".into());
        old.chunk = vec![1, 2, 3];
        cache.store(&old);
        for variant in ["original", "mp3-test", "opus-test"] {
            core.replies.lock().unwrap().insert(
                "server.stream_read".into(),
                Outcome::Ok(json!({"offset":0,"length":3,"data":"BAUG","variant":variant})),
            );
            let result = Reader::open(&ctx, &song, cache.clone()).await;
            assert_eq!(result.is_ok(), variant == "opus-test");
            let calls = core.calls.lock().unwrap();
            let query = &calls.last().unwrap().params;
            assert_eq!(query["require_opus"], true);
            assert_eq!(query["bytes"], FIRST);
        }
    }

    #[tokio::test]
    async fn deck_requires_opus_even_with_cached_original() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let song = format!("server:{}:test", "a".repeat(64));
        let cache = Rolling::default().focus(&song);
        let mut r = Reader::new(&ctx, &song, cache.clone()).unwrap();
        r.length = 3;
        r.variant = Some("original".into());
        r.chunk = vec![1, 2, 3];
        cache.store(&r);
        core.replies
            .lock()
            .unwrap()
            .insert("server.dj_scope".into(), Outcome::Ok(json!("adult")));
        for variant in ["original", "mp3-test", "opus-test"] {
            core.replies.lock().unwrap().insert(
                "server.stream_read".into(),
                Outcome::Ok(json!({"offset":0,"length":3,"data":"BAUG","variant":variant})),
            );
            let result = dj_audio(&ctx, cache.clone(), json!({"song":song,"offset":0})).await;
            assert_eq!(result.is_ok(), variant == "opus-test");
            let query = core.calls.lock().unwrap().last().unwrap().params.clone();
            assert_eq!(query["offset"], 0);
            assert_eq!(query["require_opus"], true);
            assert_eq!(query["bytes"], 65536);
            assert!(query["variant"].is_null());
        }
    }
    #[tokio::test]
    async fn deck_cache_requires_active_profile_and_live_authorization() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let song = format!("server:{}:test", "a".repeat(64));
        let mut rolling = Rolling::default();
        let cache = rolling.focus(&song);
        let mut r = Reader::new(&ctx, &song, cache.clone()).unwrap();
        r.length = 3;
        r.variant = Some("opus-test".into());
        r.chunk = vec![1, 2, 3];
        cache.store(&r);
        let p = json!({"song":song,"offset":0});
        core.replies
            .lock()
            .unwrap()
            .insert("server.dj_scope".into(), Outcome::Ok(json!("adult")));
        core.replies.lock().unwrap().insert(
            "server.stream_read".into(),
            Outcome::Ok(json!({"data":"","offset":3,"length":3,"variant":"opus-test"})),
        );
        let first = dj_audio(&ctx, cache.clone(), p.clone()).await.unwrap();
        assert_eq!(first["data"], "AQID");
        assert_eq!(
            core.calls.lock().unwrap().last().unwrap().params["require_opus"],
            true
        );
        assert_eq!(
            core.calls.lock().unwrap().last().unwrap().params["offset"],
            3
        );
        core.replies
            .lock()
            .unwrap()
            .insert("server.dj_scope".into(), Outcome::Ok(json!("child")));
        let restart = json!({"song":song,"offset":0,"compact":true,"scope":"child"});
        core.replies.lock().unwrap().insert(
            "server.stream_read".into(),
            Outcome::Ok(json!({"data":"Ag==","offset":0,"length":1,"variant":"opus-compact"})),
        );
        assert_eq!(
            dj_audio(&ctx, cache.clone(), restart).await.unwrap()["data"],
            "Ag=="
        );
        let q = core.calls.lock().unwrap().last().unwrap().params.clone();
        assert_eq!(q["offset"], 0);
        assert_eq!(q["require_opus"], true);
        let next =
            json!({"song":song,"offset":1,"length":3,"variant":"opus-test","scope":first["scope"]});
        assert_eq!(
            dj_audio(&ctx, cache.clone(), next).await.unwrap_err().code,
            ErrorCode::Denied
        );
        core.replies.lock().unwrap().insert(
            "server.stream_read".into(),
            Outcome::error(ErrorCode::Denied, "Restricted"),
        );
        assert_eq!(
            dj_audio(&ctx, cache.clone(), p).await.unwrap_err().code,
            ErrorCode::Denied
        );
        assert!(!cache.read(&mut r));
    }

    #[test]
    fn adaptive_window_is_bounded() {
        assert_eq!(next_window(FIRST, 500), FIRST * 2);
        assert_eq!(next_window(CHUNK, 500), CHUNK);
        assert_eq!(next_window(CHUNK, 30), CHUNK / 2);
        assert_eq!(next_window(FIRST, 30), FIRST);
    }
    #[tokio::test]
    async fn streamed_audio_uses_core_and_checks_the_requested_offset() {
        let core = Arc::new(FakeCore::default());
        let dir = tempfile::tempdir().unwrap();
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let song = format!("server:{}:fixture", "a".repeat(64));
        let audio = decode::tone();
        let samples = decode::decode(audio.path()).unwrap();
        let mut bytes = Vec::new();
        decode::write_opus(&mut bytes, 96, 2, |emit| emit(&samples)).unwrap();
        assert!(bytes.len() <= FIRST);
        let reply = |offset| {
            Outcome::Ok(
                json!({"variant":"opus-test","offset":offset,"length":bytes.len(),"data":STANDARD.encode(&bytes),"track":{"title":"First","artist":"Artist"}}),
            )
        };
        core.replies
            .lock()
            .unwrap()
            .insert("server.stream_read".into(), reply(5));
        assert!(Reader::open(&ctx, &song, Cache::default()).await.is_err());
        core.replies
            .lock()
            .unwrap()
            .insert("server.stream_read".into(), reply(0));
        let mut reader = Reader::open(&ctx, &song, Cache::default()).await.unwrap();
        assert_eq!(reader.label, Some(("First".into(), "Artist".into())));
        assert_eq!(
            core.calls.lock().unwrap().last().unwrap().params["prefetch"],
            false
        );
        let mut background = Reader::new(&ctx, &song, Cache::default()).unwrap();
        background.background = true;
        background.fetch().await.unwrap();
        assert_eq!(
            core.calls.lock().unwrap().last().unwrap().params["prefetch"],
            true
        );
        let mut head = [0; 4];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"OggS");
        assert!(reader.seek(SeekFrom::Current(-8)).is_err());
        let stream = episode::Stream::open_server(&ctx, song, 0.).await.unwrap();
        assert!((stream.duration - 1.).abs() < 0.01);
    }
}
