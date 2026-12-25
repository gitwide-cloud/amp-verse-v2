//! Mirror the final Player mix while Cast has an active receiver.
//! The audio callback never waits for Core or allocates network payloads.
use super::*;
use std::collections::VecDeque;

const FRAME: usize = 2;
const CAPACITY: usize = RATE * FRAME / 5; // 200 ms. Drop oldest audio on lag.

#[derive(serde::Serialize)]
struct Batch<'a> {
    samples: &'a [i16],
}

pub(super) struct Tap {
    samples: Arc<Mutex<VecDeque<i16>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Tap {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Tap {
    pub(super) fn start(ctx: Ctx) -> Self {
        let samples = Arc::new(Mutex::new(VecDeque::<i16>::with_capacity(CAPACITY)));
        let queue = samples.clone();
        let task = tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_millis(20));
            clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut batch = Vec::with_capacity(CAPACITY);
            loop {
                clock.tick().await;
                batch.clear();
                {
                    let Ok(mut q) = queue.lock() else { return };
                    batch.extend(q.drain(..));
                }
                if !batch.is_empty() {
                    let _ = ctx.ask("cast", "push_pcm", Batch { samples: &batch }).await;
                }
            }
        });
        Self { samples, task }
    }
    pub(super) fn capture(&self, out: &[f32]) {
        let Ok(mut q) = self.samples.try_lock() else {
            return;
        };
        let end = out.len() / FRAME * FRAME;
        let latest = &out[end.saturating_sub(CAPACITY)..end];
        let discard = (q.len() + latest.len()).saturating_sub(CAPACITY);
        q.drain(..discard);
        q.extend(latest.iter().map(|s| (s * 32768.).round() as i16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(engine: &str, enabled: bool) -> Request {
        Request {
            id: 1,
            engine: "player".parse().unwrap(),
            method: "cast_tap".into(),
            params: json!({"enabled":enabled}),
            origin: Origin::Engine {
                engine: engine.parse().unwrap(),
            },
        }
    }
    #[tokio::test]
    async fn only_cast_can_receive_the_rendered_stereo_mix_through_core() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("player".parse().unwrap(), dir.path().into());
        let mut player = Player::default();
        let method = player
            .manifest()
            .methods
            .into_iter()
            .find(|s| s.name == "cast_tap")
            .unwrap();
        assert_eq!(method.allowed, vec![OriginKind::Engine]);
        assert_eq!(
            player
                .run(request("remote", true), &ctx)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        assert!(player.mixer.lock().unwrap().tap.is_none());
        core.replies
            .lock()
            .unwrap()
            .insert("cast.push_pcm".into(), Outcome::Ok(Value::Null));
        player.run(request("cast", true), &ctx).await.unwrap();
        let mut rendered = vec![0.; 1920];
        {
            let mut m = player.mixer.lock().unwrap();
            m.current = Some(Clip {
                samples: [0.25, -0.5].repeat(RATE),
                lufs: None,
            });
            m.status = Status::Playing;
            m.render(&mut rendered);
        }
        assert!(rendered.iter().any(|s| *s > 0.));
        tokio::time::timeout(Duration::from_secs(2), async {
            while core.calls.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let call = core.calls.lock().unwrap().pop().unwrap();
        assert!(matches!(call.origin, Origin::Engine{engine} if engine.as_str()=="player"));
        assert_eq!(call.engine.as_str(), "cast");
        assert_eq!(call.method, "push_pcm");
        assert_eq!(
            call.params["samples"],
            json!(
                rendered
                    .iter()
                    .map(|s| (s * 32768.).round() as i16)
                    .collect::<Vec<_>>()
            )
        );
        player.run(request("cast", false), &ctx).await.unwrap();
        assert!(player.mixer.lock().unwrap().tap.is_none());
        player.run(request("cast", true), &ctx).await.unwrap();
        player.stop().await;
        assert!(player.mixer.lock().unwrap().tap.is_none());
    }

    #[tokio::test]
    async fn lag_drops_old_frames_and_busy_reader_never_blocks_audio() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let tap = Tap::start(core.ctx("player".parse().unwrap(), dir.path().into()));
        tap.capture(&vec![0.1; CAPACITY * 2]);
        tap.capture(&[1., -1.]);
        let q = tap.samples.lock().unwrap();
        tap.capture(&[0., 0.]);
        assert_eq!(q.len(), CAPACITY);
        assert_eq!((q[CAPACITY - 2], q[CAPACITY - 1]), (i16::MAX, i16::MIN));
    }
}
