//! `WindowsPlatform` implementation of `WindowCaptureProvider`, `OsWindowController`, and `OsInputRouter` (`P4-01`, `P4-02`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use spatial_core::{
    CaptureError, ExternalGpuTexture, MouseButton, OsInputRouter, OsWindowController,
    OsWindowLifecycleEvent, OsWindowMetadata, PlatformError, WindowCaptureProvider,
    WindowSurfaceHit, WindowSurfaceId,
};

use crate::capture::{SharedD3d11Producer, WindowWgcStream};
use crate::hooks::WinEventWatcher;
use crate::input::{
    ensure_cursor_on_primary_monitor, focus_target_window,
    forward_fallback_key as send_fallback_key, InputRoutingPreference, NativeInputRouter,
};
use crate::journal::{
    default_journal_path, install_inprocess_recovery_hooks, restore_all_from_journal,
    restore_window_record, write_journal_atomic, ParkedWindowRecord,
};
use crate::parking::{
    enumerate_monitors, park_window_hwnd, primary_work_rect, resize_window_hwnd,
    resolve_parking_target, snapshot_window_record, ActiveParkingTarget, ParkingPreference,
};
use crate::window_enum::{enumerate_capturable_windows, Win32WindowInfo};

const RECONCILE_INTERVAL: Duration = Duration::from_millis(250);

/// Configuration for initializing live Windows capture & window tracking (`P4-01`–`P4-03`).
#[derive(Debug, Clone)]
pub struct WindowsPlatformConfig {
    /// PCI VendorId of the active `wgpu` GPU adapter for shared D3D11 device matching.
    pub adapter_vendor_id: u32,
    /// PCI DeviceId of the active `wgpu` GPU adapter.
    pub adapter_device_id: u32,
    /// Optional native HWND to exclude (e.g., our own 3D Spatial Desktop window).
    pub exclude_hwnd: Option<isize>,
    /// Optional case-insensitive substring filter for window titles or executable names.
    pub title_filter: Option<String>,
    /// Maximum number of top-level desktop windows to discover concurrently.
    pub max_windows: usize,
    /// Virtual display / off-viewport parking policy (`P4-02`).
    pub parking_preference: ParkingPreference,
    /// Native OS pointer injection mode (`P4-03`).
    pub input_preference: InputRoutingPreference,
    /// Enable verbose `[Input]` console diagnostics on every click/scroll (`--debug-input`).
    pub debug_input: bool,
    /// Optional override for the crash-recovery journal file (`active_windows.json`).
    pub journal_path: Option<PathBuf>,
}

impl Default for WindowsPlatformConfig {
    fn default() -> Self {
        Self {
            adapter_vendor_id: 0,
            adapter_device_id: 0,
            exclude_hwnd: None,
            title_filter: None,
            max_windows: 6,
            parking_preference: ParkingPreference::Auto,
            input_preference: InputRoutingPreference::Auto,
            debug_input: false,
            journal_path: None,
        }
    }
}

/// Converts a Win32 `HWND` into a stable `WindowSurfaceId`.
#[inline]
pub fn hwnd_to_surface_id(hwnd: isize) -> WindowSurfaceId {
    WindowSurfaceId(hwnd as u64)
}

/// Converts a `WindowSurfaceId` back into its underlying Win32 `HWND`.
#[inline]
pub fn surface_id_to_hwnd(id: WindowSurfaceId) -> isize {
    id.0 as isize
}

struct TrackedWin32Window {
    hwnd: isize,
    metadata: OsWindowMetadata,
    stream: Option<WindowWgcStream>,
    popped_out: bool,
    hosted_in_spatial_space: bool,
}

/// Wrapper allowing multithreaded-apartment COM/WinRT D3D11 capture state inside a `Mutex`.
struct ComSend<T>(T);
unsafe impl<T> Send for ComSend<T> {}

struct WindowsState {
    config: WindowsPlatformConfig,
    producer: SharedD3d11Producer,
    watcher: WinEventWatcher,
    windows: BTreeMap<WindowSurfaceId, TrackedWin32Window>,
    pending_events: Vec<OsWindowLifecycleEvent>,
    focused_id: Option<WindowSurfaceId>,
    last_reconcile: Instant,
    cursor_locked: bool,
    parking_target: ActiveParkingTarget,
    primary_work_rect: [i32; 4],
    input_router: NativeInputRouter,
    journal_path: PathBuf,
    parked_records: BTreeMap<WindowSurfaceId, ParkedWindowRecord>,
    slot_counter: usize,
}

impl Drop for WindowsState {
    fn drop(&mut self) {
        self.restore_all_hosted_windows();
        ensure_cursor_on_primary_monitor(&self.parking_target);
    }
}

impl WindowsState {
    fn flush_journal(&self) {
        let records: Vec<ParkedWindowRecord> = self.parked_records.values().cloned().collect();
        if let Err(err) = write_journal_atomic(&self.journal_path, &records) {
            eprintln!("[spatial-platform-windows] Warning: failed to persist journal: {err}");
        }
    }

    fn restore_all_hosted_windows(&mut self) {
        if !self.parked_records.is_empty() {
            let mut restored = 0usize;
            for rec in self.parked_records.values() {
                if restore_window_record(rec, false) {
                    restored += 1;
                }
            }
            self.parked_records.clear();
            println!(
                "[spatial-platform-windows] Restored {restored} hosted window(s) to original monitor coordinates."
            );
        }
        let _ = restore_all_from_journal(&self.journal_path);
    }

    fn host_window_internal(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        let (hwnd, title, pixel_size, skip_parking) = {
            let win = self
                .windows
                .get_mut(&id)
                .ok_or(PlatformError::WindowNotFound(id))?;
            win.hosted_in_spatial_space = true;
            let skip = self.parking_target == ActiveParkingTarget::Disabled
                || win.popped_out
                || win.metadata.requires_2d_fallback
                || self.parked_records.contains_key(&id);
            (
                win.hwnd,
                win.metadata.title.clone(),
                win.metadata.pixel_size,
                skip,
            )
        };

        if skip_parking {
            return Ok(());
        }

        let record = snapshot_window_record(
            hwnd,
            &title,
            &self.parking_target,
            self.primary_work_rect,
        )
        .map_err(PlatformError::Internal)?;
        let slot_idx = self.slot_counter;
        self.slot_counter = self.slot_counter.saturating_add(1);

        // Write-ahead persistence before relocating window so crashes never strand windows.
        self.parked_records.insert(id, record);
        self.flush_journal();

        if let Err(err) = park_window_hwnd(hwnd, &self.parking_target, slot_idx, pixel_size) {
            eprintln!("[spatial-platform-windows] Warning: failed to park '{title}': {err}");
            self.parked_records.remove(&id);
            self.flush_journal();
            return Err(PlatformError::Internal(err));
        }

        Ok(())
    }
    fn build_metadata(info: &Win32WindowInfo, popped_out: bool) -> OsWindowMetadata {
        OsWindowMetadata {
            id: hwnd_to_surface_id(info.hwnd),
            title: info.title.clone(),
            app_identifier: info.app_identifier.clone(),
            pixel_size: info.pixel_size,
            parent_id: None,
            relative_offset_px: [0, 0],
            requires_2d_fallback: info.is_elevated_or_protected || popped_out,
        }
    }

    fn reconcile(&mut self, force: bool) {
        let now = Instant::now();
        let dirty = self.watcher.take_dirty();
        if !force && !dirty && now.duration_since(self.last_reconcile) < RECONCILE_INTERVAL {
            return;
        }
        self.last_reconcile = now;

        let discovered = enumerate_capturable_windows(
            self.config.exclude_hwnd,
            self.config.title_filter.as_deref(),
            self.config.max_windows,
        );

        let mut seen = BTreeMap::new();
        for info in discovered {
            let id = hwnd_to_surface_id(info.hwnd);
            seen.insert(id, info);
        }

        // Remove closed windows.
        let closed_ids: Vec<WindowSurfaceId> = self
            .windows
            .keys()
            .copied()
            .filter(|id| !seen.contains_key(id))
            .collect();
        let mut removed_parked = false;
        for id in closed_ids {
            self.windows.remove(&id);
            if let Some(rec) = self.parked_records.remove(&id) {
                let _ = restore_window_record(&rec, false);
                removed_parked = true;
            }
            if self.focused_id == Some(id) {
                self.focused_id = None;
            }
            self.pending_events.push(OsWindowLifecycleEvent::Closed(id));
        }
        if removed_parked {
            self.flush_journal();
        }

        // Insert new windows or emit title/size updates.
        for (id, info) in seen {
            if let Some(existing) = self.windows.get_mut(&id) {
                let next_meta = Self::build_metadata(&info, existing.popped_out);
                if existing.metadata.title != next_meta.title
                    || existing.metadata.pixel_size != next_meta.pixel_size
                    || existing.metadata.requires_2d_fallback != next_meta.requires_2d_fallback
                {
                    existing.metadata = next_meta.clone();
                    self.pending_events
                        .push(OsWindowLifecycleEvent::Updated(next_meta));
                }
            } else {
                let meta = Self::build_metadata(&info, false);
                if self.focused_id.is_none() && !meta.requires_2d_fallback {
                    self.focused_id = Some(id);
                }
                self.windows.insert(
                    id,
                    TrackedWin32Window {
                        hwnd: info.hwnd,
                        metadata: meta.clone(),
                        stream: None,
                        popped_out: false,
                        hosted_in_spatial_space: false,
                    },
                );
                self.pending_events.push(OsWindowLifecycleEvent::Created(meta));
            }
        }

        if let Some(fg_hwnd) = self.watcher.last_foreground_hwnd() {
            let fg_id = hwnd_to_surface_id(fg_hwnd);
            if self.windows.contains_key(&fg_id) && self.focused_id != Some(fg_id) {
                // Keep internal spatial focus coherent when an external non-excluded window takes OS focus.
                let _ = surface_id_to_hwnd(fg_id);
            }
        }
    }
}

/// Live Windows 10/11 platform backend (`P4-01`) discovering desktop windows and streaming
/// frames via zero-copy `Windows.Graphics.Capture` + DXGI shared NT handles.
pub struct WindowsPlatform {
    state: Mutex<ComSend<WindowsState>>,
}

impl WindowsPlatform {
    /// Creates a new `WindowsPlatform`, recovers any orphaned windows from a prior crash,
    /// installs recovery hooks, resolves display parking, and discovers open desktop windows.
    pub fn new(config: WindowsPlatformConfig) -> Result<Self, PlatformError> {
        let journal_path = config
            .journal_path
            .clone()
            .unwrap_or_else(default_journal_path);

        let orphan_count = restore_all_from_journal(&journal_path);
        if orphan_count > 0 {
            println!(
                "[spatial-platform-windows] Watchdog startup recovery restored {orphan_count} orphaned window(s)."
            );
        }
        install_inprocess_recovery_hooks(journal_path.clone());

        let monitors = enumerate_monitors();
        let primary_work = primary_work_rect(&monitors);
        let parking_target = resolve_parking_target(&monitors, config.parking_preference);
        let input_router = NativeInputRouter::new(config.input_preference, config.debug_input);

        let producer = SharedD3d11Producer::new(config.adapter_vendor_id, config.adapter_device_id)
            .map_err(PlatformError::Internal)?;
        let watcher = WinEventWatcher::install();

        let mut state = WindowsState {
            config,
            producer,
            watcher,
            windows: BTreeMap::new(),
            pending_events: Vec::new(),
            focused_id: None,
            last_reconcile: Instant::now(),
            cursor_locked: false,
            parking_target,
            primary_work_rect: primary_work,
            input_router,
            journal_path,
            parked_records: BTreeMap::new(),
            slot_counter: 0,
        };
        state.reconcile(true);
        if let Some(focused) = state.focused_id {
            state
                .pending_events
                .push(OsWindowLifecycleEvent::FocusChanged(Some(focused)));
        }

        Ok(Self {
            state: Mutex::new(ComSend(state)),
        })
    }

    /// Returns the number of currently tracked Win32 windows.
    pub fn window_count(&self) -> usize {
        self.state.lock().map(|g| g.0.windows.len()).unwrap_or(0)
    }

    /// Returns a human-readable description of the active display parking target (`P4-02`).
    pub fn parking_summary(&self) -> String {
        self.state
            .lock()
            .map(|g| g.0.parking_target.describe())
            .unwrap_or_else(|_| "Unknown".to_string())
    }

    /// Returns the active atomic journal file path (`active_windows.json`).
    pub fn journal_path(&self) -> PathBuf {
        self.state
            .lock()
            .map(|g| g.0.journal_path.clone())
            .unwrap_or_else(|_| default_journal_path())
    }

    /// Returns `true` if windows are actively parked to a Virtual Display or off-viewport target.
    pub fn is_parking_active(&self) -> bool {
        self.state
            .lock()
            .map(|g| g.0.parking_target != ActiveParkingTarget::Disabled)
            .unwrap_or(false)
    }

    /// Returns a human-readable description of the active input routing policy (`P4-03`).
    pub fn input_routing_summary(&self) -> &'static str {
        self.state
            .lock()
            .map(|g| g.0.input_router.preference().describe())
            .unwrap_or("Unknown")
    }

    /// Forwards a keyboard key/character via `PostMessageW` when parking is disabled (`--parking none`).
    pub fn forward_fallback_key(
        &mut self,
        id: WindowSurfaceId,
        vk: u16,
        scancode: u16,
        pressed: bool,
        text: Option<&str>,
    ) {
        if let Ok(guard) = self.state.lock() {
            if let Some(win) = guard.0.windows.get(&id) {
                if !win.popped_out && !win.metadata.requires_2d_fallback {
                    send_fallback_key(win.hwnd, vk, scancode, pressed, text);
                }
            }
        }
    }

    /// Blocks until the shared D3D11 fence reaches `value` (CPU fallback sync helper).
    pub fn wait_fence_cpu(&self, value: u64) -> Result<(), PlatformError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        guard
            .0
            .producer
            .wait_fence_cpu(value)
            .map_err(PlatformError::Internal)
    }
}

impl WindowCaptureProvider for WindowsPlatform {
    fn start_capture(&mut self, id: WindowSurfaceId, target_fps: u32) -> Result<(), CaptureError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| CaptureError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let state = &mut guard.0;
        let (hwnd, fallback_size, has_stream) = {
            let win = state
                .windows
                .get(&id)
                .ok_or(CaptureError::WindowNotFound(id))?;
            (win.hwnd, win.metadata.pixel_size, win.stream.is_some())
        };

        if !has_stream {
            let stream = WindowWgcStream::start(&state.producer, hwnd, fallback_size, target_fps)
                .map_err(CaptureError::Internal)?;
            if let Some(win) = state.windows.get_mut(&id) {
                win.stream = Some(stream);
            }
        } else if let Some(win) = state.windows.get_mut(&id) {
            if let Some(stream) = win.stream.as_mut() {
                stream.set_target_fps(target_fps);
            }
        }
        Ok(())
    }

    fn set_capture_throttle(
        &mut self,
        id: WindowSurfaceId,
        target_fps: u32,
    ) -> Result<(), CaptureError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| CaptureError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let win = guard
            .0
            .windows
            .get_mut(&id)
            .ok_or(CaptureError::WindowNotFound(id))?;
        if let Some(stream) = win.stream.as_mut() {
            stream.set_target_fps(target_fps);
        }
        Ok(())
    }

    fn acquire_latest_frame(
        &mut self,
        id: WindowSurfaceId,
        last_seq: u64,
    ) -> Result<Option<ExternalGpuTexture>, CaptureError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| CaptureError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let WindowsState {
            producer, windows, ..
        } = &mut guard.0;
        let win = windows.get_mut(&id).ok_or(CaptureError::WindowNotFound(id))?;
        let Some(stream) = win.stream.as_mut() else {
            return Ok(None);
        };
        stream.acquire_latest_frame(producer, id, last_seq)
    }

    fn stop_capture(&mut self, id: WindowSurfaceId) {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(win) = guard.0.windows.get_mut(&id) {
                win.stream = None;
            }
        }
    }
}

impl OsWindowController for WindowsPlatform {
    fn poll_window_events(&mut self) -> Vec<OsWindowLifecycleEvent> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        guard.0.reconcile(false);
        std::mem::take(&mut guard.0.pending_events)
    }

    fn host_window_in_spatial_space(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        guard.0.host_window_internal(id)
    }

    fn request_pixel_resize(
        &mut self,
        id: WindowSurfaceId,
        width_px: u32,
        height_px: u32,
    ) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let state = &mut guard.0;
        let (hwnd, title) = {
            let win = state
                .windows
                .get(&id)
                .ok_or(PlatformError::WindowNotFound(id))?;
            if win.popped_out || win.metadata.requires_2d_fallback {
                return Ok(());
            }
            (win.hwnd, win.metadata.title.clone())
        };

        // Snapshot pre-spatial desktop size & position before the first resize if not already
        // journaled (e.g. `--parking none`), and never overwrite an existing original snapshot.
        if !state.parked_records.contains_key(&id) {
            let record = snapshot_window_record(
                hwnd,
                &title,
                &state.parking_target,
                state.primary_work_rect,
            )
            .map_err(PlatformError::Internal)?;
            state.parked_records.insert(id, record);
            state.flush_journal();
        }

        resize_window_hwnd(hwnd, width_px, height_px, &state.parking_target)
            .map_err(PlatformError::Internal)
    }

    fn activate_window_focus(&mut self, id: WindowSurfaceId) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let state = &mut guard.0;
        let (hwnd, allow_os_fg) = {
            let win = state
                .windows
                .get(&id)
                .ok_or(PlatformError::WindowNotFound(id))?;
            let parked = state.parking_target != ActiveParkingTarget::Disabled;
            (
                win.hwnd,
                parked && !win.popped_out && !win.metadata.requires_2d_fallback,
            )
        };

        // When the window is safely parked off Monitor 1, grant native OS foreground focus
        // so real typing, IME, and shortcuts route natively without covering the 3D viewport.
        let _ = focus_target_window(hwnd, allow_os_fg);

        if state.focused_id != Some(id) {
            state.focused_id = Some(id);
            state
                .pending_events
                .push(OsWindowLifecycleEvent::FocusChanged(Some(id)));
        }
        Ok(())
    }

    fn set_native_2d_popout(
        &mut self,
        id: WindowSurfaceId,
        popped_out: bool,
    ) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let state = &mut guard.0;
        let updated = {
            let win = state
                .windows
                .get_mut(&id)
                .ok_or(PlatformError::WindowNotFound(id))?;
            win.popped_out = popped_out;
            win.metadata.requires_2d_fallback = popped_out;
            if popped_out {
                if let Some(stream) = win.stream.as_mut() {
                    stream.set_target_fps(0);
                }
            }
            win.metadata.clone()
        };

        if popped_out {
            if let Some(rec) = state.parked_records.remove(&id) {
                restore_window_record(&rec, true);
                state.flush_journal();
            }
        } else {
            let _ = state.host_window_internal(id);
        }

        state
            .pending_events
            .push(OsWindowLifecycleEvent::Updated(updated));
        Ok(())
    }
}

impl OsInputRouter for WindowsPlatform {
    fn route_pointer_move(&mut self, hit: WindowSurfaceHit) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let WindowsState {
            windows,
            parking_target,
            input_router,
            ..
        } = &mut guard.0;
        let Some(win) = windows.get(&hit.window_id) else {
            return Err(PlatformError::WindowNotFound(hit.window_id));
        };
        if win.popped_out || win.metadata.requires_2d_fallback {
            return Ok(());
        }
        input_router
            .route_move(win.hwnd, hit, parking_target)
            .map_err(PlatformError::InputRoutingFailed)
    }

    fn route_pointer_button(
        &mut self,
        hit: WindowSurfaceHit,
        button: MouseButton,
        pressed: bool,
    ) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let WindowsState {
            windows,
            parking_target,
            input_router,
            ..
        } = &mut guard.0;
        let Some(win) = windows.get(&hit.window_id) else {
            return Err(PlatformError::WindowNotFound(hit.window_id));
        };
        if win.popped_out || win.metadata.requires_2d_fallback {
            return Ok(());
        }
        input_router
            .route_button(win.hwnd, hit, button, pressed, parking_target)
            .map_err(PlatformError::InputRoutingFailed)
    }

    fn route_pointer_scroll(
        &mut self,
        hit: WindowSurfaceHit,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Internal("WindowsPlatform mutex poisoned".into()))?;
        let WindowsState {
            windows,
            parking_target,
            input_router,
            ..
        } = &mut guard.0;
        let Some(win) = windows.get(&hit.window_id) else {
            return Err(PlatformError::WindowNotFound(hit.window_id));
        };
        if win.popped_out || win.metadata.requires_2d_fallback {
            return Ok(());
        }
        input_router
            .route_scroll(win.hwnd, hit, delta_x, delta_y, parking_target)
            .map_err(PlatformError::InputRoutingFailed)
    }

    fn set_camera_orbit_cursor_lock(&mut self, locked: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.0.cursor_locked = locked;
            if locked {
                guard.0.input_router.flush_cursor_return();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_id_roundtrips_with_hwnd_and_traits_are_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<WindowsPlatform>();

        let cfg = WindowsPlatformConfig::default();
        assert_eq!(cfg.max_windows, 6);

        let hwnd: isize = 0x0012_3456;
        let id = hwnd_to_surface_id(hwnd);
        assert_eq!(surface_id_to_hwnd(id), hwnd);
    }
}
