use super::*;
use std::path::PathBuf;

#[derive(serde::Deserialize)]
pub(super) struct Book {
    pub source: String,
    tracks: Vec<Track>,
    chapters: Vec<Chapter>,
    pub duration: f64,
    pub seconds: f64,
    pub title: String,
}
#[derive(serde::Deserialize)]
struct Track {
    path: PathBuf,
    start: f64,
}
#[derive(serde::Deserialize)]
struct Chapter {
    start: f64,
    title: String,
}

impl Book {
    pub fn checked(p: Value, origin: &Origin) -> Result<Arc<Self>, ApiError> {
        if !matches!(origin,Origin::Addon{id} if id.as_str()=="bookshelf") {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Only Bookshelf may open a book.",
            ));
        }
        let b: Self = parse(p)?;
        let id = b.source.strip_prefix("book:").ok_or_else(bad)?;
        if id.len() != 64
            || !id.bytes().all(|x| x.is_ascii_hexdigit())
            || !(0.0..b.duration).contains(&b.seconds)
            || b.duration >= usize::MAX as f64 / RATE as f64
        {
            return Err(bad());
        }
        for starts in [
            b.tracks.iter().map(|t| t.start).collect::<Vec<_>>(),
            b.chapters.iter().map(|t| t.start).collect(),
        ] {
            if starts.first() != Some(&0.)
                || starts.windows(2).any(|pair| pair[1] <= pair[0])
                || starts.last().is_some_and(|t| *t >= b.duration)
            {
                return Err(bad());
            }
        }
        for track in &b.tracks {
            let ext = track
                .path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if !track.path.is_absolute()
                || !matches!(
                    ext.as_str(),
                    "mp3" | "m4a" | "m4b" | "flac" | "wav" | "ogg" | "opus"
                )
            {
                return Err(bad());
            }
        }
        Ok(Arc::new(b))
    }
    pub fn files(&self, seconds: f64) -> Vec<(PathBuf, f64)> {
        let i = self
            .tracks
            .partition_point(|t| t.start <= seconds)
            .saturating_sub(1);
        self.tracks[i..]
            .iter()
            .map(|t| (t.path.clone(), (seconds - t.start).max(0.)))
            .collect()
    }
    fn chapter(&self, t: f64) -> usize {
        self.chapters
            .partition_point(|ch| ch.start <= t)
            .saturating_sub(1)
    }
    pub fn target(&self, t: f64, next: bool) -> Result<f64, ApiError> {
        let i = self.chapter(t);
        let index = if next { i + 1 } else { i.saturating_sub(1) };
        self.chapters.get(index).map(|ch| ch.start).ok_or_else(bad)
    }
    pub fn label(&self, t: f64) -> Value {
        json!({"title":self.title,"chapter":self.chapters[self.chapter(t)].title})
    }
    pub fn save(&self, ctx: &Ctx, position: f64) {
        let ctx = ctx.clone();
        let p = json!({"id":&self.source[5..],"position":position.min(self.duration)});
        tokio::spawn(async move {
            ctx.ask("bookshelf", "set_position", p).await;
        });
    }
}
