//! OS-agnostic core contracts, spatial pose types, and Hardware Abstraction Layer (HAL) traits
//! shared across all `spatial-desktop` crates.

pub mod errors;
pub mod platform;
pub mod types;

pub use errors::{CaptureError, PlatformError};
pub use platform::{
    ExternalGpuTexture, OsInputRouter, OsWindowController, OsWindowLifecycleEvent,
    OsWindowMetadata, WindowCaptureProvider,
};
pub use types::{
    CameraAutoReturnMode, GpuBackendPreference, MouseButton, Ray3D, SpatialWindowPose,
    TexturePixelFormat, WindowFocusTier, WindowSurfaceHit, WindowSurfaceId, WorkspaceLayoutMode,
    DEFAULT_CURVATURE, DEFAULT_FOCUSED_FOV_DEG, DEFAULT_OVERVIEW_FOV_DEG, DEFAULT_PANINI_D,
    DEFAULT_RADIUS_M, GENTLE_ARC_CURVATURE, MAX_FOV_DEG, MAX_RADIUS_M, MAX_TILT_RAD, MIN_FOV_DEG,
    MIN_RADIUS_M,
};

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyBackend;

    impl WindowCaptureProvider for DummyBackend {
        fn start_capture(
            &mut self,
            _id: WindowSurfaceId,
            _target_fps: u32,
        ) -> Result<(), CaptureError> {
            Ok(())
        }

        fn set_capture_throttle(
            &mut self,
            _id: WindowSurfaceId,
            _target_fps: u32,
        ) -> Result<(), CaptureError> {
            Ok(())
        }

        fn acquire_latest_frame(
            &mut self,
            _id: WindowSurfaceId,
            _last_seq: u64,
        ) -> Result<Option<ExternalGpuTexture>, CaptureError> {
            Ok(None)
        }

        fn stop_capture(&mut self, _id: WindowSurfaceId) {}
    }

    impl OsWindowController for DummyBackend {
        fn poll_window_events(&mut self) -> Vec<OsWindowLifecycleEvent> {
            Vec::new()
        }

        fn host_window_in_spatial_space(
            &mut self,
            _id: WindowSurfaceId,
        ) -> Result<(), PlatformError> {
            Ok(())
        }

        fn request_pixel_resize(
            &mut self,
            _id: WindowSurfaceId,
            _width_px: u32,
            _height_px: u32,
        ) -> Result<(), PlatformError> {
            Ok(())
        }

        fn activate_window_focus(&mut self, _id: WindowSurfaceId) -> Result<(), PlatformError> {
            Ok(())
        }

        fn set_native_2d_popout(
            &mut self,
            _id: WindowSurfaceId,
            _popped_out: bool,
        ) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    impl OsInputRouter for DummyBackend {
        fn route_pointer_move(&mut self, _hit: WindowSurfaceHit) -> Result<(), PlatformError> {
            Ok(())
        }

        fn route_pointer_button(
            &mut self,
            _hit: WindowSurfaceHit,
            _button: MouseButton,
            _pressed: bool,
        ) -> Result<(), PlatformError> {
            Ok(())
        }

        fn route_pointer_scroll(
            &mut self,
            _hit: WindowSurfaceHit,
            _delta_x: f32,
            _delta_y: f32,
        ) -> Result<(), PlatformError> {
            Ok(())
        }

        fn set_camera_orbit_cursor_lock(&mut self, _locked: bool) {}
    }

    #[test]
    fn spatial_window_pose_defaults_and_clamping_match_oq02() {
        let def = SpatialWindowPose::default();
        assert!((def.radius_m - DEFAULT_RADIUS_M).abs() < 1e-6);
        assert!((def.curvature - 1.0).abs() < 1e-6);

        let extreme = SpatialWindowPose {
            azimuth_rad: 0.75,
            elevation_rad: 5.0,
            radius_m: 0.10,
            local_yaw_tilt_rad: -2.0,
            local_pitch_tilt_rad: 2.0,
            size_m: [0.01, 99.0],
            curvature: 3.5,
        }
        .clamped();

        assert!((extreme.radius_m - MIN_RADIUS_M).abs() < 1e-6);
        assert!(extreme.elevation_rad < std::f32::consts::FRAC_PI_2);
        assert!((extreme.local_yaw_tilt_rad + MAX_TILT_RAD).abs() < 1e-6);
        assert!((extreme.local_pitch_tilt_rad - MAX_TILT_RAD).abs() < 1e-6);
        assert!((extreme.size_m[0] - 0.15).abs() < 1e-6);
        assert!((extreme.size_m[1] - 4.0).abs() < 1e-6);
        assert!((extreme.curvature - 1.0).abs() < 1e-6);
    }

    #[test]
    fn window_surface_hit_clamps_uv_and_pixel_bounds() {
        let id = WindowSurfaceId(42);

        let center = WindowSurfaceHit::from_uv(id, 0.5, 0.5, [1920, 1080], 1.25);
        assert_eq!(center.pixel_x, 960);
        assert_eq!(center.pixel_y, 540);

        let over = WindowSurfaceHit::from_uv(id, 1.5, -0.2, [1920, 1080], 1.25);
        assert!((over.u - 1.0).abs() < 1e-6);
        assert!((over.v - 0.0).abs() < 1e-6);
        assert_eq!(over.pixel_x, 1919);
        assert_eq!(over.pixel_y, 0);

        let zero = WindowSurfaceHit::from_uv(id, 0.5, 0.5, [0, 0], 1.0);
        assert_eq!((zero.pixel_x, zero.pixel_y), (0, 0));
    }

    #[test]
    fn focus_tiers_and_backend_defaults_match_architecture() {
        assert_eq!(WindowFocusTier::FocusedPrimary.recommended_capture_fps(), 120);
        assert_eq!(WindowFocusTier::PeripheralVisible.recommended_capture_fps(), 15);
        assert_eq!(WindowFocusTier::OffFrustumParked.recommended_capture_fps(), 1);
        assert!(!WindowFocusTier::OffFrustumParked.is_rendered_in_3d());
        assert!(WindowFocusTier::FocusedPrimary.is_rendered_in_3d());
        assert_eq!(
            GpuBackendPreference::default(),
            GpuBackendPreference::VulkanPrimaryWithDx12Fallback
        );
        assert!((MIN_FOV_DEG - 55.0).abs() < 1e-6);
        assert!((DEFAULT_PANINI_D - 1.0).abs() < 1e-6);
    }

    #[test]
    fn hal_traits_are_object_safe_and_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<DummyBackend>();
        assert_send_sync::<ExternalGpuTexture>();
        assert_send_sync::<OsWindowMetadata>();

        let mut backend = DummyBackend;
        let cap: &mut dyn WindowCaptureProvider = &mut backend;
        assert!(cap.start_capture(WindowSurfaceId(1), 60).is_ok());

        let mut backend2 = DummyBackend;
        let ctrl: &mut dyn OsWindowController = &mut backend2;
        assert!(ctrl.poll_window_events().is_empty());

        let mut backend3 = DummyBackend;
        let router: &mut dyn OsInputRouter = &mut backend3;
        router.set_camera_orbit_cursor_lock(true);
    }
}
