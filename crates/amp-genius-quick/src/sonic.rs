//! Sonic v1 describes a song from Quick's existing FFT frames and 5 ms RMS envelope.
//! Entries 0–5 are amplitude shares, then brightness, flatness, inter-frame change,
//! dynamic contrast, attack density and pulse regularity. Zero means insufficient audio.
#[derive(Default)]
pub(super) struct Sonic {
    sum: [f64; 12],
    previous: [f64; 6],
    frames: usize,
    rms_sum: f64,
    rms_power: f64,
}

impl Sonic {
    pub(super) fn level(&mut self, rms: f64) {
        self.rms_sum += rms;
        self.rms_power += rms * rms;
    }

    pub(super) fn rhythm(&mut self, envelope: &[f64], hz: f64, pulse: f64) {
        if envelope.is_empty() || self.rms_power <= 1e-12 {
            return;
        }
        let n = envelope.len() as f64;
        let rms = (self.rms_power / n).sqrt();
        let attacks = envelope
            .windows(3)
            .filter(|x| x[1] > 0.25 * rms && x[1] > x[0] && x[1] >= x[2])
            .count();
        self.sum[9] = (1. - (self.rms_sum / (n * rms)).powi(2)).max(0.).sqrt();
        self.sum[10] = attacks as f64 * hz / (12. * n);
        if attacks >= 2 {
            self.sum[11] = pulse;
        }
    }

    pub(super) fn frame(&mut self, bin_hz: f64, powers: impl Iterator<Item = f32>) {
        let mut bands = [0f64; 6];
        let mut weighted = 0.;
        let mut total = 0.;
        let mut log_sum = 0.;
        let mut bins = 0.;
        for (i, power) in powers.enumerate() {
            let frequency = i as f64 * bin_hz;
            if frequency < 30. {
                continue;
            }
            if frequency > 12000. {
                break;
            }
            let power = f64::from(power);
            let band = [125., 250., 500., 1500., 4000.].partition_point(|f| *f < frequency);
            bands[band] += power;
            weighted += frequency * power;
            total += power;
            log_sum += power.max(1e-20).ln();
            bins += 1.;
        }
        if total < 1e-9 {
            return;
        }
        let amplitude = bands.iter().map(|v| v.sqrt()).sum::<f64>();
        for (i, power) in bands.into_iter().enumerate() {
            let share = power.sqrt() / amplitude;
            self.sum[i] += share;
            if self.frames != 0 {
                self.sum[8] += 0.5 * (share - self.previous[i]).abs();
            }
            self.previous[i] = share;
        }
        self.sum[6] += weighted / (12000. * total);
        self.sum[7] += (log_sum / bins).exp() * bins / total;
        self.frames += 1;
    }

    pub(super) fn finish(mut self) -> [f64; 12] {
        if self.frames == 0 {
            return [0.; 12];
        }
        for item in &mut self.sum[..8] {
            *item /= self.frames as f64;
        }
        self.sum[8] /= self.frames.saturating_sub(1).max(1) as f64;
        self.sum
            .map(|v| (v.clamp(0., 1.) * 10000.).round() / 10000.)
    }
}
