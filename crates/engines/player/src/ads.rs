use super::*;

#[derive(Default)]
pub(super) struct Schedule {
    segments: Vec<SkipSegment>,
    ignored: Vec<f64>,
    generation: u64,
    pending: bool,
    ready: Option<(SkipSegment, episode::Stream)>,
    previous: Option<(SkipSegment, episode::Stream)>,
}
impl Schedule {
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = false;
        self.ready = None;
    }
    pub fn reset(&mut self) {
        self.invalidate();
        self.segments.clear();
        self.ignored.clear();
        self.previous = None;
    }
    pub fn install(&mut self, mut segments: Vec<SkipSegment>) {
        self.invalidate();
        segments.retain(|s| {
            s.start.is_finite()
                && s.start >= 0.
                && (10.0..=180.).contains(&(s.end - s.start))
                && (0.7..=1.).contains(&s.confidence)
        });
        segments.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.segments = segments;
    }
    pub fn seek(&mut self, seconds: f64) {
        self.invalidate();
        if self
            .segments
            .iter()
            .any(|s| (s.start - seconds).abs() < 0.01)
        {
            self.ignored.push(seconds)
        }
    }
    pub fn advance(&mut self, stream: &mut episode::Stream, frame: &mut usize) {
        if let Some((segment, _)) = &self.ready
            && *frame >= (segment.start * RATE as f64).round() as usize
        {
            let (segment, next) = self.ready.take().unwrap();
            *frame = next.position();
            self.previous = Some((segment, std::mem::replace(stream, next)));
        }
    }
}
impl Mixer {
    pub(super) fn check_ads(&mut self, ctx: &Ctx, mixer: &Arc<Mutex<Mixer>>) {
        let Some(stream) = &self.episode else { return };
        if stream.book.is_some() {
            return;
        }
        if let Some((s, _)) = self.ads.previous.take() {
            ctx.announce(
                "player.skipped",
                json!({"start":s.start,"end":s.end,"reason":"ad"}),
            );
            let ctx = ctx.clone();
            let id = stream.request.episode.clone();
            tokio::spawn(async move {
                ctx.ask(
                    "podcasts",
                    "set_progress",
                    json!({"episode":id,"seconds":s.end}),
                )
                .await;
            });
        }
        if self.ads.pending || self.ads.ready.is_some() {
            return;
        }
        let pos = self.position().seconds;
        let Some(segment) = self
            .ads
            .segments
            .iter()
            .find(|s| {
                pos + 2. >= s.start
                    && pos < s.end
                    && !self.ads.ignored.iter().any(|t| (s.start - t).abs() < 0.01)
            })
            .cloned()
        else {
            return;
        };
        self.ads.pending = true;
        let generation = self.ads.generation;
        let mut request = stream.request.clone();
        request.seconds = segment.end;
        let mixer = mixer.clone();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let result = episode::Stream::open(&ctx, request).await;
            let mut m = mixer.lock().unwrap();
            if m.ads.generation != generation {
                return;
            }
            m.ads.pending = false;
            match result {
                Ok(next) if m.position().seconds < segment.end => {
                    m.ads.ready = Some((segment, next))
                }
                Err(_) => m.ads.ignored.push(segment.start),
                _ => {}
            }
        });
    }
}
