# POC-02: Wide-FOV Projection & Text Readability Testbed

Standalone Phase 0 benchmark for `spatial-desktop` validating:
1. **Standard Rectilinear vs. General Panini Projection** across $75^\circ\text{--}155^\circ$ horizontal FOV (`d = 0.0..1.0`), verifying straight vertical window edges and peripheral proportion preservation.
2. **Flat Quads vs. Curved Cylindrical Panels** (`curvature = 0.0 / 0.6 / 1.0`).
3. **Text Legibility Pipeline:** Gamma-correct sRGB mipmaps + 16x Anisotropic Filtering + Contrast Adaptive Sharpening (CAS) vs. basic un-mipped bilinear sampling on crisp 10px–20px code/browser typography and 1px line pairs.
4. **Closed-Form Analytical Inverse-Panini Raycasting:** Verifying `< 0.1 px` screen-to-panel picking accuracy across every FOV, Panini parameter, and panel curvature.

---

## How to Run

From PowerShell inside `spatial-desktop/poc/wide-fov-projection/`:

```powershell
# 1. Run mathematical round-trip unit tests (Projection + Inverse Raycasting)
cargo test --release

# 2. Launch the interactive 3D testbed
cargo run --release
```

---

## Interactive Controls

| Input | Action |
|---|---|
| **`Right-Click + Drag`** | Smoothly orbit the stationary virtual camera (yaw & pitch) |
| **`Left-Click`** | Analytical inverse-Panini raycast onto any panel; pins reticle & prints pixel accuracy |
| **`Mouse Wheel` / `+` / `-`** | Adjust horizontal display FOV (`75° – 155°`) |
| **`1` / `2` / `3`** | Presets: **Focused Work (`95°`, `d=0.25`)**, **Cockpit (`120°`, `d=0.65`)**, **Wide (`148°`, `d=0.90`)** |
| **`P`** | Cycle Panini parameter `d`: `0.00 (Rectilinear) -> 0.50 -> 0.75 -> 1.00 (Stereographic)` |
| **`Q` / `E`** | Fine-tune Panini `d` in `±0.05` steps |
| **`C`** | Cycle panel curvature: `0.00 (Flat) -> 0.60 (Gentle Arc) -> 1.00 (Full Cylinder)` |
| **`F`** | Toggle texture filtering: `16x Aniso + Gamma-Correct Mipmaps` vs. `Basic Bilinear (Mip 0)` |
| **`S`** | Cycle Contrast Adaptive Sharpening (CAS): `0.00 (Off) -> 0.55 (Medium) -> 0.90 (Strong)` |
| **`T`** | Run 100-point analytical raycast round-trip benchmark across all visible panels |
| **`R` / `Space`** | Smoothly reset camera orientation back to center `(0°, 0°)` |
| **`Esc`** | Exit |

---

## `OQ-02` Evaluation Checklist (For `DECISIONS.md`)
When testing on your monitor, take note of:
1. Comfortable default **Focused Work FOV** (`95°` vs `105°`) and **Overview FOV** (`125°–148°`).
2. Ideal **Panini `d`** where the center VS Code panel stays natural while side panels remain crisp.
3. Preferred **Panel Curvature** (`0.00` Flat vs `0.60` Gentle Arc vs `1.00` Full Cylinder).
4. Preferred **CAS Strength** (`0.00` vs `0.55` vs `0.90`) comparing the bottom 10px–16px calibration strip and 1px line pairs, especially when toggling `[F]`.
