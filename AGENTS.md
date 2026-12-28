# AGENTS.md — AetherScale Studio

Native Windows image upscaler built with Rust (`eframe` / `egui`) wrapping `upscayl-bin.exe` (NCNN Vulkan).

## Project Structure
- `AetherScale_Studio.exe` — Production executable at workspace root (also targeted by the Windows Start Menu shortcut).
- `aetherscale_rs/` — Rust crate (`Cargo.toml`, `build.rs`, `app_icon.ico`, `src/main.rs`).
- `bin/upscayl-bin.exe` — NCNN Vulkan CLI upscaler engine.
- `models_ncnn/` — Pre-trained `.bin` / `.param` models (`4xNomos8kSC`, `4x_foolhardy_Remacri`, `4x-UltraSharp`, `4x-AnimeSharp`, `4x_NMKD-Siax_200k`).
- `app_icon.png` — Window icon embedded at compile time via `include_bytes!("../../app_icon.png")` in `aetherscale_rs/src/main.rs`.

## Build, Test & Deploy (Windows PowerShell 5.1)
Run commands from `aetherscale_rs/` using `;` (not `&&`):

```powershell
cd aetherscale_rs; cargo test; if ($LASTEXITCODE -eq 0) { cargo build --release }; if ($LASTEXITCODE -eq 0) { Copy-Item "target\release\aetherscale.exe" -Destination "..\AetherScale_Studio.exe" -Force }
```

- Always run `cargo test` before building release.
- Always update `..\AetherScale_Studio.exe` after a release build. If `AetherScale_Studio.exe` is open, ask the user to close it before overwriting.
- Do not delete `app_icon.png`, `bin/`, or `models_ncnn/` — they are required for builds or runtime.

## Conventions & Core Behavior
- **Language**: All UI labels, tooltips, and status messages are in **Indonesian**.
- **Manual Preview**: Never auto-trigger AI preview on image add or model switch; preview only runs when the user clicks the render preview button/badge.
- **Strict Center-Crop**: `compute_crop_box` crops symmetrically from the center (`Asli`, `1:1`, `1:2`, `16:9`, `9:16`, `2:1`). Canvas rendering (`SplitSlider`, `SideBySide`, `SingleOriginal`, `SingleUpscaled`), quick preview, and batch export must stay aligned to the centered crop box without stretching.
- **Persistent Settings & Window State**: `AppSettings` is saved to `%APPDATA%\AetherScale Studio\settings.cfg`. Restore `maximized` / `fullscreen` via `egui::ViewportCommand` after window creation (`startup_frames == 1`) rather than `ViewportBuilder::with_maximized(true)` alongside `with_inner_size`, which breaks maximize state on Windows.
- **Performance Pipeline**: Temp crop/preview inputs use `save_fast_png` (`CompressionType::Fast`, `FilterType::NoFilter`), `upscayl-bin.exe` uses `-t 512 -j 2:4:4` (plus `-r WxH` when target dimensions are set), and batch export pre-crops ahead on a producer thread via `sync_channel(2)`.
