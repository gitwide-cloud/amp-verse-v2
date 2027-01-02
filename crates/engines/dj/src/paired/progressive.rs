use super::*;
use amp_pcm::DECODE_BLOCK_SAMPLES as BLOCK;
use std::time::Duration;
use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::{
        OnceLock, Weak,
        atomic::{
            AtomicUsize,
            Ordering::{Acquire, Release},
        },
    },
};

const CAP: usize = amp_pcm::MAX_FRAMES as usize;
const START: usize = 2 * RATE as usize;
const FAILED: usize = usize::MAX;

// Single producer, immutable PCM blocks. No waits, allocation or network on the output thread.
pub(crate) struct Stream {
    blocks: Box<[OnceLock<Vec<f32>>]>,
    buffered: AtomicUsize,
    total: AtomicUsize,
    complete: AtomicBool,
    reconnecting: AtomicBool,
    lease: tokio::sync::watch::Sender<()>,
}

impl Stream {
    fn new() -> Self {
        Self {
            blocks: (0..(CAP * 2).div_ceil(BLOCK))
                .map(|_| OnceLock::new())
                .collect(),
            buffered: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            complete: AtomicBool::new(false),
            reconnecting: AtomicBool::new(false),
            lease: tokio::sync::watch::channel(()).0,
        }
    }
    fn push(&self, samples: Vec<f32>, duration: f64) -> Result<usize, String> {
        let start = self.buffered.load(Acquire);
        if start == FAILED {
            return Err("Deck read failed".into());
        }
        let end = start + samples.len() / 2;
        if end > CAP
            || duration * RATE > CAP as f64
            || !(start * 2).is_multiple_of(BLOCK)
            || samples.is_empty()
            || samples.len() > BLOCK
            || !samples.len().is_multiple_of(2)
        {
            return Err("Invalid DJ buffer length".into());
        }
        self.blocks[start * 2 / BLOCK]
            .set(samples)
            .map_err(|_| "Repeated audio block")?;
        self.total
            .store(end.max((duration * RATE).round() as usize), Release);
        self.buffered.store(end, Release);
        Ok(end)
    }
    pub(crate) fn loading(&self) -> bool {
        !self.complete.load(Acquire)
    }
    pub(crate) fn reconnecting(&self) -> bool {
        self.reconnecting.load(Acquire)
    }
    pub(crate) fn failed(&self) -> bool {
        self.buffered.load(Acquire) == FAILED
    }
    pub(crate) fn frames(&self) -> usize {
        self.total.load(Acquire)
    }
    pub(crate) fn waiting(&self, frame: usize) -> bool {
        self.loading() && frame.saturating_add(2048) >= self.buffered.load(Acquire)
    }
    pub(crate) fn frame(&self, f: usize) -> [f32; 2] {
        let buffered = self.buffered.load(Acquire);
        if f >= buffered || buffered == FAILED {
            return [0.; 2];
        }
        let i = f * 2;
        self.blocks
            .get(i / BLOCK)
            .and_then(OnceLock::get)
            .and_then(|b| b.get(i % BLOCK..i % BLOCK + 2))
            .map_or([0.; 2], |p| [p[0], p[1]])
    }
    pub(crate) fn samples(&self) -> impl Iterator<Item = f32> + '_ {
        self.blocks
            .iter()
            .map_while(OnceLock::get)
            .flatten()
            .copied()
            .take(if self.failed() { 0 } else { self.frames() * 2 })
    }
}

// Keep the decoder at its exact byte offset during a route change. Never hold
// the deck alive across an RPC or sleep, and validate successful replies once.
async fn range(ctx: &Ctx, query: &Value, weak: &Weak<Stream>) -> Result<Value, ApiError> {
    let (mut cancelled, established) = {
        let stream = weak.upgrade().ok_or_else(failed)?;
        if stream.failed() {
            return Err(failed());
        }
        (
            stream.lease.subscribe(),
            stream.buffered.load(Acquire) >= START,
        )
    };
    let retry = async {
        if !established {
            return read(ctx, query).await;
        }
        let mut delays = [150, 400, 1000].into_iter();
        loop {
            match ctx.ask("player", "dj_audio", query).await {
                Outcome::Ok(part) => return Ok(part),
                Outcome::Error(e)
                    if matches!(
                        e.code,
                        ErrorCode::Timeout | ErrorCode::Busy | ErrorCode::Failed
                    ) =>
                {
                    weak.upgrade()
                        .ok_or_else(failed)?
                        .reconnecting
                        .store(true, Release);
                    tokio::time::sleep(Duration::from_millis(delays.next().unwrap_or(2000))).await;
                }
                Outcome::Error(e) => return Err(e),
            }
        }
    };
    let result = tokio::select! {
        biased;
        _ = cancelled.changed() => return Err(failed()),
        result = tokio::time::timeout(Duration::from_secs(75), retry) =>
            result.unwrap_or_else(|_| Err(ApiError::new(ErrorCode::Timeout, "Playback connection interrupted."))),
    };
    if let Some(stream) = weak.upgrade() {
        stream.reconnecting.store(false, Release);
    }
    result
}

// Symphonia probes the end of the Ogg stream for its exact length, then returns
// to the header. Keep the first range, plus the most recent range, for those seeks.
struct Source {
    ctx: Ctx,
    query: Value,
    first: Vec<u8>,
    range: Vec<u8>,
    start: u64,
    pos: u64,
    length: u64,
    stream: Weak<Stream>,
}
impl amp_pcm::MediaSource for Source {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.length)
    }
}
impl Seek for Source {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.pos = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.length.checked_add_signed(n),
        }
        .filter(|n| *n <= self.length)
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}
impl Read for Source {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.length || out.is_empty() {
            return Ok(0);
        }
        if self.stream.strong_count() == 0 {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        let bytes = if self.pos < self.first.len() as u64 {
            &self.first[self.pos as usize..]
        } else {
            if !(self.start..self.start + self.range.len() as u64).contains(&self.pos) {
                self.query["offset"] = json!(self.pos);
                self.range = tokio::runtime::Handle::current()
                    .block_on(range(&self.ctx, &self.query, &self.stream))
                    .and_then(|part| validate(&mut self.query, part))
                    .map_err(|_| {
                        if let Some(s) = self.stream.upgrade() {
                            s.buffered.store(FAILED, Release);
                        }
                        io::ErrorKind::PermissionDenied
                    })?;
                self.start = self.pos;
            }
            &self.range[(self.pos - self.start) as usize..]
        };
        let count = bytes.len().min(out.len());
        out[..count].copy_from_slice(&bytes[..count]);
        self.pos += count as u64;
        Ok(count)
    }
}

pub(crate) async fn open(ctx: &Ctx, song: &str) -> Result<Arc<Stream>, ApiError> {
    let mut query = json!({"song":song,"offset":0,"local":false});
    let first = fetch(ctx, &mut query).await?;
    if !query["variant"]
        .as_str()
        .is_some_and(|v| v.starts_with("opus-"))
    {
        return Err(failed());
    }
    let length = query["length"].as_u64().ok_or_else(failed)?;
    let stream = Arc::new(Stream::new());
    let weak = Arc::downgrade(&stream);
    let source = Source {
        ctx: ctx.clone(),
        query: query.clone(),
        first,
        range: Vec::new(),
        start: 0,
        pos: 0,
        length,
        stream: weak.clone(),
    };
    query["offset"] = json!(length);
    let ctx = ctx.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let mut ready = Some(tx);
        let result =
            amp_pcm::source_blocks(Box::new(source), Some("opus"), 0., |block, duration| {
                let stream = weak.upgrade().ok_or("Deck unloaded")?;
                let end = stream.push(block, duration)?;
                if end >= START
                    && stream.frames() > end
                    && let Some(tx) = ready.take()
                {
                    tx.send(Ok(())).map_err(|_| "Deck unloaded")?;
                }
                Ok(())
            })
            .map_err(|_| failed())
            .and_then(|_| {
                if weak.upgrade().is_none_or(|s| s.failed()) {
                    return Err(failed());
                }
                let check =
                    tokio::runtime::Handle::current().block_on(range(&ctx, &query, &weak))?;
                authorize_end(&query, check)
            });
        if let Some(stream) = weak.upgrade() {
            if result.is_ok() {
                stream.total.store(stream.buffered.load(Acquire), Release);
                stream.complete.store(true, Release);
            } else {
                stream.buffered.store(FAILED, Release);
            }
        }
        if let Some(tx) = ready {
            let _ = tx.send(result);
        }
    });
    rx.await.map_err(|_| failed())??;
    Ok(stream)
}
