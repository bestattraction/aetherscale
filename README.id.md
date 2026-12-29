# AetherScale Studio

[![Switch to English](https://img.shields.io/badge/Switch%20Language-English-2563eb?style=for-the-badge)](README.md)
[![Bahasa Indonesia](https://img.shields.io/badge/Bahasa-Indonesia-0d9488?style=for-the-badge)](#)

Aplikasi desktop native (**Rust + egui**) untuk **AI Image Upscaling**, **Penghapus Background (Remove Background)**, dan **Konversi / Kompresi Gambar** yang berjalan **100% lokal** di perangkat Anda untuk **Windows** dan **Linux**, mendukung semua merek GPU (**NVIDIA, AMD, Intel**) dengan fallback CPU otomatis.

---

## Fitur Utama

- **AI Upscaling Multi-Engine (`2x` / `4x` / `6x` / Custom Resolusi):**
  - **WinkyUpscaler-2 (`Fast` & `Detailed`)** via **ONNX Runtime + DirectML** (Windows) / CPU (Linux) — arsitektur *dual-scale* super cepat, tajam untuk teks, wajah, rambut, dan foto buram.
  - **5 Model NCNN Vulkan** (`Nomos 8K SC`, `Foolhardy Remacri`, `4x-UltraSharp`, `4x-AnimeSharp`, `NMKD Siax 200k`) via `upscayl-bin` dengan ukuran *tile* otomatis (`-t 0`) agar aman di semua kapasitas VRAM.
- **Hapus Background (`BiRefNet-lite` AI):**
  - Bisa dijalankan **sendiri (1x)** maupun **digabung dengan Upscale AI**.
  - Preview transparan langsung di kanvas dengan latar *checkerboard*.
- **Ekspor Ramah Photoshop (`.psd` dengan Layer Mask):**
  - Selain `PNG`, `JPG`, dan `WEBP`, hasil *Hapus Background* dapat diekspor ke **`.psd`** berisi gambar RGB asli yang utuh beserta **editable User Layer Mask** untuk retouch langsung di Adobe Photoshop.
- **Mode Konversi & Kompresi (`1x`):**
  - Ubah format, atur kualitas kompresi, atur DPI/PPI (`72` / `150` / `300` / custom), serta *resize* tanpa menjalankan AI upscaler.
- **Strict Center-Crop & Pratinjau Interaktif:**
  - Preset crop simetris dari tengah (`Asli`, `1:1`, `1:2`, `16:9`, `9:16`, `2:1`).
  - Mode tampilan **Split Slider**, **Side by Side**, **Asli**, dan **Upscale**, plus **Render Preview AI** manual sebelum ekspor batch.
- **Auto-Download Model On-Demand:**
  - Installer/rilis tetap ringkas (~30–40 MB). Model AI dapat diunduh langsung dari dalam aplikasi saat dibutuhkan dan disimpan di folder data lokal pengguna (tanpa hak Admin).
- **Persistent Settings & Window State:**
  - Menyimpan pilihan model, skala, crop, format output, folder tujuan, serta ukuran/maximize/fullscreen jendela secara otomatis.

---

## Dukungan Platform & GPU

| Sistem Operasi | Engine Upscale | Remove Background & WinkyNet |
|---|---|---|
| **Windows 10/11 (x64)** | Vulkan (`upscayl-bin.exe`) — NVIDIA, AMD, Intel | ONNX Runtime + **DirectML** (otomatis fallback CPU) |
| **Linux (x64)** | Vulkan (`upscayl-bin`) — NVIDIA, AMD, Intel | ONNX Runtime (CPU) |

---

## Instalasi

Unduh rilis terbaru dari [GitHub Releases](https://github.com/bestattraction/aetherscale/releases):
- **Windows:** `AetherScale_Studio-Setup.exe` (installer) atau `AetherScale_Studio-windows-x64.zip` (portabel)
- **Linux (Universal):** `AetherScale_Studio-x86_64.AppImage` atau `AetherScale_Studio-linux-x64.tar.gz` (portabel)
- **Linux (Debian / Ubuntu / Mint):** `aetherscale-studio_<versi>_amd64.deb`
- **Linux (Fedora / openSUSE / RHEL):** `aetherscale-studio-<versi>-1.x86_64.rpm`
- **Linux (Arch / Manjaro / EndeavourOS):** `aetherscale-studio-<versi>-1-x86_64.pkg.tar.zst` (`sudo pacman -U ...`) atau [PKGBUILD](installer/arch/PKGBUILD)

---

## Build dari Source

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

## Kredit & Referensi

- [WinkyUpscaler-2](https://github.com/zyromay/WinkyUpscaler-2) — Model *WinkyNet Fast & Detailed* (Apache-2.0)
- [Winky](https://github.com/zyromay/Winky) — Inspirasi arsitektur & workflow
- [LocalSR](https://github.com/HerRei/local-upscale) — Inspirasi & referensi model (*RealPLKSR NomosWebPhoto*, *4xHFA2k*, *BiRefNet*)
- [4xNomosWebPhoto_RealPLKSR](https://huggingface.co/Phips/4xNomosWebPhoto_RealPLKSR) — Model restorasi foto web oleh Philip Hofmann (*Phhofm*)
- [rembg](https://github.com/danielgatis/rembg) / [BiRefNet](https://github.com/ZhengPeng7/BiRefNet) — Model *BiRefNet-lite* & *BiRefNet-general* ONNX
- [upscayl-ncnn](https://github.com/upscayl/upscayl-ncnn) & [upscayl/custom-models](https://github.com/upscayl/custom-models) — Engine NCNN Vulkan & model NCNN (*4xNomos8kSC*, *4xHFA2k*, *Remacri*, *UltraSharp*)
