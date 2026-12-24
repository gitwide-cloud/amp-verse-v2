//! Spoken audio processing on the decode thread. Keep the original timeline for resume and seeking.
use super::RATE;
const HOP: usize = RATE / 50;
const SEARCH: usize = RATE / 200;
#[derive(Clone, Copy)]
pub struct Settings {
    pub rate: f64,
    pub boost: bool,
    pub skip_silence: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            rate: 1.,
            boost: false,
            skip_silence: false,
        }
    }
}
#[derive(Default)]
struct Presence {
    z1: f32,
    z2: f32,
}
impl Presence {
    fn apply(&mut self, x: f32) -> f32 {
        // +3 dB peaking EQ at 3 kHz, Q 1.5, 48 kHz.
        let a = 10f32.powf(3. / 40.);
        let w = std::f32::consts::PI / 8.;
        let alpha = w.sin() / 3.;
        let norm = 1. / (1. + alpha / a);
        let y = (1. + alpha * a) * norm * x + self.z1;
        self.z1 = self.z2 - 2. * w.cos() * norm * (x - y);
        self.z2 = norm * ((1. - alpha * a) * x - (1. - alpha / a) * y);
        y
    }
}
pub struct Speech {
    settings: Settings,
    eq: [Presence; 2],
    level: f32,
    frames: Vec<[f32; 2]>,
    tail: Vec<[f32; 2]>,
    gap: Vec<[f32; 2]>,
    dropping: bool,
    consumed: usize,
    target: f64,
}
impl Speech {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            eq: Default::default(),
            level: 0.,
            frames: vec![],
            tail: vec![],
            gap: vec![],
            dropping: false,
            consumed: 0,
            target: 0.,
        }
    }
    fn add(&mut self, mut f: [f32; 2]) {
        if self.settings.skip_silence && f[0].abs().max(f[1].abs()) < 0.005623413 {
            if self.dropping {
                self.consumed += 1;
                return;
            }
            self.gap.push(f);
            if self.gap.len() > RATE * 3 / 5 {
                self.consumed += self.gap.len() - RATE / 4;
                self.gap.truncate(RATE / 4);
                self.frames.append(&mut self.gap);
                self.dropping = true;
            }
            return;
        }
        self.dropping = false;
        self.frames.append(&mut self.gap);
        if self.settings.boost {
            for (x, filter) in f.iter_mut().zip(&mut self.eq) {
                *x = filter.apply(*x)
            }
            let peak = f[0].abs().max(f[1].abs());
            self.level += (peak - self.level) * if peak > self.level { 0.01 } else { 0.0002 };
            let gain = (0.32 / self.level.max(0.32)).sqrt();
            f = f.map(|x| x * gain);
        }
        self.frames.push(f)
    }
    // WSOLA aligns the previous window's tail with a similar waveform near the target.
    fn best(&self) -> usize {
        let center = (self.target - self.consumed as f64).max(0.).round() as usize;
        if self.tail.is_empty() {
            return center;
        }
        let mut best = center;
        let mut min = f32::INFINITY;
        for start in center.saturating_sub(SEARCH)..=center + SEARCH {
            let mut score = 0.;
            for i in (0..HOP).step_by(12) {
                let a = self.frames[start + i];
                let b = self.tail[i];
                score += (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
            }
            if score < min {
                min = score;
                best = start
            }
        }
        best
    }
    pub fn process(&mut self, block: &[f32], end: bool) -> (Vec<f32>, usize) {
        let before = self.consumed;
        for f in block.as_chunks::<2>().0 {
            self.add(*f)
        }
        self.target += (self.consumed - before) as f64;
        if end {
            self.frames.append(&mut self.gap)
        }
        if self.settings.rate == 1. {
            self.consumed += self.frames.len();
            return (self.frames.drain(..).flatten().collect(), self.consumed);
        }
        let mut out = vec![];
        while self.target < (self.consumed + self.frames.len()) as f64 {
            let center = (self.target - self.consumed as f64).max(0.).round() as usize;
            if center + SEARCH + 2 * HOP > self.frames.len() {
                if !end {
                    break;
                }
                let n =
                    ((self.consumed + self.frames.len()) as f64 - self.target) / self.settings.rate;
                let n = (n.ceil() as usize).min(HOP);
                if n == 0 {
                    break;
                }
                let start = center.min(self.frames.len().saturating_sub(n));
                for i in 0..n {
                    let f = self.frames[(start + i).min(self.frames.len() - 1)];
                    let a = self.tail.get(i).copied().unwrap_or(f);
                    let w = i as f32 / n as f32;
                    out.extend([a[0] + (f[0] - a[0]) * w, a[1] + (f[1] - a[1]) * w]);
                }
                self.target += self.settings.rate * n as f64;
                continue;
            }
            let start = self.best();
            for i in 0..HOP {
                let f = self.frames[start + i];
                let a = self.tail.get(i).copied().unwrap_or(f);
                let w = i as f32 / HOP as f32;
                out.extend([a[0] + (f[0] - a[0]) * w, a[1] + (f[1] - a[1]) * w]);
            }
            self.tail.clear();
            self.tail
                .extend_from_slice(&self.frames[start + HOP..start + 2 * HOP]);
            self.target += self.settings.rate * HOP as f64;
            let trim = (self.target as usize)
                .saturating_sub(self.consumed + SEARCH)
                .min(self.frames.len());
            self.frames.drain(..trim);
            self.consumed += trim;
        }
        (out, self.target.round() as usize)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_pitch_and_tracks_source() {
        for rate in [0.5, 1.25, 2., 3.] {
            let mut s = Speech::new(Settings {
                rate,
                ..Default::default()
            });
            let input = (0..2 * RATE)
                .flat_map(|i| [(std::f32::consts::TAU * i as f32 * 440. / RATE as f32).sin(); 2])
                .collect::<Vec<_>>();
            let mut out = vec![];
            for block in input.chunks(8192) {
                out.extend(s.process(block, false).0)
            }
            let (last, n) = s.process(&[], true);
            out.extend(last);
            assert!(n.abs_diff(RATE * 2) < 4);
            let duration = out.len() as f64 / (2 * RATE) as f64;
            assert!((duration - 2. / rate).abs() < 0.001);
            let pitch =
                out.windows(2).filter(|p| p[0] <= 0. && p[1] > 0.).count() as f64 / duration;
            assert!((pitch - 440.).abs() < 6., "{rate} {pitch}");
        }
    }
    #[test]
    fn shortens_only_long_gaps() {
        let mut s = Speech::new(Settings {
            skip_silence: true,
            ..Default::default()
        });
        let (mut a, _) = s.process(&vec![0.; RATE], false);
        let (b, n) = s.process(&vec![0.; RATE], true);
        a.extend(b);
        assert_eq!(a.len(), RATE / 2);
        assert_eq!(n, RATE);
        let mut s = Speech::new(Settings {
            skip_silence: true,
            ..Default::default()
        });
        assert_eq!(s.process(&vec![0.; RATE], true).0.len(), RATE);
    }
}
