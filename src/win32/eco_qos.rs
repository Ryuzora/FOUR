//! EcoQoS (Windows 11 Efficiency Mode) controller.
//!
//! Per Microsoft guidance:
//! - Enable EcoQoS while the launcher is hidden so Windows schedules it on
//!   efficiency cores / lowest power state.
//! - Disable EcoQoS immediately before showing the window so foreground UI
//!   responds at full speed.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation,
};

use crate::logger;

/// Enables or disables Windows EcoQoS (Efficiency Mode) for the current process.
pub fn set_efficiency_mode(enabled: bool) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if enabled {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };

    // SAFETY: `state` is a valid, properly sized `PROCESS_POWER_THROTTLING_STATE` struct
    // passed to `SetProcessInformation` for the current process handle.
    let result = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast::<c_void>(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };

    if let Err(err) = result {
        logger::error(&format!("EcoQoS toggle ({enabled}) failed: {err}"));
    }
}
