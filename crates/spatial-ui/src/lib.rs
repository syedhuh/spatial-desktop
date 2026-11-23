//! Spatial 3D window chrome, HUD overlays, and launcher UI (`P2-04`, `P6-01`).

pub mod dock;

pub use dock::{DockAction, SpatialDock, DOCK_SURFACE_ID};
pub use spatial_core::WindowFocusTier;
