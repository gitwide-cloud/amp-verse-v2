use super::*;
use std::path::Path;
use tokio::sync::mpsc::{Receiver, channel, error::TryRecvError};

pub(super) struct Stream {
    pub request: PlayEpisode,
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
        // Eight 4096-frame stereo blocks bound decoded read-ahead regardless of episode length.
        let (tx, mut rx) = channel(8);
        let seconds = request.seconds;
        std::thread::Builder::new()
            .name("episode-decode".into())
            .spawn(move || {
                let _ = decode::blocks(&path, seconds, |block, duration| {
                    tx.blocking_send((block, duration))
                        .map_err(|_| "Playback cancelled.".into())
                });
            })
            .map_err(|_| failed())?;
        let (block, duration) = rx.recv().await.ok_or_else(failed)?;
        Ok(Self {
            request,
            duration,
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
