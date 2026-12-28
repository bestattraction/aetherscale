# AetherScale Studio

Aplikasi desktop native (**Rust + egui**) untuk **AI Image Upscaling**, **Penghapus Background (Remove Background)**, dan **Konversi / Kompresi Gambar** yang berjalan 100% lokal di perangkat Anda untuk **Windows** dan **Linux**, mendukung semua merek GPU (**NVIDIA, AMD, Intel**) dengan fallback CPU otomatis.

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
  - Installer/rilis tetap ringkas karena model AI dapat diunduh langsung dari dalam aplikasi saat dibutuhkan dan disimpan di folder data lokal pengguna.
- **Persistent Settings:**
  - Menyimpan pilihan model, skala, crop, format output, folder tujuan, serta ukuran/maximize/fullscreen jendela secara otomatis.

---

## Dukungan Platform & GPU

| Sistem Operasi | Engine Upscale | Remove Background & WinkyNet |
|---|---|---|
| **Windows 10/11 (x64)** | Vulkan (`upscayl-bin.exe`) — NVIDIA, AMD, Intel | ONNX Runtime + **DirectML** (otomatis fallback CPU) |
| **Linux (x64)** | Vulkan (`upscayl-bin`) — NVIDIA, AMD, Intel | ONNX Runtime (CPU) |

---

## Struktur Proyek

- `aetherscale_rs/` — Source code Rust (`eframe`/`egui`, `ort`, `image`, PSD & ONNX pipeline).
- `bin/` — Binary `upscayl-bin(.exe)`.
- `models_onnx/` — Model ONNX (`WinkyUpscaler2-Fast_x4_dynamic.onnx`, `WinkyUpscaler2-Detailed_x4_dynamic.onnx`, `BiRefNet-lite.onnx`).
- `models_ncnn/` — Model NCNN (`.bin` / `.param`).
- `.github/workflows/release.yml` — Workflow GitHub Actions untuk build & release otomatis **Windows** dan **Linux**.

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

## Rilis Otomatis (GitHub Actions)

Repository ini sudah dilengkapi workflow [.github/workflows/release.yml](.github/workflows/release.yml). Saat Anda membuat dan push tag versi baru (misalnya `v2.1.0`), GitHub Actions akan otomatis membangun dan melampirkan paket rilis **Windows (`AetherScale_Studio-windows-x64.zip`)** dan **Linux (`AetherScale_Studio-linux-x64.tar.gz`)**.

---

## Kredit & Referensi

- [WinkyUpscaler-2](https://github.com/zyromay/WinkyUpscaler-2) — Model *WinkyNet Fast & Detailed* (Apache-2.0)
- [Winky](https://github.com/zyromay/Winky) — Inspirasi arsitektur & workflow
- [rembg](https://github.com/danielgatis/rembg) / [BiRefNet](https://github.com/ZhengPeng7/BiRefNet) — Model *BiRefNet-lite* ONNX
- [upscayl-ncnn](https://github.com/upscayl/upscayl-ncnn) — Engine NCNN Vulkan
