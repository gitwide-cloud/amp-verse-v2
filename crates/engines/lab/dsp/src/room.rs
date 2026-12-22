/// Four stereo feedback delays tuned for 48 kHz.
pub struct Room {
    lines: [Vec<f32>; 4],
    feedback: [f32; 4],
    frame: usize,
    decay_ms: u32,
    mix: f32,
}
impl Default for Room {
    fn default() -> Self {
        Self {
            lines: Default::default(),
            feedback: [0.; 4],
            frame: 0,
            decay_ms: 1000,
            mix: 0.,
        }
    }
}
impl Room {
    pub fn decay_ms(&self) -> u32 {
        self.decay_ms
    }
    pub fn mix(&self) -> f32 {
        self.mix
    }
    pub fn clear(&mut self) {
        self.frame = 0;
        for line in &mut self.lines {
            line.fill(0.);
        }
    }
    pub fn configure(&mut self, decay_ms: u32, mix: f32) -> Result<(), &'static str> {
        if !(100..=5000).contains(&decay_ms) || !(0.0..=1.).contains(&mix) {
            return Err("Invalid reverb settings.");
        }
        if mix == 0. {
            self.clear();
        } else {
            // Each line loses 60 dB over decay_ms.
            for (i, n) in [1187, 1429, 1699, 1999].into_iter().enumerate() {
                self.lines[i].resize(n, 0.);
                self.feedback[i] = 0.001_f32.powf(n as f32 / (48. * decay_ms as f32));
            }
        }
        self.decay_ms = decay_ms;
        self.mix = mix;
        Ok(())
    }
    pub fn apply(&mut self, [left, right]: [f32; 2]) -> [f32; 2] {
        if self.mix == 0. {
            return [left, right];
        }
        let frame = self.frame;
        self.frame = frame.wrapping_add(1);
        let delayed = self.lines.each_ref().map(|line| line[frame % line.len()]);
        // A Householder reflection spreads energy without amplifying feedback.
        let half_sum = delayed.iter().sum::<f32>() * 0.5;
        let input = [left, right, left, -right];
        for (i, line) in self.lines.iter_mut().enumerate() {
            let slot = frame % line.len();
            line[slot] = input[i] + self.feedback[i] * (delayed[i] - half_sum);
        }
        let [a, b, c, d] = delayed;
        [
            left * (1. - self.mix) + (a + c) * 0.5 * self.mix,
            right * (1. - self.mix) + (b - d) * 0.5 * self.mix,
        ]
    }
}
