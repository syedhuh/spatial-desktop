//! Windows 10/11 native OS backend (`P4-01`–`P4-04`) implementing `spatial-core` HAL traits.

#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod hooks;
#[cfg(windows)]
pub mod platform;
#[cfg(windows)]
pub mod window_enum;

pub use spatial_core::{
    ExternalGpuTexture, OsInputRouter, OsWindowController, WindowCaptureProvider,
};

#[cfg(windows)]
pub use platform::{hwnd_to_surface_id, surface_id_to_hwnd, WindowsPlatform, WindowsPlatformConfig};
#[cfg(windows)]
pub use window_enum::{enumerate_capturable_windows, Win32WindowInfo};
