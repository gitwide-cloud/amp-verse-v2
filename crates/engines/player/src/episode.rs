use super::*;
use std::path::Path;
use tokio::sync::mpsc::{Receiver, channel, error::TryRecvError};

pub(super) struct Stream {
    pub request: PlayEpisode,
    pub book: Option<Arc<book::Book>>,
    pub duration: f64,
    rx: Receiver<(Vec<f32>, f64)>,
    block: Vec<f32>,
    cursor: usize,
}

impl Stream {
    pub async fn open(ctx: &Ctx, request: PlayEpisode) -> Result<Self, ApiError> {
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
        Self::decode(request, None, vec![(path, seconds)]).await
    }
    pub async fn open_book(book: Arc<book::Book>, seconds: f64) -> Result<Self, ApiError> {
        if !(0.0..book.duration).contains(&seconds) {
            return Err(bad());
        }
        let request = PlayEpisode {
            episode: book.source.clone(),
            path: String::new(),
            seconds,
        };
        let files = book.files(seconds);
        Self::decode(request, Some(book), files).await
    }
    async fn decode(
        request: PlayEpisode,
        book: Option<Arc<book::Book>>,
        files: Vec<(std::path::PathBuf, f64)>,
    ) -> Result<Self, ApiError> {
        // Eight 4096-frame stereo blocks bound decoded read-ahead regardless of episode length.
        let (tx, mut rx) = channel(8);

        std::thread::Builder::new()
            .name("episode-decode".into())
            .spawn(move || {
                for (path, seconds) in files {
                    if !path.is_file() {
                        break;
                    }
                    if decode::blocks(&path, seconds, |block, duration| {
                        tx.blocking_send((block, duration))
                            .map_err(|_| "Playback cancelled.".into())
                    })
                    .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|_| failed())?;
        let (block, duration) = rx.recv().await.ok_or_else(failed)?;
        Ok(Self {
            request,
            duration: book.as_ref().map_or(duration, |b| b.duration),
            book,
            block,
            rx,
            cursor: 0,
        })
    }

    pub fn pull(&mut self) -> Result<[f32; 2], TryRecvError> {
        if self.cursor == self.block.len() {
            self.block = self.rx.try_recv()?.0;
            self.cursor = 0;
        }
        self.cursor += 2;
        Ok([self.block[self.cursor - 2], self.block[self.cursor - 1]])
    }
}
