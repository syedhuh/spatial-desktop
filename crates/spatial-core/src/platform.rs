use std::sync::Arc;

use crate::errors::{CaptureError, PlatformError};
use crate::types::{MouseButton, TexturePixelFormat, WindowSurfaceHit, WindowSurfaceId};

/// Represents an imported or mock window texture ready for `spatial-renderer` binding.
///
/// Note: A `LinuxDmaBuf` variant is reserved in the architecture for Phase 6 (`ADR-005`) and is
/// intentionally omitted during the Windows-first Phases 0–5 build.
#[derive(Debug, Clone)]
pub enum ExternalGpuTexture {
    /// Zero-copy Windows DXGI Shared NT Handle + shared `ID3D11Fence` synchronization metadata.
    WindowsDxgiShared {
        nt_handle: isize,
        fence_nt_handle: isize,
        fence_value: u64,
        width: u32,
        height: u32,
        format: TexturePixelFormat,
        resized: bool,
        frame_seq: u64,
    },
    /// CPU-generated test texture payload used by `spatial-platform-mock` in Phases 1–3.
    MockRgba8 {
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
        format: TexturePixelFormat,
        frame_seq: u64,
    },
}

/// Platform-agnostic metadata describing a discovered OS window or child popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsWindowMetadata {
    pub id: WindowSurfaceId,
    pub title: String,
    /// Executable name or app ID (e.g., `"code.exe"`, `"vivaldi.exe"`).
    pub app_identifier: String,
    pub pixel_size: [u32; 2],
    /// `Some(parent)` when this surface is a child popup (`WS_POPUP` menu / dropdown).
    pub parent_id: Option<WindowSurfaceId>,
    /// Offset in pixels relative to the parent window's top-left corner for popups.
    pub relative_offset_px: [i32; 2],
    /// True if elevated (`Administrator`/UAC) or DRM-protected, triggering Native 2D Pop-Out.
    pub requires_2d_fallback: bool,
}

/// Lifecycle updates emitted by `OsWindowController::poll_window_events`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OsWindowLifecycleEvent {
    Created(OsWindowMetadata),
    Updated(OsWindowMetadata),
    Closed(WindowSurfaceId),
    FocusChanged(Option<WindowSurfaceId>),
}

/// Hardware-accelerated, zero-copy window texture capture contract.
pub trait WindowCaptureProvider: Send + Sync {
    /// Starts capturing a discovered OS window at the requested max frame rate.
    fn start_capture(&mut self, id: WindowSurfaceId, target_fps: u32) -> Result<(), CaptureError>;

    /// Dynamically adjusts capture cadence or throttles off-frustum windows (`P5-01`).
    fn set_capture_throttle(
        &mut self,
        id: WindowSurfaceId,
        target_fps: u32,
    ) -> Result<(), CaptureError>;

    /// Polls for the latest zero-copy GPU texture frame if the window updated since `last_seq`.
    fn acquire_latest_frame(
        &mut self,
        id: WindowSurfaceId,
        last_seq: u64,
    ) -> Result<Option<ExternalGpuTexture>, CaptureError>;

    /// Stops capture and releases underlying GPU handles for `id`.
    fn stop_capture(&mut self, id: WindowSurfaceId);
}

/// OS window discovery, virtual-display hosting, resizing, focus, and emergency 2D restoration.
pub trait OsWindowController: Send + Sync {
    /// Polls pending window discovery, resize, popup spawn, and close events.
    fn poll_window_events(&mut self) -> Vec<OsWindowLifecycleEvent>;

    /// Moves the OS window onto the Virtual Display (or off-viewport park) so it stays un-minimized.
    fn host_window_in_spatial_space(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError>;

    /// Requests a native pixel resize on the underlying OS window.
    fn request_pixel_resize(
        &mut self,
        id: WindowSurfaceId,
        width_px: u32,
        height_px: u32,
    ) -> Result<(), PlatformError>;

    /// Transfers logical keyboard focus to the hosted OS window.
    fn activate_window_focus(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError>;

    /// Restores the window to the primary physical 2D monitor (Native 2D Pop-Out / exit restore).
    fn set_native_2d_popout(
        &mut self,
        id: WindowSurfaceId,
        popped_out: bool,
    ) -> Result<(), PlatformError>;
}

/// Coordinate-mapped pointer routing and camera-orbit cursor lock contract.
pub trait OsInputRouter: Send + Sync {
    /// Routes pointer motion to the mapped 2D client coordinate of the target OS window.
    fn route_pointer_move(&mut self, hit: WindowSurfaceHit) -> Result<(), PlatformError>;

    /// Routes mouse button press/release at the mapped 2D coordinate.
    fn route_pointer_button(
        &mut self,
        hit: WindowSurfaceHit,
        button: MouseButton,
        pressed: bool,
    ) -> Result<(), PlatformError>;

    /// Routes smooth vertical/horizontal scroll wheel deltas at the mapped 2D coordinate.
    fn route_pointer_scroll(
        &mut self,
        hit: WindowSurfaceHit,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<(), PlatformError>;

    /// Engages or disengages raw camera-orbit cursor lock during `Right-Click + Drag`.
    fn set_camera_orbit_cursor_lock(&mut self, locked: bool);
}
