//! Procedural interactive mock windows (`P2-03`) implementing `spatial-core` HAL traits.

mod platform;
mod text;
mod windows;

pub use platform::MockPlatform;
pub use windows::{MockWindowKind, DEFAULT_WINDOW_SIZE};

pub use spatial_core::{
    ExternalGpuTexture, OsInputRouter, OsWindowController, OsWindowLifecycleEvent,
    OsWindowMetadata, WindowCaptureProvider,
};
