//! Windows 10/11 native OS backend (`P4-01`–`P4-04`) implementing `spatial-core` HAL traits.

#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod hooks;
#[cfg(windows)]
pub mod hotkeys;
#[cfg(windows)]
pub mod input;
#[cfg(windows)]
pub mod journal;
#[cfg(windows)]
pub mod parking;
#[cfg(windows)]
pub mod platform;
#[cfg(windows)]
pub mod vdd;
#[cfg(windows)]
pub mod window_enum;

pub use spatial_core::{
    ExternalGpuTexture, OsInputRouter, OsWindowController, WindowCaptureProvider,
};

#[cfg(windows)]
pub use hotkeys::{GlobalHotkey, GlobalHotkeyEvent, GlobalHotkeyPoller, GlobalModifiers};
#[cfg(windows)]
pub use input::{open_windows_start_menu, InputRoutingPreference};
#[cfg(windows)]
pub use journal::{
    default_journal_path, restore_all_from_journal, run_watchdog_until_parent_exits,
    ParkedWindowRecord,
};
#[cfg(windows)]
pub use parking::{
    enumerate_monitors, resolve_parking_target, ActiveParkingTarget, MonitorInfo, ParkingPreference,
};
#[cfg(windows)]
pub use platform::{hwnd_to_surface_id, surface_id_to_hwnd, WindowsPlatform, WindowsPlatformConfig};
#[cfg(windows)]
pub use vdd::{
    collapse_to_primary_display, disable_virtual_display, enable_virtual_display,
    extend_to_virtual_display,
};
#[cfg(windows)]
pub use window_enum::{enumerate_capturable_windows, Win32WindowInfo};
