use super::bus::{AudioBus, Frame};
use std::collections::VecDeque;
use std::f64::consts::PI;

pub const OUTPUT_RATE: u32 = 44_100;

const TAPS: usize = 48;
const PHASES: usize = 256;
/// How much captured audio to keep in hand, in seconds. Capture arrives in
/// ~10 ms bursts, so this rides out scheduling jitter.
const TARGET_FILL: f64 = 0.060;
/// On a computer that is often late, the cushion grows up to this.
const MOST_FILL: f64 = 0.200;
/// Sound that is back this soon was late, not paused. In seconds.
const HICCUP: f64 = 0.5;
const FADE: usize = 128;
/// The sound card clock and ours differ by well under this.
const MAX_CORRECTION: f64 = 0.004;

/// Converts captured audio to 44.1 kHz while following the sound card's
/// clock, so that hours of playback neither run dry nor fall behind.
pub struct DriftResampler {
    rate: u32,
    table: Vec<[f32; TAPS]>,
    history: VecDeque<Frame>,
    position: f64,
    smoothed_fill: f64,
    target: f64,
    primed: bool,
    /// Seconds of silence since sound stopped coming; `None` before any came.
    gap: Option<f64>,
    /// Frames left of the fade that hides the start after a gap.
    fade_in: usize,
}

impl DriftResampler {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            table: build_table(rate),
            history: VecDeque::from(vec![[0.0; 2]; TAPS]),
            position: 0.0,
            smoothed_fill: TARGET_FILL,
            target: TARGET_FILL,
            primed: false,
            gap: None,
            fade_in: 0,
        }
    }

    /// Fill `out` from the bus. Whatever the bus cannot supply becomes silence.
    /// Returns false when the whole block is silence.
    pub fn fill(&mut self, bus: &AudioBus, out: &mut [Frame]) -> bool {
        if bus.rate() != self.rate {
            *self = Self::new(bus.rate());
        }
        let available = bus.len() as f64 / self.rate as f64;
        if !self.primed {
            if available == 0.0 {
                self.gap = self.gap.map(|gap| gap + out.len() as f64 / OUTPUT_RATE as f64);
            } else if self.gap.take().is_some_and(|gap| gap < HICCUP) && self.target < MOST_FILL {
                self.target = (self.target * 1.4).min(MOST_FILL);
                log::info!("sound arrived late; keeping {:.0} ms in hand from now on", self.target * 1000.0);
            }
            if available < self.target {
                out.fill([0.0; 2]);
                return false;
            }
            self.primed = true;
            self.smoothed_fill = available;
            self.fade_in = FADE;
        }

        self.smoothed_fill += (available - self.smoothed_fill) * 0.01;
        let error = (self.smoothed_fill - self.target) / self.target;
        let correction = (error * 0.002).clamp(-MAX_CORRECTION, MAX_CORRECTION);
        let step = self.rate as f64 / OUTPUT_RATE as f64 * (1.0 + correction);

        for i in 0..out.len() {
            out[i] = self.interpolate();
            if self.fade_in > 0 {
                let gain = 1.0 - self.fade_in as f32 / FADE as f32;
                out[i] = out[i].map(|s| s * gain);
                self.fade_in -= 1;
            }
            self.position += step;
            let whole = self.position as usize;
            self.position -= whole as f64;
            for _ in 0..whole {
                self.history.pop_front();
            }
            if bus.pop_into(&mut self.history, whole) < whole {
                // Playback paused or the source went away: finish in silence
                // and collect a fresh cushion before resuming.
                fade_out(&mut out[..=i]);
                out[i + 1..].fill([0.0; 2]);
                self.history.clear();
                self.history.resize(TAPS, [0.0; 2]);
                self.position = 0.0;
                self.primed = false;
                self.gap = Some(0.0);
                return true;
            }
        }
        true
    }

    fn interpolate(&self) -> Frame {
        let exact = self.position * PHASES as f64;
        let phase = (exact as usize).min(PHASES - 1);
        let blend = (exact - phase as f64) as f32;
        let (a, b) = (&self.table[phase], &self.table[phase + 1]);
        let mut sum = [0f32; 2];
        for (i, frame) in self.history.iter().take(TAPS).enumerate() {
            let weight = a[i] + (b[i] - a[i]) * blend;
            sum[0] += frame[0] * weight;
            sum[1] += frame[1] * weight;
        }
        sum
    }
}

fn fade_out(frames: &mut [Frame]) {
    let n = frames.len().min(FADE);
    let start = frames.len() - n;
    for (i, frame) in frames[start..].iter_mut().enumerate() {
        let gain = 1.0 - (i + 1) as f32 / n as f32;
        frame[0] *= gain;
        frame[1] *= gain;
    }
}

/// Windowed-sinc filter bank (Blackman-Harris), one row per sub-sample phase.
fn build_table(rate: u32) -> Vec<[f32; TAPS]> {
    let cutoff = (OUTPUT_RATE as f64 / rate as f64).min(1.0) * 0.94;
    (0..=PHASES)
        .map(|phase| {
            let offset = phase as f64 / PHASES as f64;
            let mut row = [0f64; TAPS];
            for (i, value) in row.iter_mut().enumerate() {
                let x = i as f64 - (TAPS / 2 - 1) as f64 - offset;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { (PI * x * cutoff).sin() / (PI * x * cutoff) };
                let w = ((x / (TAPS as f64 / 2.0)) + 1.0) / 2.0;
                let window = if (0.0..=1.0).contains(&w) {
                    0.35875 - 0.48829 * (2.0 * PI * w).cos() + 0.14128 * (4.0 * PI * w).cos()
                        - 0.01168 * (6.0 * PI * w).cos()
                } else {
                    0.0
                };
                *value = sinc * window;
            }
            let total: f64 = row.iter().sum();
            row.map(|v| (v / total) as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run a sine through the resampler with a source clock that is off by
    /// `ppm`, and return the output once settled.
    fn run_sine(rate: u32, ppm: f64, seconds: f64) -> (Vec<f32>, f64) {
        let bus = AudioBus::default();
        bus.reset(rate);
        let mut resampler = DriftResampler::new(rate);
        let (mut produced, mut due) = (0u64, 0f64);
        let mut output = Vec::new();
        let mut worst: f64 = 0.0;
        let blocks = (seconds * OUTPUT_RATE as f64 / 352.0) as usize;
        let tone = |n: u64| (2.0 * PI * 1000.0 * n as f64 / rate as f64).sin() as f32 * 0.5;
        for block in 0..blocks {
            due += 352.0 / OUTPUT_RATE as f64 * rate as f64 * (1.0 + ppm / 1e6);
            // Deliver in 10 ms bursts, as sound cards do.
            let burst = rate as u64 / 100;
            while (produced + burst) as f64 <= due {
                bus.push((produced..produced + burst).map(|n| [tone(n); 2]));
                produced += burst;
            }
            let mut out = [[0f32; 2]; 352];
            resampler.fill(&bus, &mut out);
            if block > blocks / 2 {
                worst = worst.max((bus.len() as f64 / rate as f64 - TARGET_FILL).abs());
                output.extend(out.iter().map(|f| f[0]));
            }
        }
        (output, worst)
    }

    /// Best-fitting tone near 1 kHz: its frequency, and how far everything
    /// else is below it.
    fn analyse(samples: &[f32]) -> (f64, f64) {
        let fit = |hz: f64| {
            let w = 2.0 * PI * hz / OUTPUT_RATE as f64;
            let (mut ss, mut cc, mut sc, mut xs, mut xc, mut xx) = (0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
            for (i, &x) in samples.iter().enumerate() {
                let ((s, c), x) = ((w * i as f64).sin_cos(), x as f64);
                (ss, cc, sc) = (ss + s * s, cc + c * c, sc + s * c);
                (xs, xc, xx) = (xs + x * s, xc + x * c, xx + x * x);
            }
            let det = ss * cc - sc * sc;
            let (a, b) = ((xs * cc - xc * sc) / det, (xc * ss - xs * sc) / det);
            let explained = a * xs + b * xc;
            10.0 * (explained / (xx - explained).max(1e-12)).log10()
        };
        let (mut low, mut high) = (995.0, 1005.0);
        while high - low > 1e-5 {
            let (a, b) = (low + (high - low) / 3.0, high - (high - low) / 3.0);
            if fit(a) > fit(b) { high = b } else { low = a }
        }
        (low, fit(low))
    }

    #[test]
    fn clean_at_common_rates() {
        for rate in [44_100, 48_000, 96_000] {
            let (output, _) = run_sine(rate, 0.0, 20.0);
            for window in output.chunks_exact(4410).step_by(20) {
                let (hz, snr) = analyse(window);
                assert!(snr > 55.0, "{rate} Hz gave only {snr:.1} dB");
                assert!((hz - 1000.0).abs() < 1.0, "{rate} Hz shifted the pitch to {hz:.3} Hz");
            }
            let peak = output.iter().fold(0f32, |m, x| m.max(x.abs()));
            assert!((peak - 0.5).abs() < 0.01, "{rate} Hz peak {peak}");
        }
    }

    #[test]
    fn follows_a_drifting_sound_card() {
        for ppm in [-200.0, 200.0] {
            let (output, worst) = run_sine(48_000, ppm, 120.0);
            assert!(worst < 0.030, "buffer wandered {:.1} ms", worst * 1000.0);
            let longest_silence = output
                .iter()
                .fold((0, 0), |(run, max), x| if *x == 0.0 { (run + 1, max.max(run + 1)) } else { (0, max) })
                .1;
            assert!(longest_silence < 3, "dropout of {longest_silence} samples");
        }
    }

    #[test]
    fn grows_the_cushion_after_hiccups_but_not_after_pauses() {
        let bus = AudioBus::default();
        let mut resampler = DriftResampler::new(48_000);
        let mut out = [[0f32; 2]; 352];
        let mut play_then_wait = |r: &mut DriftResampler, blocks: usize| {
            bus.push((0..12_000).map(|_| [0.1; 2]));
            while r.fill(&bus, &mut out) {}
            for _ in 0..blocks {
                r.fill(&bus, &mut out);
            }
        };
        play_then_wait(&mut resampler, 1000); // 8 s of nothing: the music was paused
        play_then_wait(&mut resampler, 10); // 80 ms: this computer was busy
        assert_eq!(resampler.target, TARGET_FILL);
        play_then_wait(&mut resampler, 10);
        assert!(resampler.target > TARGET_FILL);
        for _ in 0..20 {
            play_then_wait(&mut resampler, 10);
        }
        assert_eq!(resampler.target, MOST_FILL);
    }

    #[test]
    fn silence_when_nothing_is_playing() {
        let bus = AudioBus::default();
        let mut out = [[1f32; 2]; 352];
        assert!(!DriftResampler::new(48_000).fill(&bus, &mut out));
        assert!(out.iter().all(|f| *f == [0.0; 2]));
    }
}
