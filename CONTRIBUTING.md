# Contributing & Dual-Boot Git Workflow (`CONTRIBUTING.md`)

> **Document Role:** Standard operating procedures for Git version control, branch naming, commit hygiene, and synchronizing work seamlessly between Windows 10/11 and Fedora KDE Linux.

---

## 1. Dual-Boot Synchronization Workflow (Windows $\leftrightarrow$ Fedora KDE)

Because development takes place across both **Windows** (primary target for Phases 0–5) and **Fedora KDE Linux** (cross-platform verification and Phase 6 target), follow this checklist whenever starting or finishing a session:

### Starting a Session on Either OS
1. **Pull Latest Changes:**
   ```bash
   git status
   git pull origin main
   ```
   - `git status` checks if your working tree has any uncommitted local edits.
   - `git pull origin main` fetches and merges the latest commits pushed from your other OS session.
2. **Review Session Context:**
   - Check `../SESSION_NOTES.md`, `TASKS.md`, and `DECISIONS.md`.

### Wrapping Up a Session Before Rebooting / Switching OS
1. **Run Cross-Platform Check:**
   ```bash
   cargo test --workspace
   ```
2. **Update Handoff Documentation:**
   - Tell the agent you are wrapping up or switching OS so it updates `TASKS.md` and `../SESSION_NOTES.md`.
3. **Stage, Commit, and Push:**
   ```bash
   git status
   git add spatial-desktop/ SESSION_NOTES.md
   git commit -m "docs(spatial-desktop): add comprehensive architecture and development blueprint"
   git push origin main
   ```

---

## 2. Branch & Commit Conventions

### Branch Naming
- `main`: Always buildable and passing tests across platform-independent crates.
- `poc/<topic>`: Short-lived proof-of-concept benchmark branches (e.g., `poc/wgc-zero-copy`, `poc/wide-fov-panini`).
- `feat/<phase>-<subsystem>`: Feature branches mapped to `TASKS.md` IDs (e.g., `feat/p1-camera-projection`, `feat/p4-windows-wgc`).

### Conventional Commits
Use clear prefixes so commit history documents the architectural evolution:
- `docs(spatial-desktop): ...` — Blueprint, architecture, ADR, or task updates.
- `feat(camera): ...` — Camera orbit or projection math additions.
- `feat(renderer): ...` — `wgpu` pipeline, shader, or texture import work.
- `feat(wm): ...` — Spatial window layout, raycasting, or gesture disambiguation.
- `feat(win32): ...` — Windows WGC, Virtual Display, or `SendInput` integration.
- `feat(linux): ...` — Fedora PipeWire, DMA-BUF, or Smithay Wayland integration.
- `perf(lod): ...` — Frame throttling, damage tracking, or VRAM optimizations.

---

## 3. Line Endings & `.gitignore` Hygiene

To prevent CRLF (Windows) vs. LF (Fedora Linux) diff noise across dual-boot sessions:
- Keep `.gitattributes` configured with `* text=auto eol=lf` for all `.rs`, `.wgsl`, `.toml`, and `.md` files.
- Never commit `target/`, `Cargo.lock` (until binary release milestones), OS-specific crash dumps, or machine-local temporary paths.
