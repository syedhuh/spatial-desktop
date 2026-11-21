use std::f32::consts::FRAC_PI_2;
use std::fmt;

/// Minimum virtual radius from camera origin (meters).
pub const MIN_RADIUS_M: f32 = 0.80;
/// Maximum virtual radius from camera origin (meters).
pub const MAX_RADIUS_M: f32 = 2.50;
/// Default semicircular cockpit radius (meters).
pub const DEFAULT_RADIUS_M: f32 = 1.25;
/// Maximum user-applied yaw/pitch tilt relative to camera-facing normal (~20 degrees).
pub const MAX_TILT_RAD: f32 = 0.35;

/// Minimum horizontal display FOV in degrees (tuned down from 80 deg per OQ-02 for 1080p code reading).
pub const MIN_FOV_DEG: f32 = 55.0;
/// Maximum simultaneous horizontal display FOV in degrees.
pub const MAX_FOV_DEG: f32 = 160.0;
/// Default Focused Work horizontal FOV (degrees, per OQ-02).
pub const DEFAULT_FOCUSED_FOV_DEG: f32 = 68.0;
/// Default Wide Overview horizontal FOV (degrees, per OQ-02).
pub const DEFAULT_OVERVIEW_FOV_DEG: f32 = 150.0;

/// Default General Panini compression parameter `d` (1.0 = cylindrical-stereographic, per OQ-02).
pub const DEFAULT_PANINI_D: f32 = 1.00;
/// Default panel curvature along cylinder of `radius_m` (1.0 = full cylinder, per OQ-02).
pub const DEFAULT_CURVATURE: f32 = 1.00;
/// Alternative gentle arc curvature preset (`0.60`, per OQ-02).
pub const GENTLE_ARC_CURVATURE: f32 = 0.60;

/// Unique cross-platform identifier for a tracked window surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowSurfaceId(pub u64);

impl fmt::Display for WindowSurfaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "win#{}", self.0)
    }
}

/// Ego-centric spherical/cylindrical pose of a floating 2D window relative to camera origin (0,0,0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialWindowPose {
    /// Horizontal azimuth angle in radians (-PI..PI; 0.0 is dead center forward).
    pub azimuth_rad: f32,
    /// Vertical elevation pitch angle in radians (-PI/2..PI/2; 0.0 is eye level).
    pub elevation_rad: f32,
    /// Radial distance from the stationary camera in virtual meters (default: 1.25m).
    pub radius_m: f32,
    /// Additional user yaw tilt relative to the camera-facing normal (-0.35..0.35 rad).
    pub local_yaw_tilt_rad: f32,
    /// Additional user pitch tilt relative to the camera-facing normal (-0.35..0.35 rad).
    pub local_pitch_tilt_rad: f32,
    /// Physical width and height of the 3D panel in virtual meters.
    pub size_m: [f32; 2],
    /// Curvature factor along the cylinder of radius `radius_m` (0.0 = flat quad, 1.0 = full cylinder).
    pub curvature: f32,
}

impl Default for SpatialWindowPose {
    fn default() -> Self {
        Self {
            azimuth_rad: 0.0,
            elevation_rad: 0.0,
            radius_m: DEFAULT_RADIUS_M,
            local_yaw_tilt_rad: 0.0,
            local_pitch_tilt_rad: 0.0,
            size_m: [0.96, 0.54],
            curvature: DEFAULT_CURVATURE,
        }
    }
}

impl SpatialWindowPose {
    /// Constructs a cockpit slot at the specified azimuth in degrees with `OQ-02` curvature defaults.
    pub fn cockpit_slot(azimuth_deg: f32, radius_m: f32, width_m: f32, height_m: f32) -> Self {
        Self {
            azimuth_rad: azimuth_deg.to_radians(),
            elevation_rad: 0.0,
            radius_m,
            local_yaw_tilt_rad: 0.0,
            local_pitch_tilt_rad: 0.0,
            size_m: [width_m, height_m],
            curvature: DEFAULT_CURVATURE,
        }
        .clamped()
    }

    /// Returns a copy with radius, elevation, local tilt, panel size, and curvature clamped to safe bounds.
    pub fn clamped(mut self) -> Self {
        self.elevation_rad = self.elevation_rad.clamp(-FRAC_PI_2 + 0.01, FRAC_PI_2 - 0.01);
        self.radius_m = self.radius_m.clamp(MIN_RADIUS_M, MAX_RADIUS_M);
        self.local_yaw_tilt_rad = self.local_yaw_tilt_rad.clamp(-MAX_TILT_RAD, MAX_TILT_RAD);
        self.local_pitch_tilt_rad = self.local_pitch_tilt_rad.clamp(-MAX_TILT_RAD, MAX_TILT_RAD);
        self.size_m[0] = self.size_m[0].clamp(0.15, 4.0);
        self.size_m[1] = self.size_m[1].clamp(0.15, 4.0);
        self.curvature = self.curvature.clamp(0.0, 1.0);
        self
    }
}

/// Focus and lifecycle tier of a spatial window, driving both visual prominence and capture LOD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowFocusTier {
    /// Active foreground window receiving keyboard input (100% brightness, full capture rate, CAS sharpening).
    FocusedPrimary,
    /// Visible in current camera frustum but unfocused (dimmed brightness, throttled capture, trilinear mipmaps).
    PeripheralVisible,
    /// Outside current camera frustum (capture throttled to 1 Hz heartbeat; draw call culled).
    OffFrustumParked,
    /// Popped out as a native 2D OS window above the 3D environment (compatibility fallback).
    Native2dPopOut,
}

impl WindowFocusTier {
    /// Target OS window capture frame rate for adaptive LOD throttling (`P5-01`).
    pub fn recommended_capture_fps(&self) -> u32 {
        match self {
            Self::FocusedPrimary => 120,
            Self::PeripheralVisible => 15,
            Self::OffFrustumParked => 1,
            Self::Native2dPopOut => 0,
        }
    }

    /// Baseline visual brightness gain applied in the window fragment shader.
    pub fn brightness_gain(&self) -> f32 {
        match self {
            Self::FocusedPrimary => 1.0,
            Self::PeripheralVisible => 0.82,
            Self::OffFrustumParked | Self::Native2dPopOut => 0.0,
        }
    }

    /// Returns `true` if the window should be submitted as a 3D draw call in the current frame.
    pub fn is_rendered_in_3d(&self) -> bool {
        matches!(self, Self::FocusedPrimary | Self::PeripheralVisible)
    }
}

/// Preferred `wgpu` GPU backend order validated by `POC-01` (`OQ-01` / `ADR-004`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuBackendPreference {
    /// Use Vulkan primary (fastest on Windows RTX 2060 & Linux parity) and fall back to DX12 if needed.
    #[default]
    VulkanPrimaryWithDx12Fallback,
    VulkanOnly,
    Dx12Only,
}

/// Stationary camera auto-return policy (`P1-02`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum CameraAutoReturnMode {
    /// Camera remains wherever the user orbited until explicitly reset.
    #[default]
    Persistent,
    /// Smoothly pulls back toward forward center after releasing orbit drag.
    ElasticTether,
    /// Returns toward center after `delay_secs` of pointer/keyboard inactivity.
    TimeoutReturn { delay_secs: f32 },
}

/// Active spatial window placement mode (`P3-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspaceLayoutMode {
    /// Wrap-around ~160 deg cockpit manifold with magnetic edge snapping.
    #[default]
    SemicircularCockpit,
    /// Unconstrained 3D placement at custom azimuth, elevation, and depth.
    Free3D,
}

/// Pixel format of shared or mock window surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexturePixelFormat {
    Bgra8Unorm,
    Bgra8UnormSrgb,
    Rgba8Unorm,
    Rgba8UnormSrgb,
}

/// Cross-platform mouse button identifiers for OS input routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// World-space 3D ray produced by inverse-Panini or inverse-Rectilinear unprojection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray3D {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
}

/// Normalized 2D hit point on a captured window surface: `u, v` in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowSurfaceHit {
    pub window_id: WindowSurfaceId,
    pub u: f32,
    pub v: f32,
    pub pixel_x: i32,
    pub pixel_y: i32,
    pub distance_m: f32,
}

impl WindowSurfaceHit {
    /// Converts normalized panel `(u, v)` coordinates into clamped 2D texture pixel coordinates.
    pub fn from_uv(
        window_id: WindowSurfaceId,
        u: f32,
        v: f32,
        pixel_size: [u32; 2],
        distance_m: f32,
    ) -> Self {
        let u_clamped = u.clamp(0.0, 1.0);
        let v_clamped = v.clamp(0.0, 1.0);

        let pixel_x = if pixel_size[0] == 0 {
            0
        } else {
            let max_x = (pixel_size[0] - 1) as i32;
            ((u_clamped * pixel_size[0] as f32).floor() as i32).clamp(0, max_x)
        };
        let pixel_y = if pixel_size[1] == 0 {
            0
        } else {
            let max_y = (pixel_size[1] - 1) as i32;
            ((v_clamped * pixel_size[1] as f32).floor() as i32).clamp(0, max_y)
        };

        Self {
            window_id,
            u: u_clamped,
            v: v_clamped,
            pixel_x,
            pixel_y,
            distance_m,
        }
    }
}
