# POC-01: Zero-Copy WGC → `wgpu` Texture Benchmark

Standalone Phase 0 benchmark for `spatial-desktop` validating **`OQ-01`** and **`ADR-004`**:
1. **Free-Threaded `Windows.Graphics.Capture`:** Captures a live Windows 10/11 application window in VRAM as a D3D11 `ID3D11Texture2D` (yellow capture border disabled where supported).
2. **Zero-Copy Shared NT Handle Interop:** Copies each damaged WGC frame GPU-to-GPU into a persistent `ID3D11Texture2D` (`D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE` + shared `ID3D11Fence`) and imports it directly into **`wgpu`**:
   - **DX12 path:** `ID3D12Device::OpenSharedHandle` + `ID3D12CommandQueue::Wait`
   - **Vulkan path:** `VK_KHR_external_memory_win32` + `VK_KHR_external_semaphore_win32` (`VkTimelineSemaphore`)
3. **3D Validation & `< 1.5 ms` Target:** Renders the live window onto a gently rotating 3D quad with zero CPU pixel readback and measures min/mean/p50/p95/p99/max latency across 1,000 frames.

---

## Build & Unit Tests

From PowerShell inside `spatial-desktop/poc/wgc-zero-copy/`:

```powershell
# Run unit tests (window discovery + latency percentile statistics)
cargo test --release

# Build optimized release binary
cargo build --release
```

---

## Live Controls & CLI Options

| Flag | Description |
|---|---|
| `--list-windows` | Lists visible top-level windows eligible for WGC capture and exits |
| `--window <substring>` | Captures the first visible window whose title contains `<substring>` |
| `--backend <dx12\|vulkan>` | Selects `wgpu` DX12 or Vulkan backend (default: `dx12`) |
| `--benchmark <N>` | Measures `N` WGC-updated frames with GPU sync wait, prints report, and exits |
| `--no-vsync` | Disables VSync (`Immediate`/`Mailbox`) during interactive preview |

| Key | Interactive Action |
|---|---|
| **`Space`** | Pause / resume gentle 3D quad rotation |
| **`Tab`** | Switch capture to the next visible desktop window |
| **`V`** | Toggle VSync on/off |
| **`B`** | Run an interactive 1,000-frame benchmark burst without closing |
| **`Esc`** | Print session latency summary and exit |

---

## `OQ-01` Evaluation Procedure (DX12 vs. Vulkan Head-to-Head)

Keep an active window open (for example, VS Code or Chrome scrolling / playing a 60 FPS video so WGC produces continuous frame updates), then run:

```powershell
# 1. Inspect available windows
cargo run --release -- --list-windows

# 2. Benchmark DX12 over 1,000 live captured frames
cargo run --release -- --backend dx12 --window "Chrome" --benchmark 1000

# 3. Benchmark Vulkan over 1,000 live captured frames
cargo run --release -- --backend vulkan --window "Chrome" --benchmark 1000
```

Record both reports (D3D11 Copy, Cross-API Sync, `wgpu` Render+Submit, Total Pipeline p50/p95, and GPU adapter) in `spatial-desktop/DECISIONS.md` (`OQ-01`).
