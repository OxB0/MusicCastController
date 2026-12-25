use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};

pub type Frame = [f32; 2];

/// Hand-off between the capture callback and the streaming clock.
///
/// The queue is bounded: if the consumer stalls, old audio is dropped so that
/// delay can never build up.
pub struct AudioBus {
    queue: Mutex<VecDeque<Frame>>,
    rate: AtomicU32,
    peak: AtomicU32,
}

const MAX_SECONDS: f32 = 0.5;

impl Default for AudioBus {
    fn default() -> Self {
        Self {
            queue: Mutex::new(VecDeque::with_capacity(48_000)),
            rate: AtomicU32::new(48_000),
            peak: AtomicU32::new(0),
        }
    }
}

impl AudioBus {
    /// Start over with a new source format.
    pub fn reset(&self, rate: u32) {
        self.queue.lock().clear();
        self.rate.store(rate.max(1), Ordering::Relaxed);
    }

    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }

    pub fn len(&self) -> usize {
        self.queue.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn push(&self, frames: impl Iterator<Item = Frame>) {
        let limit = (self.rate() as f32 * MAX_SECONDS) as usize;
        let mut peak = 0f32;
        let mut queue = self.queue.lock();
        for frame in frames {
            peak = peak.max(frame[0].abs()).max(frame[1].abs());
            queue.push_back(frame);
        }
        let excess = queue.len().saturating_sub(limit);
        queue.drain(..excess);
        drop(queue);
        let old = f32::from_bits(self.peak.load(Ordering::Relaxed));
        if peak > old {
            self.peak.store(peak.to_bits(), Ordering::Relaxed);
        }
    }

    /// Move up to `count` frames into `out`, returning how many were moved.
    pub fn pop_into(&self, out: &mut VecDeque<Frame>, count: usize) -> usize {
        let mut queue = self.queue.lock();
        let n = count.min(queue.len());
        out.extend(queue.drain(..n));
        n
    }

    /// Loudest sample since the last call, for the level meter.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed)).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_oldest_when_full() {
        let bus = AudioBus::default();
        bus.reset(1000);
        bus.push((0..800).map(|i| [i as f32, 0.0]));
        assert_eq!(bus.len(), 500);
        let mut out = VecDeque::new();
        assert_eq!(bus.pop_into(&mut out, 1), 1);
        assert_eq!(out[0][0], 300.0);
    }
}
