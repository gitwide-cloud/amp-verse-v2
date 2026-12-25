use super::*;

#[derive(Default)]
pub(super) struct Schedule {
    segments: Vec<SkipSegment>,
    ignored: Vec<(f64, f64)>,
    last_skip: Option<(f64, f64)>,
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
        self.last_skip = None;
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
        // The toast may refer to an earlier schedule. Ignore the actual skipped
        // range for this play even when analysis has since refined its edges.
        if let Some((start, end)) = self.last_skip
            && (start - seconds).abs() < 0.01
        {
            self.ignored.push((start, end));
            self.last_skip = None;
        }
    }
    pub fn advance(&mut self, stream: &mut episode::Stream, frame: &mut usize) {
        if let Some((segment, _)) = &self.ready
            && *frame >= (segment.start * RATE as f64).round() as usize
        {
            let (segment, next) = self.ready.take().unwrap();
            *frame = next.position();
            self.last_skip = Some((segment.start, segment.end));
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
        let rate = stream.rate;
        let Some(segment) = self
            .ads
            .segments
            .iter()
            .find(|s| {
                pos + 2. * rate >= s.start
                    && pos < s.end
                    && !self
                        .ads
                        .ignored
                        .iter()
                        .any(|&(start, end)| s.start < end && start < s.end)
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
            let result = episode::Stream::open_at_rate(&ctx, request, rate).await;
            let mut m = mixer.lock().unwrap();
            if m.ads.generation != generation {
                return;
            }
            m.ads.pending = false;
            match result {
                Ok(next) if m.position().seconds < segment.end => {
                    m.ads.ready = Some((segment, next))
                }
                Err(_) => m.ads.ignored.push((segment.start, segment.end)),
                _ => {}
            }
        });
    }
}
