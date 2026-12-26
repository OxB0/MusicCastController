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
        use windows::core::w;
        use windows::Win32::System::Threading::*;
        // Windows' own service for audio threads. It outranks anything a busy
        // program can do; plain priority is the second choice.
        let mut task = 0;
        if AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task).is_ok() {
            return;
        }
        if let Err(error) = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) {
            log::warn!("cannot raise thread priority: {error}");
        }
    }
}

/// Windows slows down programs whose window is hidden, which is how this one
/// spends most of its time. Ask it not to.
pub(crate) fn stay_awake_in_background() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::*;
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        let size = std::mem::size_of_val(&state) as u32;
        let state = std::ptr::from_ref(&state).cast();
        if let Err(error) = SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, state, size) {
            log::debug!("cannot opt out of background slowdown: {error}");
        }
    }
}

pub use bus::{AudioBus, Frame};
pub use capture::{list_sources, AudioSource, Capture, TEST_TONE};
pub use local_output::{LocalOutput, LocalPlan, Touch, TouchSink};
pub use resample::{DriftResampler, OUTPUT_RATE};
