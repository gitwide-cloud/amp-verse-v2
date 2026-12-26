//! Seekable, bounded server audio for the decoder thread. No file cache.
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
    cache: Cache,
    background: bool,
    cancelled: Option<tokio::sync::oneshot::Receiver<()>>,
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

impl Reader {
    pub async fn open(ctx: &Ctx, song: &str, cache: Cache) -> Result<Self, ApiError> {
        let mut reader = Self::new(ctx, song, cache.clone())?;
        if cache.resume(&mut reader).await.map_err(|_| failed())? {
            return Ok(reader);
        }
        reader.fetch().await.map_err(|_| failed())?;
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

    pub async fn book(ctx: &Ctx, stream: &str) -> Result<Self, ApiError> {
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
        Ok(reader)
    }
    pub(super) fn playback_lease(&mut self) -> tokio::sync::oneshot::Sender<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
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
            _=&mut cancelled=>return Err(io::Error::new(io::ErrorKind::ConnectionAborted,"Playback cancelled")),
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
                json!({"source":self.source,"id":self.id,"offset":self.offset,"bytes":self.window,"variant":self.variant,"playback":true,"prefetch":self.background,"low_bandwidth":self.ctx.settings().get()["low_bandwidth"]!=false}),
            )
        };
        let start = std::time::Instant::now();
        let mut delays = [150, 400, 1000].into_iter();
        let reply = loop {
            match self.ctx.ask(engine, method, params.clone()).await {
                Outcome::Ok(v) => break v,
                Outcome::Error(e)
                    if self.track.is_none()
                        && matches!(
                            e.code,
                            ErrorCode::Timeout | ErrorCode::Busy | ErrorCode::Failed
                        ) =>
                {
                    if foreground && cache.read(self) {
                        return Ok(());
                    }
                    if foreground
                        && (established || start.elapsed() < Duration::from_secs(4))
                        && let Some(ms) = delays.next().or_else(|| established.then_some(2000))
                    {
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        if cache.read(self) {
                            return Ok(());
                        }
                        continue;
                    }
                    return Err(io::Error::other("Server audio unavailable"));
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
            let token = reply["variant"].as_str().unwrap_or("original");
            if token.len() > 128 || self.variant.as_deref().is_some_and(|old| old != token) {
                return Err(invalid());
            }
            self.variant = Some(token.into());
            if reply["variant"].is_string() {
                expected = self.window;
            }
            self.window = next_window(self.window, start.elapsed().as_millis());
        }
        if chunk.len() as u64 != (length - self.offset).min(expected as u64) {
            return Err(invalid());
        }
        self.length = length;
        self.chunk = chunk;
        self.chunk_start = self.offset;
        if self.track.is_none() {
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
        let bytes = std::fs::read(audio.path()).unwrap();
        let reply = |offset| {
            Outcome::Ok(
                json!({"offset":offset,"length":bytes.len(),"data":STANDARD.encode(&bytes)}),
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
        assert_eq!(&head, b"RIFF");
        assert!(reader.seek(SeekFrom::Current(-8)).is_err());
        let stream = episode::Stream::open_server(&ctx, song, 0.).await.unwrap();
        assert!((stream.duration - 1.).abs() < 0.01);
    }
}
