use spatial_core::{
    GpuBackendPreference, SpatialWindowPose, DEFAULT_CURVATURE, DEFAULT_FOCUSED_FOV_DEG,
    DEFAULT_OVERVIEW_FOV_DEG, DEFAULT_PANINI_D, MAX_FOV_DEG, MIN_FOV_DEG,
};

fn main() {
    let default_pose = SpatialWindowPose::default();
    let backend = GpuBackendPreference::default();

    println!("spatial-desktop workspace ready (P1-01 contract lock)");
    println!("  Backend Policy : {backend:?}");
    println!(
        "  FOV Range      : {:.0} deg .. {:.0} deg (Focused {:.0} deg, Overview {:.0} deg)",
        MIN_FOV_DEG, MAX_FOV_DEG, DEFAULT_FOCUSED_FOV_DEG, DEFAULT_OVERVIEW_FOV_DEG
    );
    println!(
        "  Panini / Curve : d={:.2}, curvature={:.2}, radius={:.2}m",
        DEFAULT_PANINI_D, DEFAULT_CURVATURE, default_pose.radius_m
    );
}
