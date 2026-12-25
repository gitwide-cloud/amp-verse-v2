use super::*;
use std::path::Path;
use tokio::sync::mpsc::{Receiver, channel, error::TryRecvError};

pub(super) struct Stream {
    pub request: PlayEpisode,
    pub book: Option<Arc<book::Book>>,
    pub duration: f64,
    pub rate: f64,
    rx: Receiver<(Vec<f32>, f64, usize)>,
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
        remote: Option<paired::Reader>,
        ctx: Option<Ctx>,
    ) -> Result<Self, ApiError> {
        // Eight 4096-frame stereo blocks bound decoded read-ahead regardless of episode length.
        let (tx, mut rx) = channel(8);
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
                    let _ = decode::source_blocks(Box::new(reader), None, start, output);
                    return;
                }
                for (path, seconds) in files {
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
            cursor: 0,
            start: first,
            end,
        })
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
