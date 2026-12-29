# AetherScale Studio

[![Language: English](https://img.shields.io/badge/Language-English%20(Default)-2563eb?style=for-the-badge)](#)
[![Bahasa Indonesia](https://img.shields.io/badge/Ganti%20Bahasa-Bahasa%20Indonesia-0d9488?style=for-the-badge)](README.id.md)

A native desktop application (**Rust + egui**) for **AI Image Upscaling**, **Background Removal**, and **Image Conversion / Compression**. Runs **100% locally** on **Windows** and **Linux**, supporting all GPU brands (**NVIDIA, AMD, Intel**) with automatic CPU fallback.

---

## Key Features

- **Multi-Engine AI Upscaling (`2x` / `4x` / `6x` / Custom Resolution):**
  - **WinkyUpscaler-2 (`Fast` & `Detailed`)** via **ONNX Runtime + DirectML** (Windows) / CPU (Linux) — ultra-fast dual-scale architecture, sharp on text, faces, hair, and blurry photos.
  - **5 NCNN Vulkan Models** (`Nomos 8K SC`, `Foolhardy Remacri`, `4x-UltraSharp`, `4x-AnimeSharp`, `NMKD Siax 200k`) via `upscayl-bin` with automatic tile sizing (`-t 0`) for safe operation across all VRAM sizes.
- **Background Removal (`BiRefNet-lite` AI):**
  - Can run **standalone (1x)** or **combined with AI Upscaling**.
  - Live transparent preview with a checkerboard canvas background.
- **Photoshop-Friendly `.psd` Export (Editable Layer Mask):**
  - Alongside `PNG`, `JPG`, and `WEBP`, background-removed results can be exported to **`.psd`** containing the intact original RGB layer plus an **editable User Layer Mask** for direct retouching in Adobe Photoshop.
- **Convert & Compress Mode (`1x`):**
  - Convert formats, adjust compression quality, set print DPI/PPI (`72` / `150` / `300` / custom), and resize without running AI upscaling.
- **Strict Center-Crop & Interactive Preview:**
  - Symmetric center-crop presets (`Original`, `1:1`, `1:2`, `16:9`, `9:16`, `2:1`).
  - **Split Slider**, **Side by Side**, **Original**, and **Upscaled** view modes, with manual **Render Preview AI** before batch export.
- **On-Demand Model Auto-Downloader:**
  - Keeps installers lightweight (~30–40 MB). AI models are downloaded directly from within the app on demand and stored in the user's local data directory (no admin rights required).
- **Persistent Settings & Window State:**
  - Remembers selected model, scale, crop ratio, output format, export directory, and window size/maximize/fullscreen state.

---

## Platform & GPU Support

| OS | Upscale Engine | Background Removal & WinkyNet |
|---|---|---|
| **Windows 10/11 (x64)** | Vulkan (`upscayl-bin.exe`) — NVIDIA, AMD, Intel | ONNX Runtime + **DirectML** (automatic CPU fallback) |
| **Linux (x64)** | Vulkan (`upscayl-bin`) — NVIDIA, AMD, Intel | ONNX Runtime (CPU) |

---

## Installation

Download the latest release from [GitHub Releases](https://github.com/bestattraction/aetherscale/releases):
- **Windows:** `AetherScale_Studio-Setup.exe` (installer) or `AetherScale_Studio-windows-x64.zip` (portable)
- **Linux (Universal):** `AetherScale_Studio-x86_64.AppImage` or `AetherScale_Studio-linux-x64.tar.gz` (portable)
- **Linux (Debian / Ubuntu / Mint):** `aetherscale-studio_<version>_amd64.deb`
- **Linux (Fedora / openSUSE / RHEL):** `aetherscale-studio-<version>-1.x86_64.rpm`
- **Linux (Arch / Manjaro / EndeavourOS):** `aetherscale-studio-<version>-1-x86_64.pkg.tar.zst` (`sudo pacman -U ...`) or [PKGBUILD](installer/arch/PKGBUILD)

---

## Build from Source

### Windows (PowerShell)
```powershell
cd aetherscale_rs
cargo test
cargo build --release
```

### Linux
```bash
sudo apt-get install -y libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgtk-3-dev libvulkan1
cd aetherscale_rs
cargo test
cargo build --release
```

---

## Credits & References

- [WinkyUpscaler-2](https://github.com/zyromay/WinkyUpscaler-2) — *WinkyNet Fast & Detailed* models (Apache-2.0)
- [Winky](https://github.com/zyromay/Winky) — Architecture & workflow inspiration
- [LocalSR](https://github.com/HerRei/local-upscale) — Inspiration & model references (*RealPLKSR NomosWebPhoto*, *4xHFA2k*, *BiRefNet*)
- [4xNomosWebPhoto_RealPLKSR](https://huggingface.co/Phips/4xNomosWebPhoto_RealPLKSR) — Philip Hofmann (*Phhofm*) web photo restoration model
- [rembg](https://github.com/danielgatis/rembg) / [BiRefNet](https://github.com/ZhengPeng7/BiRefNet) — *BiRefNet-lite* & *BiRefNet-general* ONNX models
- [upscayl-ncnn](https://github.com/upscayl/upscayl-ncnn) & [upscayl/custom-models](https://github.com/upscayl/custom-models) — NCNN Vulkan engine & NCNN models (*4xNomos8kSC*, *4xHFA2k*, *Remacri*, *UltraSharp*)
