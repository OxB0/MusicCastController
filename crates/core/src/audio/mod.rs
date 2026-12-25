//! Capturing what the computer is playing and shaping it to 44.1 kHz stereo.

mod bus;
mod capture;
mod local_output;
mod resample;

/// Ask the system to run this thread ahead of ordinary work, so that a busy
/// computer does not cause dropouts.
pub(crate) fn prioritise_current_thread() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::*;
        if let Err(error) = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) {
            log::warn!("cannot raise thread priority: {error}");
        }
    }
}

pub use bus::{AudioBus, Frame};
pub use capture::{list_sources, AudioSource, Capture, TEST_TONE};
pub use local_output::{LocalOutput, LocalPlan};
pub use resample::{DriftResampler, OUTPUT_RATE};
