# Supporting Research: Wide-FOV Camera Projections, Analytical Raycasting & Text Readability

> **Document Role:** Mathematical and graphics engineering reference for `spatial-camera` and `spatial-renderer`.

---

## 1. The Wide-FOV Monitor Problem

When a seated user views a conventional flat monitor ($16:9$ or $21:9$) typically subtending $45^\circ\text{--}55^\circ$ of their physical visual field, rendering a virtual 3D scene with a $140^\circ\text{--}160^\circ$ horizontal field of view creates a geometric conflict if a standard **rectilinear (pinhole) projection** is used:

1. **Peripheral Area Inflation ($\sec^3\theta$ solid-angle distortion):**
   - Under rectilinear projection, the Jacobian determinant mapping differential solid angle on the viewing sphere to screen area grows as $\frac{1}{\cos^3\alpha}$ (where $\alpha$ is the angle from the optical axis).
   - At $\theta = 65^\circ$ from center ($130^\circ$ total horizontal FOV), objects are stretched horizontally by $\sec^2(65^\circ) \approx 5.6\times$.
   - At $\theta = 80^\circ$ from center ($160^\circ$ total horizontal FOV), objects are stretched horizontally by $\sec^2(80^\circ) \approx 33.1\times$!
2. **Foveal Resolution Loss (Pixels Per Degree Drop):**
   - Because peripheral stretching consumes huge screen real estate at the left/right edges of the monitor, the central window at $\theta = 0^\circ$ is compressed into a tiny fraction of the monitor's pixels, rendering 11pt code text unreadable.

---

## 2. Candidate Projection Models for `spatial-camera`

### Model A: Standard Rectilinear Perspective (Baseline for $\Theta_{\text{display}} \in [80^\circ, 100^\circ]$)
Given view-space coordinates $(x, y, z)$ with camera looking along $-z$:
$$u_{\text{rect}} = \frac{x}{-z}, \qquad v_{\text{rect}} = \frac{y}{-z}$$
Normalized device coordinates (NDC $\in [-1, 1]$) for horizontal FOV $\Theta$:
$$x_{\text{ndc}} = \frac{u_{\text{rect}}}{\tan(\Theta / 2)}, \qquad y_{\text{ndc}} = \frac{v_{\text{rect}} \cdot \text{aspect}}{\tan(\Theta / 2)}$$

### Model B: General Panini (Cylindrical-Stereographic) Projection ($\Theta_{\text{display}} \in [100^\circ, 155^\circ]$)
Derived by Sharpless, Postle, and German (2010), the General Panini projection first projects the 3D scene onto a vertical unit cylinder around the camera, and then projects from a point at distance $d \ge 0$ behind the camera axis onto the flat screen plane:

1. **Convert View-Space Direction $(x, y, z)$ to Cylindrical Angles $(\theta, \tan\phi)$:**
   $$\theta = \arctan2(x, -z), \qquad \tan\phi = \frac{y}{\sqrt{x^2 + z^2}}$$
2. **Apply Panini Compression Factor $S(\theta, d)$ with $d \in [0, 1]$:**
   $$S(\theta, d) = \frac{d + 1}{d + \cos\theta}$$
   $$u_{\text{panini}} = S(\theta, d) \cdot \sin\theta, \qquad v_{\text{panini}} = S(\theta, d) \cdot \tan\phi$$
3. **Normalize by Half-FOV Edge Coordinate $u_{\max} = S(\Theta/2, d) \cdot \sin(\Theta/2)$:**
   $$x_{\text{ndc}} = \frac{u_{\text{panini}}}{u_{\max}}, \qquad y_{\text{ndc}} = \frac{v_{\text{panini}} \cdot \text{aspect}}{u_{\max}}$$

#### Why General Panini Is Ideal for Floating 2D Desktop Windows
- **Vertical Lines Stay 100% Straight:** Because $u_{\text{panini}}$ is independent of vertical elevation $\phi$, every vertical line in 3D space (specifically the left and right edges of floating rectangular windows and vertical code sidebars) renders as a completely straight vertical line on the monitor!
- **Smoothly Tunable via $d \in [0, 1]$:**
  - Setting $d = 0$ yields exact Rectilinear Perspective ($S(\theta, 0) = 1/\cos\theta$, so $u = \tan\theta$).
  - Setting $d = 1$ yields the stereographic Panini projection, which preserves local aspect ratios of peripheral windows up to $150^\circ$ FOV while keeping the center window large and readable.

### Model C: Closed-Form Analytical Inverse Panini (For 3D Mouse Raycasting)
To raycast a mouse click at screen NDC $(x_{\text{ndc}}, y_{\text{ndc}}) \in [-1, 1]^2$ into the 3D scene without slow iterative numerical solvers:
1. Recover unnormalized Panini plane coordinates:
   $$u_p = x_{\text{ndc}} \cdot u_{\max}, \qquad v_p = \frac{y_{\text{ndc}} \cdot u_{\max}}{\text{aspect}}$$
2. Let $k = \frac{u_p}{d + 1}$. From $\sin\theta = k(d + \cos\theta)$ and $\sin^2\theta + \cos^2\theta = 1$, we obtain the quadratic in $\cos\theta$:
   $$(1 + k^2)\cos^2\theta + (2 k^2 d)\cos\theta + (k^2 d^2 - 1) = 0$$
3. Solving for the forward-hemisphere root:
   $$\cos\theta = \frac{-k^2 d + \sqrt{1 + k^2(1 - d^2)}}{1 + k^2}, \qquad \sin\theta = k(d + \cos\theta)$$
4. Recover vertical tangent and normalized 3D view-space ray $\hat{\mathbf{r}}$:
   $$\tan\phi = \frac{v_p}{S(\theta, d)} = \frac{v_p (d + \cos\theta)}{d + 1}$$
   $$\hat{\mathbf{r}}_{\text{view}} = \frac{(\sin\theta,\; \tan\phi,\; -\cos\theta)}{\sqrt{1 + \tan^2\phi}}$$

---

## 3. Two Rendering Paths for Panini Projection (To Compare in `POC-02`)

1. **Path 1: Vertex-Level Panini Projection + Tessellated Window Grids ($32 \times 18$ subdivisions per window)**
   - **How it works:** The vertex shader directly evaluates $(u_{\text{panini}}, v_{\text{panini}})$ for each vertex of the subdivided window mesh.
   - **Huge Advantage for Text Readability:** The window texture is sampled **only once** in the fragment shader directly from the original OS window texture using hardware 16x Anisotropic Mipmapping! There is **zero secondary post-process resampling blur** on text glyphs!
2. **Path 2: Off-Screen Supersampled Render ($1.3\times$) + Post-Process Panini Warp Shader**
   - **How it works:** Renders the scene to an off-screen texture (or dual-frustum cubemap for $>140^\circ$) and warps it in a full-screen pass.
   - **Drawback:** Resampling an already-rasterized texture in a post-process pass softens 1-pixel font stems unless supersampled at $\ge 1.4\times$ resolution.

> **Recommendation for `POC-02`:** Benchmark **Path 1 (Vertex-Level Panini on Subdivided Window Meshes + Single-Sample 16x Anisotropic CAS Fragment Shader)** against **Path 2 (Post-Process Panini)**. Path 1 is mathematically expected to produce significantly sharper text at lower GPU cost!
