//! Only save playback metadata. A view change never opens a device or decoder.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    summary: PlaybackMemory,
    original: Vec<usize>,
    source: Source,
}

#[derive(Clone, Serialize, Deserialize)]
enum Source {
    Music,
    Book(Value),
    Podcast(PlayEpisode, f64),
}

#[derive(Default)]
pub(super) struct Memory {
    ctx: Option<Ctx>,
    items: Vec<Saved>,
}

impl Memory {
    pub(super) fn load(ctx: Ctx) -> Self {
        let items = std::fs::read(ctx.data_dir().join("playback.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            ctx: Some(ctx),
            items,
        }
    }
    fn find(&self, owner: PlaybackOwner, id: Option<&str>) -> Option<&Saved> {
        self.items
            .iter()
            .rev()
            .find(|s| s.summary.owner == owner && id.is_none_or(|key| s.summary.id == key))
    }
    pub(super) fn summary(&self) -> Value {
        let last = |owner| self.find(owner, None).map(|s| &s.summary);
        json!({"music":last(PlaybackOwner::Music),"bookshelf":last(PlaybackOwner::Bookshelf),"podcasts":last(PlaybackOwner::Podcasts)})
    }
    fn persist(&self, ctx: &Ctx) -> std::io::Result<()> {
        let dir = ctx.data_dir();
        std::fs::create_dir_all(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        use std::io::Write;
        file.write_all(&serde_json::to_vec(&self.items)?)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("playback.json"))?;
        Ok(())
    }
}

impl Mixer {
    fn saved(&self, skip: Option<PlaybackOwner>) -> Option<Saved> {
        if self.file.is_some() || self.status == Status::Stopped {
            return None;
        }
        let seconds = self.position().seconds;
        let (owner, id, source) = match &self.episode {
            Some(s) if s.book.is_some() => {
                let book = s.book.as_ref()?;
                let mut data = serde_json::to_value(book.as_ref()).ok()?;
                data["speed"] = json!(book.voice.rate);
                data["seconds"] = json!(seconds);
                (
                    PlaybackOwner::Bookshelf,
                    book.source.strip_prefix("book:")?.to_owned(),
                    Source::Book(data),
                )
            }
            Some(s) if !s.request.episode.starts_with("server:") => {
                let mut req = s.request.clone();
                req.seconds = seconds;
                (
                    PlaybackOwner::Podcasts,
                    req.episode.clone(),
                    Source::Podcast(req, s.rate),
                )
            }
            _ => (
                PlaybackOwner::Music,
                self.ids.get(self.index)?.clone(),
                Source::Music,
            ),
        };
        if skip == Some(owner) {
            return None;
        }
        let music = owner == PlaybackOwner::Music;
        Some(Saved {
            summary: PlaybackMemory {
                owner,
                id,
                seconds,
                ids: if music { self.ids.clone() } else { vec![] },
                queue_index: music.then_some(self.index),
                list_id: self.list.clone(),
                smart: self.smart,
                shuffle: self.settings.shuffle,
                repeat: self.settings.repeat,
            },
            original: if music { self.original.clone() } else { vec![] },
            source,
        })
    }
}

impl Player {
    pub(super) fn remember(&mut self, skip: Option<PlaybackOwner>) {
        let Some(ctx) = self.memory.ctx.as_ref() else {
            return;
        };
        let saved = {
            let mut m = self.mixer.lock().unwrap();
            let Some(saved) = m.saved(skip) else { return };
            m.status = Status::Paused;
            m.checkpoint(ctx);
            saved
        };
        self.memory.items.retain(|s| {
            s.summary.owner != saved.summary.owner
                || (s.summary.owner != PlaybackOwner::Music && s.summary.id != saved.summary.id)
        });
        self.memory.items.push(saved);
        if self.memory.persist(ctx).is_err() {
            ctx.announce(
                "player.memory_error",
                json!({"message":"Could not save playback position."}),
            );
        }
    }
    pub(super) async fn restore(&mut self, ctx: &Ctx, p: Restore) -> Result<Value, ApiError> {
        let Saved {
            summary: s,
            original,
            source,
        } = self
            .memory
            .find(p.owner, p.id.as_deref())
            .cloned()
            .ok_or_else(|| {
                ApiError::new(ErrorCode::NotFound, "No saved playback for this item.")
            })?;
        let index = s.queue_index.unwrap_or_default();
        if !(0.0..usize::MAX as f64 / RATE as f64).contains(&s.seconds) {
            return Err(bad());
        }
        let frame = (s.seconds * RATE as f64).round() as usize;
        if s.owner != PlaybackOwner::Music
            && (!s.ids.is_empty() || !original.is_empty() || s.queue_index.is_some())
        {
            return Err(bad());
        }
        let (clip, stream) = match source {
            Source::Music if s.owner == PlaybackOwner::Music => {
                if s.ids.get(index) != Some(&s.id) || (s.smart && s.repeat == Repeat::All) {
                    return Err(bad());
                }
                if !original.is_empty() {
                    let mut sorted = original.clone();
                    sorted.sort_unstable();
                    if sorted.into_iter().ne(0..s.ids.len()) {
                        return Err(bad());
                    }
                }
                if s.id.starts_with("server:") {
                    (
                        None,
                        Some(episode::Stream::open_server(ctx, s.id.clone(), s.seconds).await?),
                    )
                } else {
                    let clip = load(ctx, &s.id).await?;
                    if frame >= clip.frames() {
                        return Err(bad());
                    }
                    (Some(clip), None)
                }
            }
            Source::Book(data) if s.owner == PlaybackOwner::Bookshelf => {
                let book = book::Book::from_saved(data)?;
                if book.source.strip_prefix("book:") != Some(s.id.as_str()) {
                    return Err(bad());
                }
                (
                    None,
                    Some(episode::Stream::open_book(ctx, book, s.seconds).await?),
                )
            }
            Source::Podcast(req, rate)
                if s.owner == PlaybackOwner::Podcasts
                    && req.episode == s.id
                    && req.seconds == s.seconds
                    && (0.5..=3.).contains(&rate) =>
            {
                (
                    None,
                    Some(episode::Stream::open_at_rate(ctx, req, rate).await?),
                )
            }
            _ => return Err(bad()),
        };
        if self
            .output
            .as_ref()
            .is_none_or(|d| d.lock().unwrap().failed())
        {
            let device = self.mixer.lock().unwrap().settings.device_id.clone();
            self.open(&device)?;
        }
        self.remember(None);
        let state = {
            let mut m = self.mixer.lock().unwrap();
            m.reset();
            m.ids = s.ids;
            m.original = original;
            m.list = s.list_id;
            m.smart = s.smart;
            m.settings.shuffle = s.shuffle;
            m.settings.repeat = s.repeat;
            m.index = index;
            m.frame = frame;
            m.current = clip;
            m.episode = stream;
            m.status = Status::Paused;
            m.changed(ctx, true);
            ctx.announce("player.position", m.position());
            m.report()
        };
        self.watch(ctx.clone());
        Ok(state)
    }
}
