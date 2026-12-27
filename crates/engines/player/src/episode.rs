use super::*;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc::{Receiver, channel, error::TryRecvError};

pub(super) struct Stream {
    pub request: PlayEpisode,
    pub book: Option<Arc<book::Book>>,
    pub duration: f64,
    pub rate: f64,
    rx: Receiver<(Vec<f32>, f64, usize)>,
    _lease: Option<tokio::sync::oneshot::Sender<()>>,
    interrupted: Arc<AtomicBool>,
    start: usize,
    end: usize,
    block: Vec<f32>,
    cursor: usize,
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
        if let Outcome::Ok(Value::String(path)) = ctx
            .ask("library", "download_path", json!({"id":request.episode}))
            .await
        {
            return Self::decode(request, None, vec![(path.into(), seconds)], 1., None, None).await;
        }
        let input = paired::Reader::open(ctx, &request.episode, cache).await?;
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
        // Book reads can cross a network and track boundaries. At 1x, 128 stereo
        // blocks hold 10.9 seconds (4 MiB). Start as soon as the first block arrives.
        let (tx, mut rx) = channel(if book.is_some() { 128 } else { 8 });
        let lease = remote.as_mut().map(paired::Reader::playback_lease);
        let interrupted = Arc::new(AtomicBool::new(false));
        let decode_failed = interrupted.clone();
        let start = request.seconds;
        let first = (request.seconds * RATE as f64).round() as usize;
        let mut speech = book
            .as_ref()
            .map(|b| voice::Speech::new(b.voice))
            .or_else(|| {
                (rate != 1.).then(|| {
                    voice::Speech::new(voice::Settings {
                        rate,
                        ..Default::default()
                    })
                })
            });
        let runtime = tokio::runtime::Handle::current();
        let mut consumed = 0;
        let total = book.as_ref().map_or(0., |b| b.duration);

        std::thread::Builder::new()
            .name("episode-decode".into())
            .spawn(move || {
                let mut output = |block: Vec<f32>, duration: f64| {
                    let (block, end) = if let Some(s) = speech.as_mut() {
                        s.process(&block, false)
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
                    tx.blocking_send((block, duration, first + end))
                        .map_err(|_| "Playback cancelled.".into())
                };
                if let Some(reader) = remote {
                    if decode::source_blocks(Box::new(reader), None, start, output).is_err() {
                        decode_failed.store(true, Ordering::Release);
                    }
                    return;
                }
                for (path, seconds) in files {
                    if tx.is_closed() {
                        break;
                    }
                    if let Some(stream) = path.to_str().and_then(|s| s.strip_prefix("bookstream:"))
                    {
                        let Some(ctx) = ctx.as_ref() else { break };
                        let Ok(reader) = runtime.block_on(paired::Reader::book(ctx, stream)) else {
                            break;
                        };
                        if decode::source_blocks(Box::new(reader), None, seconds, &mut output)
                            .is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    if !path.is_file() || decode::blocks(&path, seconds, &mut output).is_err() {
                        break;
                    }
                }
                if let Some(mut speech) = speech {
                    let (last, end) = speech.process(&[], true);
                    if !last.is_empty() {
                        let _ = tx.blocking_send((last, total, first + end));
                    }
                }
            })
            .map_err(|_| failed())?;
        let (block, duration, end) = rx.recv().await.ok_or_else(failed)?;
        Ok(Self {
            request,
            rate,
            duration: book.as_ref().map_or(duration, |b| b.duration),
            book,
            block,
            rx,
            _lease: lease,
            interrupted,
            cursor: 0,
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
            let (block, _, end) = self.rx.try_recv()?;
            self.start = self.end;
            self.end = end;
            self.block = block;
            self.cursor = 0;
        }
        self.cursor += 2;
        Ok([self.block[self.cursor - 2], self.block[self.cursor - 1]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn books_decode_across_file_boundaries_before_playback_catches_up() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let wav = decode::tone();
        let book = book::Book::from_saved(json!({
            "source":format!("book:{}", "a".repeat(64)), "title":"Fixture", "seconds":0., "duration":2.,
            "tracks":[{"path":wav.path(),"start":0.},{"path":wav.path(),"start":1.}],
            "chapters":[{"title":"One","start":0.},{"title":"Two","start":1.}]
        })).unwrap();
        let stream = Stream::open_book(&ctx, book, 0.).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !stream.rx.is_closed() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(stream.rx.len() > 12);
        assert_eq!(stream.position(), 0);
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
        assert!(m.report().get("advancing_stream").is_none());
        m.episode
            .as_ref()
            .unwrap()
            .interrupted
            .store(false, Ordering::Release);
        m.reset(); // Explicit stop never waits for the next track.
        assert!(m.report().get("advancing_stream").is_none());
    }
}
