//! Pitch-synchronous correction of one pitched voice at 48 kHz.
#[derive(Default)]
pub struct AutoTune {
    history: Vec<[f32; 2]>,
    pos: usize,
    filled: usize,
    delay: f32,
    period: f32,
    drift: f32,
    root: Option<i32>,
    pub strength: f32,
}
impl AutoTune {
    pub fn configure(&mut self, key: Option<&str>, strength: f32) -> Result<(), &'static str> {
        if !(0.0..=1.).contains(&strength) {
            return Err("Invalid pitch correction strength.");
        }
        let root = match key {
            None => None,
            Some(k) => {
                // Relative major and natural minor share the same pitch classes.
                let n = k
                    .trim()
                    .strip_suffix(['A', 'B', 'a', 'b'])
                    .and_then(|v| v.parse::<i32>().ok())
                    .filter(|v| (1..=12).contains(v))
                    .ok_or("Expected a Camelot key.")?;
                Some((n - 8) * 7)
            }
        };
        self.root = root;
        self.strength = strength;
        if strength > 0. {
            self.history.resize(2048, [0.; 2]);
        }
        self.clear();
        Ok(())
    }
    pub fn clear(&mut self) {
        self.pos = 0;
        self.filled = 0;
        self.delay = 0.;
        self.drift = 0.;
        self.period = 0.;
    }
    fn sample(&self, age: usize) -> [f32; 2] {
        self.history[(self.pos + 2048 - age) % 2048]
    }
    fn estimate(&mut self) {
        // First strong normalized correlation peak from ~75 to 1000 Hz.
        let mut scores = [0f32; 109];
        self.drift = 0.;
        for lag in 7..=108 {
            let mut power = 0.;
            let mut dot = 0.;
            for age in (0..1200).step_by(6) {
                let a = self.sample(age);
                let b = self.sample(age + lag * 6);
                for ch in 0..2 {
                    dot += a[ch] * b[ch];
                    power += a[ch] * a[ch] + b[ch] * b[ch];
                }
            }
            if power < 1e-5 {
                return;
            }
            scores[lag] = 2. * dot / power;
            if lag < 9 {
                continue;
            }
            let (a, b, c) = (scores[lag - 2], scores[lag - 1], scores[lag]);
            if b > 0.85 && b > a && b >= c {
                self.period = 6. * ((lag - 1) as f32 + 0.5 * (a - c) / (a - 2. * b + c));
                let midi = 69. + 12. * (48000. / (self.period * 440.)).log2();
                let note = midi.round() as i32;
                let mut target = note;
                if let Some(root) = self.root
                    && ![0, 2, 4, 5, 7, 9, 11].contains(&(note - root).rem_euclid(12))
                {
                    target += if midi < note as f32 { -1 } else { 1 };
                }
                self.drift = 1. - 2f32.powf((target as f32 - midi) * self.strength / 12.);
                return;
            }
        }
    }
    pub fn apply(&mut self, pair: [f32; 2]) -> [f32; 2] {
        if self.strength == 0. {
            return pair;
        }
        self.pos = (self.pos + 1) % 2048;
        self.history[self.pos] = pair;
        self.filled = (self.filled + 1).min(2048);
        if self.filled < 2048 {
            return pair;
        }
        if self.pos.is_multiple_of(1024) {
            self.estimate();
        }
        if self.drift == 0. {
            self.delay = 0.;
            return pair;
        }
        // Wrap by one estimated period so both channels stay in phase.
        self.delay = (self.delay + self.drift).rem_euclid(self.period);
        let i = self.delay as usize;
        let a = self.sample(i);
        let b = self.sample(i + 1);
        std::array::from_fn(|ch| a[ch] + (b[ch] - a[ch]) * self.delay.fract())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_key_and_bypasses_silence() {
        let mut t = AutoTune::default();
        assert!(t.configure(Some("13A"), 1.).is_err());
        assert!(t.configure(None, 1.1).is_err());
        for (key, want) in [
            (None, 466.),
            (Some("8A"), 440.),
            (Some("8B"), 440.),
            (Some("6B"), 466.),
        ] {
            t.configure(key, 1.).unwrap();
            let mut crossings = 0;
            let mut last = 0.;
            for i in 0..52800 {
                let v = (std::f32::consts::TAU * 460. * i as f32 / 48000.).sin();
                let [x, y] = t.apply([v, -v]);
                assert_eq!(x, -y);
                if i >= 4800 && last <= 0. && x > 0. {
                    crossings += 1;
                }
                last = x;
            }
            assert!((crossings as f32 - want).abs() <= 2., "{key:?} {crossings}");
            t.clear();
            for _ in 0..4096 {
                assert_eq!(t.apply([0.; 2]), [0.; 2]);
            }
        }
    }
}
