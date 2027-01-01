use super::*;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc::{Receiver, channel, error::TryRecvError};

const MUSIC_START_SECONDS: usize = 5;
const MUSIC_START_BLOCKS: usize = (MUSIC_START_SECONDS * RATE).div_ceil(4096);
// Keep 30 seconds decoded for route changes without raising the five-second startup threshold.
const MUSIC_BUFFER_BLOCKS: usize = (30 * RATE).div_ceil(4096);
const BOOK_BLOCKS: usize = (300 * RATE).div_ceil(4096);

type AudioBlock = (Vec<f32>, f64, usize);

// Keep the five-minute queue off the mixer thread. Only offsets travel through
// the long queue. One slot can be reading and one writing when it is full.
fn book_spool(
    dir: &Path,
    playback: tokio::sync::mpsc::Sender<AudioBlock>,
    interrupted: Arc<AtomicBool>,
    mut voice: voice::Speech,
    first: usize,
) -> std::io::Result<impl FnMut(AudioBlock) -> Result<(), String> + use<>> {
    use std::io::{Read, Seek, SeekFrom, Write};
    const SLOT: usize = 8192 * 4;
    std::fs::create_dir_all(dir)?;
    let file = Arc::new(std::sync::Mutex::new(tempfile::tempfile_in(dir)?));
    let reader = file.clone();
    let (send, receive) = std::sync::mpsc::sync_channel::<(u64, usize, f64, usize)>(BOOK_BLOCKS);
    std::thread::Builder::new()
        .name("book-cache".into())
        .spawn(move || {
            let mut bytes = vec![0; SLOT];
            for (offset, len, duration, end) in receive {
                if playback.is_closed() {
                    break;
                }
                let mut input = reader.lock().unwrap();
                if input
                    .seek(SeekFrom::Start(offset))
                    .and_then(|_| input.read_exact(&mut bytes[..len]))
                    .is_err()
                {
                    interrupted.store(true, Ordering::Release);
                    break;
                }
                drop(input);
                let samples: Vec<f32> = bytes[..len]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|v| f32::from_ne_bytes(*v))
                    .collect();
                let (block, position) = voice.process(&samples, len == 0);
                if !block.is_empty()
                    && playback
                        .blocking_send((block, duration, first + position))
                        .is_err()
                {
                    break;
                }
                if len == 0
                    && end == 0
                    && playback.blocking_send((Vec::new(), duration, 0)).is_err()
                {
                    break;
                }
            }
        })?;
    let mut slot = 0;
    let mut bytes = Vec::with_capacity(SLOT);
    Ok(move |(samples, duration, end): AudioBlock| {
        if samples.len() > SLOT / 4 {
            return Err("Oversized audio block".into());
        }
        bytes.clear();
        bytes.extend(samples.iter().flat_map(|s| s.to_ne_bytes()));
        let offset = (slot * SLOT) as u64;
        let mut output = file.lock().unwrap();
        output
            .seek(SeekFrom::Start(offset))
            .and_then(|_| output.write_all(&bytes))
            .map_err(|e| e.to_string())?;
        drop(output);

        send.send((offset, bytes.len(), duration, end))
            .map_err(|_| "Playback cancelled.".to_owned())?;
        slot = (slot + 1) % (BOOK_BLOCKS + 2);
        Ok(())
    })
}

pub(super) struct Stream {
    advance: std::sync::mpsc::Sender<()>,
    pub request: PlayEpisode,
    pub book: Option<Arc<book::Book>>,
    pub duration: f64,
    pub label: Option<(String, String)>,
    pub rate: f64,
    rx: Receiver<(Vec<f32>, f64, usize)>,
    _lease: Option<tokio::sync::watch::Sender<()>>,
    interrupted: Arc<AtomicBool>,
    start: usize,
    end: usize,
    block: Vec<f32>,
    cursor: usize,
    refilling: bool,
}

impl Stream {
    pub async fn open(ctx: &Ctx, request: PlayEpisode) -> Result<Self, ApiError> {
        Self::open_at_rate(ctx, request, 1.).await
    }
    pub async fn open_at_rate(
        ctx: &Ctx,
        request: PlayEpisode,
        rate: f64,
    ) -> Result<Self, ApiError> {
        if request.episode.len() != 64
            || !request.episode.bytes().all(|b| b.is_ascii_hexdigit())
            || !(0.0..usize::MAX as f64 / RATE as f64).contains(&request.seconds)
        {
            return Err(bad());
        }
        let dir = ctx.data_dir();
        let root = dir
            .parent()
            .ok_or_else(bad)?
            .canonicalize()
            .map_err(|_| failed())?
            .join("podcasts")
            .join("downloads");
        let path = Path::new(&request.path)
            .canonicalize()
            .map_err(|_| failed())?;
        if path.parent() != Some(root.as_path()) || !path.is_file() {
            return Err(bad());
        }
        let seconds = request.seconds;
        Self::decode(request, None, vec![(path, seconds)], rate, None, None).await
    }
    pub async fn open_book(
        ctx: &Ctx,
        book: Arc<book::Book>,
        seconds: f64,
    ) -> Result<Self, ApiError> {
        if !(0.0..book.duration).contains(&seconds) {
            return Err(bad());
        }
        let request = PlayEpisode {
            episode: book.source.clone(),
            path: String::new(),
            seconds,
        };
        let files = book.files(seconds);
        let rate = book.voice.rate;
        Self::decode(request, Some(book), files, rate, None, Some(ctx.clone())).await
    }
    pub async fn open_server(ctx: &Ctx, id: String, seconds: f64) -> Result<Self, ApiError> {
        Self::open_cached(ctx, id, seconds, paired::Cache::default()).await
    }
    pub async fn open_cached(
        ctx: &Ctx,
        id: String,
        seconds: f64,
        cache: paired::Cache,
    ) -> Result<Self, ApiError> {
        if !(0.0..usize::MAX as f64 / RATE as f64).contains(&seconds) {
            return Err(bad());
        }
        let request = PlayEpisode {
            episode: id,
            path: String::new(),
            seconds,
        };
        let offline = ctx.ask("library", "download_path", json!({"id":request.episode}));
        tokio::pin!(offline);
        let local = tokio::time::timeout(Duration::from_millis(150), &mut offline).await;
        if let Ok(Outcome::Ok(Value::String(path))) = local {
            return Self::decode(request, None, vec![(path.into(), seconds)], 1., None, None).await;
        }
        let input = match paired::Reader::open(ctx, &request.episode, cache).await {
            Ok(input) => input,
            Err(e) => {
                if local.is_err()
                    && let Outcome::Ok(Value::String(path)) = offline.await
                {
                    return Self::decode(
                        request,
                        None,
                        vec![(path.into(), seconds)],
                        1.,
                        None,
                        None,
                    )
                    .await;
                }
                return Err(e);
            }
        };
        Self::decode(request, None, Vec::new(), 1., Some(input), None).await
    }
    async fn decode(
        request: PlayEpisode,
        book: Option<Arc<book::Book>>,
        files: Vec<(std::path::PathBuf, f64)>,
        rate: f64,
        mut remote: Option<paired::Reader>,
        ctx: Option<Ctx>,
    ) -> Result<Self, ApiError> {
        // Five minutes of source audio at 4096 frames per block. Music uses rolling.rs.
        let label = remote.as_ref().and_then(|r| r.label.clone());
        let streaming = remote.is_some();
        let (tx, mut rx) = channel(if streaming { MUSIC_BUFFER_BLOCKS } else { 8 });
        let (ready, buffered) = tokio::sync::oneshot::channel();
        let mut ready = streaming.then_some(ready);
        let (advance, boundary) = std::sync::mpsc::channel();
        let (book_lease, book_stop) = tokio::sync::watch::channel(());
        let lease = remote
            .as_mut()
            .map(paired::Reader::playback_lease)
            .or_else(|| book.as_ref().map(|_| book_lease));
        let interrupted = Arc::new(AtomicBool::new(false));
        let decode_failed = interrupted.clone();
        let start = request.seconds;
        let first = (request.seconds * RATE as f64).round() as usize;
        let mut speech = (book.is_none() && rate != 1.).then(|| {
            voice::Speech::new(voice::Settings {
                rate,
                ..Default::default()
            })
        });
        let mut spool = if let Some(book) = &book {
            Some(
                book_spool(
                    &cache_dir(ctx.as_ref().ok_or_else(failed)?),
                    tx.clone(),
                    interrupted.clone(),
                    voice::Speech::new(book.voice),
                    first,
                )
                .map_err(|_| failed())?,
            )
        } else {
            None
        };
        let runtime = tokio::runtime::Handle::current();
        let mut consumed = 0;
        let total = book.as_ref().map_or(0., |b| b.duration);

        std::thread::Builder::new()
            .name("episode-decode".into())
            .spawn(move || {
                let mut output = |block: Vec<f32>, duration: f64| {
                    if let Some(write) = &mut spool {
                        return write((block, duration, 0))
                            .inspect_err(|_| decode_failed.store(true, Ordering::Release));
                    }
                    let (block, end) = if let Some(s) = speech.as_mut() {
                        s.process(&block, block.is_empty())
                    } else {
                        consumed += block.len() / 2;
                        (block, consumed)
                    };
                    if block.is_empty() {
                        return if tx.is_closed() {
                            Err("Playback cancelled.".into())
                        } else {
                            Ok(())
                        };
                    }
                    if end >= MUSIC_START_SECONDS * RATE
                        && let Some(signal) = ready.take()
                    {
                        let _ = signal.send(());
                    }
                    tx.blocking_send((block, duration, first + end))
                        .map_err(|_| "Playback cancelled.".into())
                };
                if let Some(reader) = remote {
                    if decode::source_blocks(Box::new(reader), None, start, output).is_err() {
                        decode_failed.store(true, Ordering::Release);
                    }
                    return;
                }
                for (index, (path, seconds)) in files.into_iter().enumerate() {
                    if index > 0 {
                        // Flush speech, then wait for playback to consume the file boundary.
                        if output(Vec::new(), total).is_err() || boundary.recv().is_err() {
                            return;
                        }
                    }
                    if tx.is_closed() {
                        break;
                    }
                    if let Some(stream) = path.to_str().and_then(|s| s.strip_prefix("bookstream:"))
                    {
                        let Some(ctx) = ctx.as_ref() else { break };
                        let Ok(reader) =
                            runtime.block_on(paired::Reader::book(ctx, stream, book_stop.clone()))
                        else {
                            break;
                        };
                        if decode::source_blocks(Box::new(reader), None, seconds, &mut output)
                            .is_err()
                        {
                            decode_failed.store(true, Ordering::Release);
                            break;
                        }
                        continue;
                    }
                    if !path.is_file() || decode::blocks(&path, seconds, &mut output).is_err() {
                        break;
                    }
                }
                if let Some(mut write) = spool {
                    if write((Vec::new(), total, 1)).is_err() {
                        decode_failed.store(true, Ordering::Release);
                    }
                } else if let Some(mut speech) = speech {
                    let (last, end) = speech.process(&[], true);
                    if !last.is_empty() {
                        let _ = tx.blocking_send((last, total, first + end));
                    }
                }
            })
            .map_err(|_| failed())?;
        let (block, duration, end) = rx.recv().await.ok_or_else(failed)?;
        if block.is_empty() {
            return Err(failed());
        }
        if streaming {
            // EOF closes the signal for short tracks. Bound the extra wait on slow links.
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(MUSIC_START_SECONDS as u64),
                buffered,
            )
            .await;
        }
        Ok(Self {
            label,
            request,
            rate,
            duration: book.as_ref().map_or(duration, |b| b.duration),
            book,
            block,
            rx,
            advance,
            _lease: lease,
            interrupted,
            cursor: 0,
            refilling: false,
            start: first,
            end,
        })
    }

    pub(super) fn interrupted(&self) -> bool {
        self.interrupted.load(Ordering::Acquire)
    }
    pub fn position(&self) -> usize {
        self.start
            + ((self.end - self.start) as f64 * self.cursor as f64 / self.block.len() as f64)
                .round() as usize
    }
    pub fn pull(&mut self) -> Result<[f32; 2], TryRecvError> {
        if self.cursor == self.block.len() {
            let (block, _, end) = next_block(&mut self.rx, &mut self.refilling)?;
            if block.is_empty() {
                let _ = self.advance.send(());
                return Err(TryRecvError::Empty);
            }
            self.start = self.end;
            self.end = end;
            self.block = block;
            self.cursor = 0;
        }
        self.cursor += 2;
        Ok([self.block[self.cursor - 2], self.block[self.cursor - 1]])
    }
}

fn next_block(
    rx: &mut Receiver<AudioBlock>,
    refilling: &mut bool,
) -> Result<AudioBlock, TryRecvError> {
    // A closed decoder can have a short final tail. Drain it through normal EOF.
    if *refilling && rx.len() < MUSIC_START_BLOCKS && !rx.is_closed() {
        return Err(TryRecvError::Empty);
    }
    let block = rx.try_recv();
    *refilling =
        rx.max_capacity() >= MUSIC_START_BLOCKS && matches!(block, Err(TryRecvError::Empty));
    block
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn underrun_waits_for_reserve_but_drains_a_short_tail() {
        let (tx, mut rx) = channel(MUSIC_BUFFER_BLOCKS);
        let mut filling = false;
        assert!(next_block(&mut rx, &mut filling).is_err());
        for end in 1..=MUSIC_START_BLOCKS {
            tx.try_send((vec![], 0., end)).unwrap();
            if end < MUSIC_START_BLOCKS {
                assert!(next_block(&mut rx, &mut filling).is_err());
            }
        }
        assert_eq!(next_block(&mut rx, &mut filling).unwrap().2, 1);
        filling = true;
        drop(tx);
        assert_eq!(next_block(&mut rx, &mut filling).unwrap().2, 2);
    }
    #[test]
    fn music_start_covers_five_seconds_of_decoder_blocks() {
        assert!((30 * RATE..30 * RATE + 4096).contains(&(MUSIC_BUFFER_BLOCKS * 4096)));
        assert!((5 * RATE..5 * RATE + 4096).contains(&(MUSIC_START_BLOCKS * 4096)));
    }
    #[test]
    fn spool_wraps_without_overwriting_unplayed_samples() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut rx) = channel(8);
        let mut write = book_spool(
            dir.path(),
            tx,
            Arc::new(AtomicBool::new(false)),
            voice::Speech::new(Default::default()),
            0,
        )
        .unwrap();
        let count = BOOK_BLOCKS + 8;
        for i in 0..count {
            write((vec![i as f32 / 4096.; 2], 0., 0)).unwrap();
        }
        drop(write);
        for i in 0..count {
            assert_eq!(rx.blocking_recv().unwrap().0[0], i as f32 / 4096.);
        }
        assert!(rx.blocking_recv().is_none());
    }

    #[tokio::test]
    async fn book_buffer_waits_for_playback_before_opening_next_file() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let wav = decode::tone();
        let book = book::Book::from_saved(json!({
            "source":format!("book:{}", "a".repeat(64)), "title":"Fixture", "seconds":0., "duration":2.,
            "tracks":[{"path":wav.path(),"start":0.},{"path":wav.path(),"start":1.}],
            "chapters":[{"title":"One","start":0.},{"title":"Two","start":1.}]
        })).unwrap();
        let mut stream = Stream::open_book(&ctx, book, 0.).await.unwrap();
        assert_eq!(BOOK_BLOCKS, 3516);
        assert_eq!(stream.rx.max_capacity(), 8);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while stream.rx.len() < 8 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(!stream.rx.is_closed());
        assert_eq!(stream.position(), 0);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while stream.position() < RATE || stream.rx.is_empty() {
                if stream.position() < RATE && stream.pull().is_ok() {
                    continue;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(stream.pull(), Err(TryRecvError::Empty));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while stream.rx.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(stream.pull().is_ok());
    }

    #[tokio::test]
    async fn interrupted_network_audio_is_not_the_end_of_a_song() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let wav = decode::tone();
        core.replies.lock().unwrap().insert(
            "library.download_path".into(),
            Outcome::Ok(json!(wav.path())),
        );
        let id = format!("server:{}:fixture", "e".repeat(64));
        let stream = Stream::open_server(&ctx, id.clone(), 0.).await.unwrap();
        let mut m = Mixer {
            ids: vec![id, "next".into()],
            episode: Some(stream),
            ..Default::default()
        };
        assert_eq!(m.stream_boundary().unwrap().1, 1);
        assert_eq!(m.report()["advancing_stream"], true);
        m.episode
            .as_ref()
            .unwrap()
            .interrupted
            .store(true, Ordering::Release);
        assert!(m.stream_boundary().is_none());
        assert_eq!(m.report()["stream_interrupted"], true);
        assert!(m.report().get("advancing_stream").is_none());
        m.episode
            .as_ref()
            .unwrap()
            .interrupted
            .store(false, Ordering::Release);
        m.reset();
        assert!(m.report().get("stream_interrupted").is_none()); // Explicit stop never waits for the next track.
        assert!(m.report().get("advancing_stream").is_none());
    }
}
