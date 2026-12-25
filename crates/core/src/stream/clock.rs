use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const NTP_UNIX_OFFSET: u64 = 2_208_988_800;

/// NTP-format time that never jumps, even when the system clock is adjusted.
#[derive(Clone, Copy)]
pub struct NtpClock {
    origin: Instant,
    origin_ntp: Duration,
}

impl Default for NtpClock {
    fn default() -> Self {
        let unix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Self { origin: Instant::now(), origin_ntp: unix + Duration::from_secs(NTP_UNIX_OFFSET) }
    }
}

impl NtpClock {
    pub fn at(&self, instant: Instant) -> u64 {
        let t = self.origin_ntp + instant.saturating_duration_since(self.origin);
        (t.as_secs() << 32) | (((t.subsec_nanos() as u64) << 32) / 1_000_000_000)
    }

    pub fn now(&self) -> u64 {
        self.at(Instant::now())
    }
}
