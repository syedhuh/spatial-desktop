//! Spatial Window Manager (`P2-02`, `P3-01`): 3D pose state, analytical raycast picking,
//! cockpit & free-3D layouts, focus tiers, depth/curvature control, and native 2D pop-out.

pub mod raycast;

use std::f32::consts::{PI, TAU};

pub use raycast::{
    classify_panel_region, intersect_panel, panel_frame, panel_surface_point, DetailedPanelHit,
    PanelHitRegion,
};
pub use spatial_core::{
    OsWindowLifecycleEvent, OsWindowMetadata, Ray3D, SpatialWindowPose, WindowFocusTier,
    WindowSurfaceHit, WindowSurfaceId, WorkspaceLayoutMode, DEFAULT_CURVATURE, DEFAULT_RADIUS_M,
    MAX_RADIUS_M, MAX_TILT_RAD, MIN_RADIUS_M,
};

const DEFAULT_CAS_STRENGTH: f32 = 0.55;
pub const MIN_PANEL_WIDTH_M: f32 = 0.35;
pub const MAX_PANEL_WIDTH_M: f32 = 2.40;
pub const MIN_PANEL_HEIGHT_M: f32 = 0.25;
pub const MAX_PANEL_HEIGHT_M: f32 = 1.60;

/// High-level spatial arrangement presets for floating OS windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutPreset {
    #[default]
    Cockpit3Slot,
    SideBySide2Slot,
    Free3d,
}

/// Spatial state and appearance metadata tracked for each live OS window.
#[derive(Debug, Clone, PartialEq)]
pub struct SpatialWindow {
    pub metadata: OsWindowMetadata,
    /// Initial pixel dimensions when the window was first discovered (preserved for reset).
    pub original_pixel_size: [u32; 2],
    pub pose: SpatialWindowPose,
    pub focus_tier: WindowFocusTier,
    pub cas_strength: f32,
    pub global_curvature: bool,
}

/// Manages spatial window poses, focus tiers, layout presets, and exact 3D picking.
#[derive(Debug, Clone)]
pub struct SpatialWindowManager {
    windows: Vec<SpatialWindow>,
    focused_id: Option<WindowSurfaceId>,
    layout_preset: LayoutPreset,
    global_curvature: f32,
}

impl Default for SpatialWindowManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SpatialWindowManager {
    /// Creates an empty window manager initialized to `Cockpit3Slot` and `DEFAULT_CURVATURE`.
    pub fn new() -> Self {
        Self {
            windows: Vec::new(),
            focused_id: None,
            layout_preset: LayoutPreset::Cockpit3Slot,
            global_curvature: DEFAULT_CURVATURE,
        }
    }

    /// Applies an OS lifecycle event (`Created`, `Updated`, `Closed`, `FocusChanged`).
    pub fn apply_lifecycle_event(&mut self, event: OsWindowLifecycleEvent) {
        match event {
            OsWindowLifecycleEvent::Created(metadata) => {
                if let Some(existing) = self.get_mut(metadata.id) {
                    let requires_popout = metadata.requires_2d_fallback;
                    existing.metadata = metadata;
                    if requires_popout {
                        existing.focus_tier = WindowFocusTier::Native2dPopOut;
                    }
                    return;
                }

                let size_m = size_from_pixel_bounds(metadata.pixel_size);
                let azimuth_deg = self.next_slot_azimuth_deg();
                let pose = SpatialWindowPose {
                    azimuth_rad: azimuth_deg.to_radians(),
                    elevation_rad: 0.0,
                    radius_m: DEFAULT_RADIUS_M,
                    local_yaw_tilt_rad: 0.0,
                    local_pitch_tilt_rad: 0.0,
                    size_m,
                    curvature: self.global_curvature,
                }
                .clamped();

                let focus_tier = if metadata.requires_2d_fallback {
                    WindowFocusTier::Native2dPopOut
                } else if self.focused_id.is_none() {
                    self.focused_id = Some(metadata.id);
                    WindowFocusTier::FocusedPrimary
                } else {
                    WindowFocusTier::PeripheralVisible
                };

                let original_pixel_size = metadata.pixel_size;
                self.windows.push(SpatialWindow {
                    metadata,
                    original_pixel_size,
                    pose,
                    focus_tier,
                    cas_strength: DEFAULT_CAS_STRENGTH,
                    global_curvature: true,
                });
            }
            OsWindowLifecycleEvent::Updated(metadata) => {
                let id = metadata.id;
                let requires_popout = metadata.requires_2d_fallback;
                if let Some(win) = self.get_mut(id) {
                    if win.metadata.pixel_size != metadata.pixel_size
                        && metadata.pixel_size[0] > 0
                        && metadata.pixel_size[1] > 0
                    {
                        let aspect =
                            metadata.pixel_size[0] as f32 / metadata.pixel_size[1] as f32;
                        let width =
                            win.pose.size_m[0].clamp(MIN_PANEL_WIDTH_M, MAX_PANEL_WIDTH_M);
                        let height = (width / aspect)
                            .clamp(MIN_PANEL_HEIGHT_M, MAX_PANEL_HEIGHT_M);
                        let adj_width = (height * aspect)
                            .clamp(MIN_PANEL_WIDTH_M, MAX_PANEL_WIDTH_M);
                        let adj_height = (adj_width / aspect)
                            .clamp(MIN_PANEL_HEIGHT_M, MAX_PANEL_HEIGHT_M);
                        win.pose.size_m = [adj_width, adj_height];
                        win.pose = win.pose.clamped();
                    }
                    win.metadata = metadata;
                    if requires_popout {
                        win.focus_tier = WindowFocusTier::Native2dPopOut;
                        if self.focused_id == Some(id) {
                            self.focused_id = None;
                        }
                    }
                }
            }
            OsWindowLifecycleEvent::Closed(id) => {
                self.close_window(id);
            }
            OsWindowLifecycleEvent::FocusChanged(opt_id) => {
                self.focused_id = opt_id.filter(|id| {
                    self.get(*id)
                        .is_some_and(|w| w.focus_tier != WindowFocusTier::Native2dPopOut)
                });
                let focused = self.focused_id;
                for win in &mut self.windows {
                    if win.focus_tier == WindowFocusTier::Native2dPopOut {
                        continue;
                    }
                    if Some(win.metadata.id) == focused {
                        win.focus_tier = WindowFocusTier::FocusedPrimary;
                    } else if win.focus_tier == WindowFocusTier::FocusedPrimary {
                        win.focus_tier = WindowFocusTier::PeripheralVisible;
                    }
                }
            }
        }
    }

    /// Returns all tracked windows in creation order.
    pub fn windows(&self) -> &[SpatialWindow] {
        &self.windows
    }

    /// Looks up a tracked window by ID.
    pub fn get(&self, id: WindowSurfaceId) -> Option<&SpatialWindow> {
        self.windows.iter().find(|w| w.metadata.id == id)
    }

    /// Looks up a mutable reference to a tracked window by ID.
    pub fn get_mut(&mut self, id: WindowSurfaceId) -> Option<&mut SpatialWindow> {
        self.windows.iter_mut().find(|w| w.metadata.id == id)
    }

    /// Returns the currently focused window ID, if any.
    pub fn focused_id(&self) -> Option<WindowSurfaceId> {
        self.focused_id
    }

    /// Returns the active layout preset.
    pub fn layout_preset(&self) -> LayoutPreset {
        self.layout_preset
    }

    /// Returns the manager's uniform global curvature factor in `[0.0, 1.0]`.
    pub fn global_curvature(&self) -> f32 {
        self.global_curvature
    }

    /// Focuses `id` (unless popped out to native 2D) and recomputes focus tiers.
    pub fn focus_window(
        &mut self,
        id: WindowSurfaceId,
        camera_yaw_rad: f32,
        hfov_rad: f32,
    ) -> bool {
        let Some(win) = self.get(id) else {
            return false;
        };
        if win.focus_tier == WindowFocusTier::Native2dPopOut {
            return false;
        }
        self.focused_id = Some(id);
        self.update_focus_tiers(camera_yaw_rad, hfov_rad);
        true
    }

    /// Cycles focus across non-popped-out windows by `delta` steps and updates focus tiers.
    pub fn cycle_focus(
        &mut self,
        delta: isize,
        camera_yaw_rad: f32,
        hfov_rad: f32,
    ) -> Option<WindowSurfaceId> {
        let eligible: Vec<WindowSurfaceId> = self
            .windows
            .iter()
            .filter(|w| w.focus_tier != WindowFocusTier::Native2dPopOut)
            .map(|w| w.metadata.id)
            .collect();

        if eligible.is_empty() {
            return None;
        }

        let next_idx = match self
            .focused_id
            .and_then(|fid| eligible.iter().position(|&id| id == fid))
        {
            Some(cur) => (cur as isize + delta).rem_euclid(eligible.len() as isize) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    eligible.len() - 1
                }
            }
        };

        let next_id = eligible[next_idx];
        self.focused_id = Some(next_id);
        self.update_focus_tiers(camera_yaw_rad, hfov_rad);
        Some(next_id)
    }

    /// Arranges windows according to `preset`.
    /// `Cockpit3Slot` places windows at `-52/0/+52` deg; `SideBySide2Slot` places at `-28/+28` deg;
    /// `Free3d` preserves user poses.
    pub fn apply_layout_preset(&mut self, preset: LayoutPreset) {
        self.layout_preset = preset;
        let count = self.windows.len();
        if count == 0 {
            return;
        }

        match preset {
            LayoutPreset::Free3d => {
                // Aligned multi-depth, staggered-elevation 3D studio arrangement.
                const SLOTS: [(f32, f32, f32, f32, f32, f32); 4] = [
                    // (az_deg, el_deg, radius_m, yaw_tilt_deg, pitch_tilt_deg, curvature)
                    (0.0, -2.0, 1.05, 0.0, 0.0, 0.25),
                    (-36.0, 10.0, 1.48, 0.0, 0.0, 0.0),
                    (38.0, -5.0, 1.38, 0.0, 0.0, 0.0),
                    (68.0, 11.0, 1.65, 0.0, 0.0, 0.0),
                ];
                for (i, win) in self.windows.iter_mut().enumerate() {
                    let (az_deg, el_deg, radius_m, yaw_tilt_deg, pitch_tilt_deg, curv) =
                        if i < SLOTS.len() {
                            SLOTS[i]
                        } else {
                            let extra = i - SLOTS.len();
                            let ring = (extra / 2 + 1) as f32;
                            let sign = if extra % 2 == 0 { -1.0 } else { 1.0 };
                            (
                                sign * (58.0 + 28.0 * ring),
                                if extra % 2 == 0 { 8.0 } else { -8.0 },
                                1.55 + 0.12 * ring,
                                0.0,
                                0.0,
                                0.0,
                            )
                        };
                    win.pose.azimuth_rad = wrap_angle_rad(az_deg.to_radians());
                    win.pose.elevation_rad = el_deg.to_radians();
                    win.pose.radius_m = radius_m;
                    win.pose.local_yaw_tilt_rad = yaw_tilt_deg.to_radians();
                    win.pose.local_pitch_tilt_rad = pitch_tilt_deg.to_radians();
                    win.pose.curvature = curv;
                    win.pose = win.pose.clamped();
                }
            }
            LayoutPreset::Cockpit3Slot => {
                let slots_deg: Vec<f32> = match count {
                    1 => vec![0.0],
                    2 => vec![-52.0, 0.0],
                    _ => {
                        let base = [-52.0_f32, 0.0, 52.0];
                        (0..count)
                            .map(|i| {
                                if i < base.len() {
                                    base[i]
                                } else {
                                    let extra = i - base.len();
                                    let ring = (extra / 2 + 1) as f32;
                                    let sign = if extra % 2 == 0 { -1.0 } else { 1.0 };
                                    sign * (52.0 + 30.0 * ring)
                                }
                            })
                            .collect()
                    }
                };
                self.assign_arc_poses(&slots_deg);
            }
            LayoutPreset::SideBySide2Slot => {
                let slots_deg: Vec<f32> = match count {
                    1 => vec![0.0],
                    _ => {
                        let base = [-28.0_f32, 28.0];
                        (0..count)
                            .map(|i| {
                                if i < base.len() {
                                    base[i]
                                } else {
                                    let extra = i - base.len();
                                    let ring = (extra / 2 + 1) as f32;
                                    let sign = if extra % 2 == 0 { -1.0 } else { 1.0 };
                                    sign * (28.0 + 48.0 * ring)
                                }
                            })
                            .collect()
                    }
                };
                self.assign_arc_poses(&slots_deg);
            }
        }
    }

    /// Sets uniform curvature in `[0.0, 1.0]` on all windows tracking global curvature.
    pub fn set_global_curvature(&mut self, curvature: f32) {
        let k = curvature.clamp(0.0, 1.0);
        self.global_curvature = k;
        for win in &mut self.windows {
            if win.global_curvature {
                win.pose.curvature = k;
            }
        }
    }

    /// Adjusts a window's radial depth, clamped to `[MIN_RADIUS_M, MAX_RADIUS_M]`.
    pub fn adjust_window_depth(&mut self, id: WindowSurfaceId, delta_m: f32) {
        if let Some(win) = self.get_mut(id) {
            win.pose.radius_m = (win.pose.radius_m + delta_m).clamp(MIN_RADIUS_M, MAX_RADIUS_M);
        }
    }

    /// Adjusts an individual window's curvature in `[0.0, 1.0]` and detaches it from global curvature.
    pub fn adjust_window_curvature(&mut self, id: WindowSurfaceId, delta: f32) {
        if let Some(win) = self.get_mut(id) {
            win.pose.curvature = (win.pose.curvature + delta).clamp(0.0, 1.0);
            win.global_curvature = false;
        }
    }

    /// Updates a window's spherical azimuth and elevation angles from a grab-bar drag.
    pub fn drag_window_spherical(
        &mut self,
        id: WindowSurfaceId,
        d_azimuth_rad: f32,
        d_elevation_rad: f32,
    ) {
        if let Some(win) = self.get_mut(id) {
            win.pose.azimuth_rad = wrap_angle_rad(win.pose.azimuth_rad + d_azimuth_rad);
            win.pose.elevation_rad += d_elevation_rad;
            win.pose = win.pose.clamped();
        }
    }

    /// Adjusts a window's local yaw (turn left/right) and pitch (tilt up/down) in radians,
    /// clamped to `[-MAX_TILT_RAD, MAX_TILT_RAD]`. Returns the clamped `(yaw_rad, pitch_rad)`.
    pub fn adjust_window_tilt(
        &mut self,
        id: WindowSurfaceId,
        d_yaw_rad: f32,
        d_pitch_rad: f32,
    ) -> Option<(f32, f32)> {
        let win = self.get_mut(id)?;
        win.pose.local_yaw_tilt_rad += d_yaw_rad;
        win.pose.local_pitch_tilt_rad += d_pitch_rad;
        win.pose = win.pose.clamped();
        Some((win.pose.local_yaw_tilt_rad, win.pose.local_pitch_tilt_rad))
    }

    /// Resets a window's local yaw and pitch tilt back to `0.0` radians (straight camera-facing).
    pub fn reset_window_tilt(&mut self, id: WindowSurfaceId) -> bool {
        let Some(win) = self.get_mut(id) else {
            return false;
        };
        win.pose.local_yaw_tilt_rad = 0.0;
        win.pose.local_pitch_tilt_rad = 0.0;
        true
    }

    /// Resizes a window's 3D panel dimensions independently and returns `(new_size_m, target_pixels)`.
    pub fn resize_window_m(
        &mut self,
        id: WindowSurfaceId,
        d_width_m: f32,
        d_height_m: f32,
    ) -> Option<([f32; 2], [u32; 2])> {
        let win = self.get_mut(id)?;
        win.pose.size_m[0] =
            (win.pose.size_m[0] + d_width_m).clamp(MIN_PANEL_WIDTH_M, MAX_PANEL_WIDTH_M);
        win.pose.size_m[1] =
            (win.pose.size_m[1] + d_height_m).clamp(MIN_PANEL_HEIGHT_M, MAX_PANEL_HEIGHT_M);
        win.pose = win.pose.clamped();
        let px = target_pixels_for_panel(win.original_pixel_size, win.pose.size_m);
        Some((win.pose.size_m, px))
    }

    /// Uniformly scales a window's 3D panel size while preserving aspect ratio, returning `(new_size_m, target_pixels)`.
    pub fn scale_window_uniform(
        &mut self,
        id: WindowSurfaceId,
        factor: f32,
    ) -> Option<([f32; 2], [u32; 2])> {
        let win = self.get_mut(id)?;
        let f = factor.max(0.01);
        let [w0, h0] = win.pose.size_m;
        let min_f = (MIN_PANEL_WIDTH_M / w0.max(0.01)).max(MIN_PANEL_HEIGHT_M / h0.max(0.01));
        let max_f = (MAX_PANEL_WIDTH_M / w0.max(0.01)).min(MAX_PANEL_HEIGHT_M / h0.max(0.01));
        let clamped_f = f.clamp(min_f.min(1.0), max_f.max(1.0));
        win.pose.size_m = [
            (w0 * clamped_f).clamp(MIN_PANEL_WIDTH_M, MAX_PANEL_WIDTH_M),
            (h0 * clamped_f).clamp(MIN_PANEL_HEIGHT_M, MAX_PANEL_HEIGHT_M),
        ];
        win.pose = win.pose.clamped();
        let px = target_pixels_for_panel(win.original_pixel_size, win.pose.size_m);
        Some((win.pose.size_m, px))
    }

    /// Restores a window's 3D panel size and target pixels back to its original pre-spatial dimensions.
    pub fn reset_window_size(&mut self, id: WindowSurfaceId) -> Option<([f32; 2], [u32; 2])> {
        let win = self.get_mut(id)?;
        win.pose.size_m = size_from_pixel_bounds(win.original_pixel_size);
        win.pose = win.pose.clamped();
        Some((win.pose.size_m, win.original_pixel_size))
    }

    /// Toggles a window between 3D spatial hosting and `Native2dPopOut` fallback.
    /// Returns `Some(true)` if now popped out, `Some(false)` if restored to 3D, or `None` if missing.
    pub fn toggle_native_2d_popout(&mut self, id: WindowSurfaceId) -> Option<bool> {
        let win = self.get_mut(id)?;
        if win.focus_tier == WindowFocusTier::Native2dPopOut {
            win.focus_tier = WindowFocusTier::PeripheralVisible;
            Some(false)
        } else {
            win.focus_tier = WindowFocusTier::Native2dPopOut;
            if self.focused_id == Some(id) {
                self.focused_id = None;
            }
            Some(true)
        }
    }

    /// Removes a window from the manager and clears `focused_id` if it was focused.
    pub fn close_window(&mut self, id: WindowSurfaceId) {
        self.windows.retain(|w| w.metadata.id != id);
        if self.focused_id == Some(id) {
            self.focused_id = None;
        }
    }

    /// Reclassifies every window's [`WindowFocusTier`] against the current camera yaw and horizontal FOV.
    pub fn update_focus_tiers(&mut self, camera_yaw_rad: f32, hfov_rad: f32) {
        let half_fov = (hfov_rad.abs() * 0.5).max(0.01);
        let focused = self.focused_id;

        for win in &mut self.windows {
            if win.focus_tier == WindowFocusTier::Native2dPopOut {
                continue;
            }
            if Some(win.metadata.id) == focused {
                win.focus_tier = WindowFocusTier::FocusedPrimary;
                continue;
            }

            let delta_yaw = wrap_angle_rad(win.pose.azimuth_rad - camera_yaw_rad).abs();
            let panel_half_span = (0.5 * win.pose.size_m[0]) / win.pose.radius_m.max(0.1);
            if delta_yaw <= half_fov + panel_half_span {
                win.focus_tier = WindowFocusTier::PeripheralVisible;
            } else {
                win.focus_tier = WindowFocusTier::OffFrustumParked;
            }
        }
    }

    /// Performs exact analytical ray-plane / ray-cylinder picking across all 3D-rendered windows.
    pub fn raycast(&self, ray: Ray3D) -> Option<DetailedPanelHit> {
        let mut best: Option<(f32, DetailedPanelHit)> = None;

        for win in &self.windows {
            if !win.focus_tier.is_rendered_in_3d() {
                continue;
            }
            if let Some((t, hit)) =
                raycast::intersect_panel(win.metadata.id, &win.pose, win.metadata.pixel_size, ray)
            {
                if best.as_ref().is_none_or(|(best_t, _)| t < *best_t) {
                    best = Some((t, hit));
                }
            }
        }

        best.map(|(_, hit)| hit)
    }

    fn assign_arc_poses(&mut self, slots_deg: &[f32]) {
        for (win, &deg) in self.windows.iter_mut().zip(slots_deg.iter()) {
            win.pose.azimuth_rad = wrap_angle_rad(deg.to_radians());
            win.pose.elevation_rad = 0.0;
            win.pose.radius_m = DEFAULT_RADIUS_M;
            win.pose.local_yaw_tilt_rad = 0.0;
            win.pose.local_pitch_tilt_rad = 0.0;
            if win.global_curvature {
                win.pose.curvature = self.global_curvature;
            }
            win.pose = win.pose.clamped();
        }
    }

    fn next_slot_azimuth_deg(&self) -> f32 {
        let candidates: &[f32] = match self.layout_preset {
            LayoutPreset::Cockpit3Slot => &[0.0, -52.0, 52.0, -82.0, 82.0, -112.0, 112.0],
            LayoutPreset::SideBySide2Slot => &[-28.0, 28.0, -76.0, 76.0, -112.0, 112.0],
            LayoutPreset::Free3d => &[0.0, -35.0, 35.0, -70.0, 70.0],
        };

        for &deg in candidates {
            let rad = deg.to_radians();
            let occupied = self
                .windows
                .iter()
                .any(|w| wrap_angle_rad(w.pose.azimuth_rad - rad).abs() < 10.0_f32.to_radians());
            if !occupied {
                return deg;
            }
        }

        let idx = self.windows.len() as isize;
        let step = ((idx + 1) / 2) as f32 * 30.0;
        let sign = if idx % 2 == 0 { 1.0 } else { -1.0 };
        sign * (52.0 + step)
    }
}

fn size_from_pixel_bounds(pixel_size: [u32; 2]) -> [f32; 2] {
    if pixel_size[0] == 0 || pixel_size[1] == 0 {
        return [0.96, 0.54];
    }
    let aspect = pixel_size[0] as f32 / pixel_size[1] as f32;
    let width = 0.96_f32;
    let height = (width / aspect).clamp(0.32, 1.25);
    [width, height]
}

/// Maps physical 3D panel meters to sharp OS pixel dimensions proportional to the window's original pixel density.
pub fn target_pixels_for_panel(original_pixel_size: [u32; 2], size_m: [f32; 2]) -> [u32; 2] {
    let base_ppm = (original_pixel_size[0].max(320) as f32 / 0.96).clamp(900.0, 2000.0);
    let w = (size_m[0] * base_ppm).round().clamp(320.0, 3840.0) as u32;
    let h = (size_m[1] * base_ppm).round().clamp(220.0, 2160.0) as u32;
    [w, h]
}

fn wrap_angle_rad(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn make_meta(id: u64, title: &str) -> OsWindowMetadata {
        OsWindowMetadata {
            id: WindowSurfaceId(id),
            title: title.to_string(),
            app_identifier: "test.exe".to_string(),
            pixel_size: [1920, 1080],
            parent_id: None,
            relative_offset_px: [0, 0],
            requires_2d_fallback: false,
        }
    }

    fn ray_toward_uv(origin: Vec3, pose: &SpatialWindowPose, u: f32, v: f32) -> Ray3D {
        let target = panel_surface_point(pose, u, v);
        let dir = (target - origin).normalize();
        Ray3D {
            origin: origin.to_array(),
            direction: dir.to_array(),
        }
    }

    #[test]
    fn analytical_raycast_curved_and_flat_tilted_panels() {
        for &curvature in &[1.0_f32, 0.6_f32, 0.0_f32] {
            let mut wm = SpatialWindowManager::new();
            wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(1, "Tilted")));
            wm.set_global_curvature(curvature);

            {
                let win = wm.get_mut(WindowSurfaceId(1)).unwrap();
                win.pose.azimuth_rad = 22.0_f32.to_radians();
                win.pose.elevation_rad = -8.0_f32.to_radians();
                win.pose.radius_m = 1.40;
                win.pose.local_yaw_tilt_rad = 0.18;
                win.pose.local_pitch_tilt_rad = -0.12;
            }

            let pose = wm.get(WindowSurfaceId(1)).unwrap().pose;
            let origins = [Vec3::ZERO, Vec3::new(0.25, -0.15, 0.30)];

            for origin in origins {
                for &(target_u, target_v) in &[(0.5, 0.5), (0.2, 0.3), (0.85, 0.75)] {
                    let expected_pt = panel_surface_point(&pose, target_u, target_v);
                    let expected_dist = (expected_pt - origin).length();
                    let ray = ray_toward_uv(origin, &pose, target_u, target_v);

                    let hit = wm
                        .raycast(ray)
                        .expect("ray aimed at panel UV should intersect");
                    assert_eq!(hit.surface_hit.window_id, WindowSurfaceId(1));
                    assert!(
                        (hit.surface_hit.u - target_u).abs() < 1e-4,
                        "k={curvature}: expected u={target_u}, got {}",
                        hit.surface_hit.u
                    );
                    assert!(
                        (hit.surface_hit.v - target_v).abs() < 1e-4,
                        "k={curvature}: expected v={target_v}, got {}",
                        hit.surface_hit.v
                    );
                    assert!(
                        (hit.surface_hit.distance_m - expected_dist).abs() < 1e-4,
                        "k={curvature}: expected dist={expected_dist}, got {}",
                        hit.surface_hit.distance_m
                    );
                }
            }
        }
    }

    #[test]
    fn raycast_selects_nearest_panel_and_classifies_regions() {
        let mut wm = SpatialWindowManager::new();
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(1, "Back")));
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(2, "Front")));

        // Overlap both windows at center (0 deg) at different depths.
        wm.get_mut(WindowSurfaceId(1)).unwrap().pose.azimuth_rad = 0.0;
        wm.get_mut(WindowSurfaceId(1)).unwrap().pose.radius_m = 1.80;
        wm.get_mut(WindowSurfaceId(2)).unwrap().pose.azimuth_rad = 0.0;
        wm.get_mut(WindowSurfaceId(2)).unwrap().pose.radius_m = 1.15;

        let front_pose = wm.get(WindowSurfaceId(2)).unwrap().pose;

        // Client area
        let client_hit = wm
            .raycast(ray_toward_uv(Vec3::ZERO, &front_pose, 0.5, 0.5))
            .unwrap();
        assert_eq!(client_hit.surface_hit.window_id, WindowSurfaceId(2));
        assert_eq!(client_hit.region, PanelHitRegion::ClientArea);

        // Grab bar (top bar center)
        let grab_hit = wm
            .raycast(ray_toward_uv(Vec3::ZERO, &front_pose, 0.5, 0.02))
            .unwrap();
        assert_eq!(grab_hit.surface_hit.window_id, WindowSurfaceId(2));
        assert_eq!(grab_hit.region, PanelHitRegion::GrabBar);

        // Close button (top right corner)
        let close_hit = wm
            .raycast(ray_toward_uv(Vec3::ZERO, &front_pose, 0.97, 0.02))
            .unwrap();
        assert_eq!(close_hit.surface_hit.window_id, WindowSurfaceId(2));
        assert_eq!(close_hit.region, PanelHitRegion::CloseButton);

        // Resize edge (bottom/side edge)
        let resize_hit = wm
            .raycast(ray_toward_uv(Vec3::ZERO, &front_pose, 0.005, 0.5))
            .unwrap();
        assert_eq!(resize_hit.region, PanelHitRegion::ResizeEdge);
    }

    #[test]
    fn layout_presets_depth_clamping_and_curvature() {
        let mut wm = SpatialWindowManager::new();
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(1, "One")));
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(2, "Two")));
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(3, "Three")));

        // Apply Cockpit3Slot: -52 / 0 / +52 deg.
        wm.apply_layout_preset(LayoutPreset::Cockpit3Slot);
        assert_eq!(wm.layout_preset(), LayoutPreset::Cockpit3Slot);
        let az_cockpit: Vec<f32> = wm
            .windows()
            .iter()
            .map(|w| w.pose.azimuth_rad.to_degrees())
            .collect();
        assert!((az_cockpit[0] - (-52.0)).abs() < 1e-3);
        assert!((az_cockpit[1] - 0.0).abs() < 1e-3);
        assert!((az_cockpit[2] - 52.0).abs() < 1e-3);

        // Apply SideBySide2Slot: first two at -28 / +28 deg.
        wm.apply_layout_preset(LayoutPreset::SideBySide2Slot);
        assert_eq!(wm.layout_preset(), LayoutPreset::SideBySide2Slot);
        assert!((wm.windows()[0].pose.azimuth_rad.to_degrees() - (-28.0)).abs() < 1e-3);
        assert!((wm.windows()[1].pose.azimuth_rad.to_degrees() - 28.0).abs() < 1e-3);

        // Switch to Free3d -> aligned multi-depth, staggered elevation, and free drag still works.
        wm.apply_layout_preset(LayoutPreset::Free3d);
        assert_eq!(wm.layout_preset(), LayoutPreset::Free3d);
        assert!((wm.windows()[0].pose.radius_m - 1.05).abs() < 1e-4);
        assert!((wm.windows()[1].pose.radius_m - 1.48).abs() < 1e-4);
        assert!((wm.windows()[1].pose.elevation_rad.to_degrees() - 10.0).abs() < 1e-3);
        for win in wm.windows() {
            assert!(win.pose.local_yaw_tilt_rad.abs() < 1e-6);
            assert!(win.pose.local_pitch_tilt_rad.abs() < 1e-6);
        }
        let free_az_before = wm.get(WindowSurfaceId(1)).unwrap().pose.azimuth_rad;
        wm.drag_window_spherical(WindowSurfaceId(1), 0.15, 0.10);
        assert!(
            (wm.get(WindowSurfaceId(1)).unwrap().pose.azimuth_rad - (free_az_before + 0.15)).abs()
                < 1e-5
        );

        // Depth clamping [MIN_RADIUS_M, MAX_RADIUS_M].
        wm.adjust_window_depth(WindowSurfaceId(1), -10.0);
        assert!((wm.get(WindowSurfaceId(1)).unwrap().pose.radius_m - MIN_RADIUS_M).abs() < 1e-6);
        wm.adjust_window_depth(WindowSurfaceId(1), 10.0);
        assert!((wm.get(WindowSurfaceId(1)).unwrap().pose.radius_m - MAX_RADIUS_M).abs() < 1e-6);

        // Individual curvature override detaches from global curvature.
        wm.adjust_window_curvature(WindowSurfaceId(2), 0.60);
        assert!((wm.get(WindowSurfaceId(2)).unwrap().pose.curvature - 0.60).abs() < 1e-6);
        assert!(!wm.get(WindowSurfaceId(2)).unwrap().global_curvature);
        wm.set_global_curvature(0.25);
        assert!((wm.global_curvature() - 0.25).abs() < 1e-6);
        assert!((wm.get(WindowSurfaceId(1)).unwrap().pose.curvature - 0.25).abs() < 1e-6);
        assert!((wm.get(WindowSurfaceId(2)).unwrap().pose.curvature - 0.60).abs() < 1e-6);
    }

    #[test]
    fn focus_tiers_cycle_popout_and_raycast_culling() {
        let mut wm = SpatialWindowManager::new();
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(1, "Center")));
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(2, "Left")));
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(3, "FarRight")));

        wm.get_mut(WindowSurfaceId(1)).unwrap().pose.azimuth_rad = 0.0;
        wm.get_mut(WindowSurfaceId(2)).unwrap().pose.azimuth_rad = -40.0_f32.to_radians();
        wm.get_mut(WindowSurfaceId(3)).unwrap().pose.azimuth_rad = 110.0_f32.to_radians();

        // FocusedPrimary (1), PeripheralVisible (2), OffFrustumParked (3) under 68 deg FOV at yaw 0.
        let hfov = 68.0_f32.to_radians();
        wm.update_focus_tiers(0.0, hfov);
        assert_eq!(
            wm.get(WindowSurfaceId(1)).unwrap().focus_tier,
            WindowFocusTier::FocusedPrimary
        );
        assert_eq!(
            wm.get(WindowSurfaceId(2)).unwrap().focus_tier,
            WindowFocusTier::PeripheralVisible
        );
        assert_eq!(
            wm.get(WindowSurfaceId(3)).unwrap().focus_tier,
            WindowFocusTier::OffFrustumParked
        );

        // Off-frustum parked window is skipped by raycast even if aimed directly at it.
        let far_pose = wm.get(WindowSurfaceId(3)).unwrap().pose;
        assert!(wm
            .raycast(ray_toward_uv(Vec3::ZERO, &far_pose, 0.5, 0.5))
            .is_none());

        // Cycle focus forward -> Window 2 becomes FocusedPrimary.
        assert_eq!(wm.cycle_focus(1, 0.0, hfov), Some(WindowSurfaceId(2)));
        assert_eq!(wm.focused_id(), Some(WindowSurfaceId(2)));
        assert_eq!(
            wm.get(WindowSurfaceId(2)).unwrap().focus_tier,
            WindowFocusTier::FocusedPrimary
        );

        // Toggle Native2dPopOut on Window 2 -> preserved by update_focus_tiers and skipped by raycast.
        assert_eq!(wm.toggle_native_2d_popout(WindowSurfaceId(2)), Some(true));
        assert_eq!(
            wm.get(WindowSurfaceId(2)).unwrap().focus_tier,
            WindowFocusTier::Native2dPopOut
        );
        wm.update_focus_tiers(0.0, hfov);
        assert_eq!(
            wm.get(WindowSurfaceId(2)).unwrap().focus_tier,
            WindowFocusTier::Native2dPopOut
        );
        let popped_pose = wm.get(WindowSurfaceId(2)).unwrap().pose;
        assert!(wm
            .raycast(ray_toward_uv(Vec3::ZERO, &popped_pose, 0.5, 0.5))
            .is_none());

        // Restore from Native2dPopOut.
        assert_eq!(wm.toggle_native_2d_popout(WindowSurfaceId(2)), Some(false));
        assert!(wm.focus_window(WindowSurfaceId(2), 0.0, hfov));
        assert_eq!(wm.focused_id(), Some(WindowSurfaceId(2)));
    }

    #[test]
    fn window_tilt_adjustment_clamping_and_reset() {
        let mut wm = SpatialWindowManager::new();
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(make_meta(1, "Tiltable")));
        let id = WindowSurfaceId(1);

        let initial = wm.get(id).unwrap().pose;
        assert!((initial.local_yaw_tilt_rad - 0.0).abs() < 1e-6);
        assert!((initial.local_pitch_tilt_rad - 0.0).abs() < 1e-6);

        let (yaw, pitch) = wm.adjust_window_tilt(id, 0.10, -0.15).unwrap();
        assert!((yaw - 0.10).abs() < 1e-6);
        assert!((pitch - (-0.15)).abs() < 1e-6);

        let (clamped_yaw, clamped_pitch) = wm.adjust_window_tilt(id, 5.0, -5.0).unwrap();
        assert!((clamped_yaw - MAX_TILT_RAD).abs() < 1e-6);
        assert!((clamped_pitch - (-MAX_TILT_RAD)).abs() < 1e-6);

        assert!(wm.reset_window_tilt(id));
        let reset = wm.get(id).unwrap().pose;
        assert!((reset.local_yaw_tilt_rad - 0.0).abs() < 1e-6);
        assert!((reset.local_pitch_tilt_rad - 0.0).abs() < 1e-6);
    }

    #[test]
    fn updated_pixel_size_updates_panel_aspect_ratio() {
        let mut wm = SpatialWindowManager::new();
        let mut meta = make_meta(1, "Resizable");
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(meta.clone()));
        let before = wm.get(WindowSurfaceId(1)).unwrap().pose.size_m;

        meta.pixel_size = [1000, 1000];
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Updated(meta));
        let after = wm.get(WindowSurfaceId(1)).unwrap().pose.size_m;

        assert!((before[0] / before[1] - (1280.0 / 720.0)).abs() < 1e-3);
        assert!((after[0] - after[1]).abs() < 1e-4);
    }

    #[test]
    fn spatial_resize_uniform_scale_preserves_aspect_and_resets_to_original() {
        let mut wm = SpatialWindowManager::new();
        let meta = make_meta(1, "SpatialResizable"); // 1920x1080 -> initial [0.96, 0.54]
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Created(meta.clone()));
        let id = WindowSurfaceId(1);
        let init_size = wm.get(id).unwrap().pose.size_m;

        // Freeform width/height drag resize
        let (dragged_m, dragged_px) = wm.resize_window_m(id, 0.24, -0.04).unwrap();
        assert!((dragged_m[0] - (init_size[0] + 0.24)).abs() < 1e-5);
        assert!((dragged_m[1] - (init_size[1] - 0.04)).abs() < 1e-5);
        assert!(dragged_px[0] > 1920);
        assert!(dragged_px[1] < 1080);

        // Uniform scroll scale preserves exact aspect ratio even when clamped
        let aspect_before = dragged_m[0] / dragged_m[1];
        let (scaled_m, _) = wm.scale_window_uniform(id, 1.25).unwrap();
        assert!(((scaled_m[0] / scaled_m[1]) - aspect_before).abs() < 1e-4);

        // OS Updated pixel_size change preserves user's scaled width rather than snapping back to 0.96
        let mut os_meta = meta;
        os_meta.pixel_size = [1600, 1000];
        wm.apply_lifecycle_event(OsWindowLifecycleEvent::Updated(os_meta));
        let after_update = wm.get(id).unwrap().pose.size_m;
        assert!((after_update[0] - scaled_m[0]).abs() < 1e-4);
        assert!((after_update[0] / after_update[1] - 1.6).abs() < 1e-3);

        // Reset restores original pre-spatial panel size and pixel dimensions
        let (reset_m, reset_px) = wm.reset_window_size(id).unwrap();
        assert_eq!(reset_px, [1920, 1080]);
        assert!((reset_m[0] - init_size[0]).abs() < 1e-5);
        assert!((reset_m[1] - init_size[1]).abs() < 1e-5);
    }
}
