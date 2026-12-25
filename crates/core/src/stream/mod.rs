//! Sends this computer's sound to receivers, in one of two ways:
//!
//! * **AirPlay** (RAOP): we push packets on a shared clock. Low delay.
//! * **Pull** (UPnP): the receiver fetches a live HTTP stream from us, the way
//!   it fetches Spotify. More delay, but TCP repairs any Wi-Fi loss.
//!
//! One clock feeds every connected receiver, so rooms
//! play in step; each receiver has its own supervised connection, so one
//! dropping out never disturbs the others.

mod alac;
mod clock;
mod engine;
mod manager;
mod pull;
mod rtsp;
mod session;

pub use manager::{DropPolicy, Method, StreamManager, Target, TargetState, TargetStatus};

/// Stereo frames per packet, fixed by the protocol.
pub const FRAMES_PER_PACKET: usize = 352;
pub const DEFAULT_LATENCY_MS: u32 = 400;
pub const LATENCY_RANGE_MS: std::ops::RangeInclusive<u32> = 300..=2000;
/// AirPlay receivers add this much themselves to whatever a sender asks for,
/// so it is taken off the request.
pub(crate) const RECEIVER_EXTRA_MS: i32 = 250;

pub fn frames_from_ms(ms: u32) -> u32 {
    (ms as u64 * crate::audio::OUTPUT_RATE as u64 / 1000) as u32
}
