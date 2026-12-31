#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai_onnx;
mod psd;

use eframe::egui;
use egui::{Color32, FontId, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use image::ImageEncoder;
use std::io::{BufRead, BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

fn save_fast_png(img: &image::DynamicImage, path: &Path) -> Result<(), image::ImageError> {
    let file = std::fs::File::create(path)?;
    let writer = BufWriter::new(file);
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        writer,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::NoFilter,
    );
    let rgba = img.to_rgba8();
    encoder.write_image(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
        image::ExtendedColorType::Rgba8,
    )
}

fn save_smart_png(rgba: &image::RgbaImage, out_path: &Path, quality: u8) -> Result<(), String> {
    let w = rgba.width() as usize;
    let h = rgba.height() as usize;
    if w == 0 || h == 0 {
        return Err("Dimensi gambar 0x0 tidak valid untuk PNG".to_string());
    }

    let pixels: Vec<imagequant::RGBA> = rgba
        .pixels()
        .map(|p| imagequant::RGBA::new(p[0], p[1], p[2], p[3]))
        .collect();

    let mut liq = imagequant::new();
    let _ = liq.set_speed(3);
    let max_q = quality.clamp(70, 98);
    let min_q = max_q.saturating_sub(25).max(30);
    let _ = liq.set_quality(min_q, max_q);

    let mut img = liq
        .new_image(pixels.clone(), w, h, 0.0)
        .map_err(|e| format!("Gagal inisialisasi imagequant: {}", e))?;
    let mut res = match liq.quantize(&mut img) {
        Ok(r) => r,
        Err(_) => {
            // If image has extreme gradients that cannot meet min_q in 256 colors, relax min_q to 0
            let _ = liq.set_quality(0, max_q);
            img = liq
                .new_image(pixels, w, h, 0.0)
                .map_err(|e| format!("Gagal inisialisasi imagequant: {}", e))?;
            liq.quantize(&mut img)
                .map_err(|e| format!("Gagal kuantisasi warna PNG: {}", e))?
        }
    };
    let _ = res.set_dithering_level(0.75);
    let (palette, indexed_pixels) = res
        .remapped(&mut img)
        .map_err(|e| format!("Gagal remap palet PNG: {}", e))?;

    let mut plte = Vec::with_capacity(palette.len() * 3);
    let mut trns = Vec::with_capacity(palette.len());
    let mut has_alpha = false;
    for c in &palette {
        plte.push(c.r);
        plte.push(c.g);
        plte.push(c.b);
        trns.push(c.a);
        if c.a < 255 {
            has_alpha = true;
        }
    }

    let file = std::fs::File::create(out_path)
        .map_err(|e| format!("Gagal membuat file PNG: {}", e))?;
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, rgba.width(), rgba.height());
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder.set_palette(plte);
    if has_alpha {
        encoder.set_trns(trns);
    }

    let mut png_writer = encoder
        .write_header()
        .map_err(|e| format!("Gagal menulis header PNG: {}", e))?;
    png_writer
        .write_image_data(&indexed_pixels)
        .map_err(|e| format!("Gagal menulis data PNG: {}", e))?;
    Ok(())
}

fn save_encoded_image(
    img: &image::DynamicImage,
    mask: Option<&image::GrayImage>,
    out_path: &Path,
    ext: &str,
    quality: u8,
    smart_compress: bool,
) -> Result<(), String> {
    match ext {
        "psd" => psd::save_psd_with_mask(&img.to_rgba8(), mask, out_path),
        "jpg" | "jpeg" => {
            let file = std::fs::File::create(out_path)
                .map_err(|e| format!("Gagal membuat file JPG: {}", e))?;
            let writer = BufWriter::new(file);
            let rgb = img.to_rgb8();
            let eff_q = quality.clamp(10, 100);
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(writer, eff_q);
            encoder
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| format!("Gagal menyimpan JPG: {}", e))
        }
        "webp" => img
            .save_with_format(out_path, image::ImageFormat::WebP)
            .map_err(|e| format!("Gagal menyimpan WEBP: {}", e)),
        _ => {
            if smart_compress {
                save_smart_png(&img.to_rgba8(), out_path, quality)
            } else {
                img.save_with_format(out_path, image::ImageFormat::Png)
                    .map_err(|e| format!("Gagal menyimpan PNG: {}", e))
            }
        }
    }
}

fn draw_checkerboard(painter: &egui::Painter, rect: Rect) {
    let cell = 12.0_f32;
    let c1 = Color32::from_rgb(28, 34, 46);
    let c2 = Color32::from_rgb(38, 46, 62);
    painter.rect_filled(rect, 0.0, c1);
    let clipped = painter.with_clip_rect(rect);
    let cols = (rect.width() / cell).ceil() as i32;
    let rows = (rect.height() / cell).ceil() as i32;
    for r in 0..rows {
        for c in 0..cols {
            if (r + c) % 2 == 1 {
                let x = rect.left() + (c as f32) * cell;
                let y = rect.top() + (r as f32) * cell;
                clipped.rect_filled(
                    Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell, cell)),
                    0.0,
                    c2,
                );
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum EngineKind {
    Ncnn,
    Onnx,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum BgModel {
    Lite,
    Full,
}

impl BgModel {
    fn filename(&self) -> &'static str {
        match self {
            BgModel::Lite => "BiRefNet-lite.onnx",
            BgModel::Full => "BiRefNet-general.onnx",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            BgModel::Lite => "Lite (Cepat, 214 MB)",
            BgModel::Full => "Full (Detail, 928 MB)",
        }
    }

    fn fallback_url(&self) -> &'static str {
        match self {
            BgModel::Lite => "https://github.com/danielgatis/rembg/releases/download/v0.0.0/BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx",
            BgModel::Full => "https://github.com/danielgatis/rembg/releases/download/v0.0.0/BiRefNet-general-epoch_244.onnx",
        }
    }

    fn to_config_str(&self) -> &'static str {
        match self {
            BgModel::Lite => "lite",
            BgModel::Full => "full",
        }
    }

    fn from_config_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "full" => BgModel::Full,
            _ => BgModel::Lite,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ProcessMode {
    Upscale,
    ConvertCompress,
}

impl ProcessMode {
    fn to_config_str(&self) -> &'static str {
        match self {
            ProcessMode::Upscale => "upscale",
            ProcessMode::ConvertCompress => "convert",
        }
    }

    fn from_config_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "convert" | "compress" => ProcessMode::ConvertCompress,
            _ => ProcessMode::Upscale,
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
struct ModelInfo {
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    scale: u32,
    badge: &'static str,
    recommended_tag: Option<&'static str>,
    engine: EngineKind,
}

const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "WinkyUpscaler2-Fast_x4_dynamic",
        name: "Winky Fast 2.0",
        desc: "Upscale 4x super cepat (1.6M params) via DirectML ONNX.",
        scale: 4,
        badge: "CEPAT",
        recommended_tag: Some("SUPER CEPAT 23x"),
        engine: EngineKind::Onnx,
    },
    ModelInfo {
        id: "WinkyUpscaler2-Detailed_x4_dynamic",
        name: "Winky Detailed 2.0",
        desc: "Tajam untuk wajah, rambut, teks & foto buram (DirectML).",
        scale: 4,
        badge: "DETAIL",
        recommended_tag: Some("TAJAM & CEPAT"),
        engine: EngineKind::Onnx,
    },
    ModelInfo {
        id: "4xNomosWebPhoto_RealPLKSR",
        name: "RealPLKSR NomosWebPhoto",
        desc: "Terbaik untuk foto web/kamera terkompresi & restorasi detail.",
        scale: 4,
        badge: "WEB",
        recommended_tag: Some("FOTO WEB RUSAK"),
        engine: EngineKind::Onnx,
    },
    ModelInfo {
        id: "4xNomos8kSC",
        name: "Nomos 8K SC",
        desc: "All-rounder alami, tekstur natural & film grain.",
        scale: 4,
        badge: "FOTO",
        recommended_tag: Some("REKOMENDASI UMUM #1"),
        engine: EngineKind::Ncnn,
    },
    ModelInfo {
        id: "4x_foolhardy_Remacri",
        name: "Foolhardy Remacri",
        desc: "Pori kulit manusia & tekstur nyata (No-Wax).",
        scale: 4,
        badge: "POTRET",
        recommended_tag: Some("TERBAIK POTRET/MANUSIA"),
        engine: EngineKind::Ncnn,
    },
    ModelInfo {
        id: "4x-UltraSharp",
        name: "UltraSharp",
        desc: "Kontras & detail ekstra tajam untuk CG & wallpaper.",
        scale: 4,
        badge: "CG/3D",
        recommended_tag: None,
        engine: EngineKind::Ncnn,
    },
    ModelInfo {
        id: "4xHFA2k",
        name: "HFA2k (Anime)",
        desc: "Terbaik untuk anime, ilustrasi, komik & line-art bersih.",
        scale: 4,
        badge: "ANIME",
        recommended_tag: Some("TERBAIK ANIME"),
        engine: EngineKind::Ncnn,
    },
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum ViewMode {
    SplitSlider,
    SideBySide,
    SingleOriginal,
    SingleUpscaled,
}

#[derive(Clone, PartialEq, Debug)]
enum ItemStatus {
    Pending,
    Processing(f32),
    Done(PathBuf, f32),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum CropRatio {
    None,
    R1x1,
    R1x2,
    R16x9,
    R9x16,
    R2x1,
}

impl CropRatio {
    fn label(&self) -> &'static str {
        match self {
            CropRatio::None => "Asli",
            CropRatio::R1x1 => "1:1",
            CropRatio::R1x2 => "1:2",
            CropRatio::R16x9 => "16:9",
            CropRatio::R9x16 => "9:16",
            CropRatio::R2x1 => "2:1",
        }
    }

    fn ratio(&self) -> Option<(f32, f32)> {
        match self {
            CropRatio::None => None,
            CropRatio::R1x1 => Some((1.0, 1.0)),
            CropRatio::R1x2 => Some((1.0, 2.0)),
            CropRatio::R16x9 => Some((16.0, 9.0)),
            CropRatio::R9x16 => Some((9.0, 16.0)),
            CropRatio::R2x1 => Some((2.0, 1.0)),
        }
    }
}

fn compute_crop_box(orig_w: u32, orig_h: u32, ratio: CropRatio) -> (u32, u32, u32, u32) {
    let Some((rw, rh)) = ratio.ratio() else {
        return (0, 0, orig_w, orig_h);
    };

    if orig_w == 0 || orig_h == 0 {
        return (0, 0, 0, 0);
    }

    let rw = rw as f64;
    let rh = rh as f64;
    let target_aspect = rw / rh;
    let orig_aspect = orig_w as f64 / orig_h as f64;

    let (cw, ch) = if orig_aspect > target_aspect {
        // Gambar lebih lebar: pertahankan tinggi penuh, potong lebar seimbang dari tengah
        let ch = orig_h as f64;
        let cw = ((ch * target_aspect).round() as u32).min(orig_w);
        (cw, orig_h)
    } else {
        // Gambar lebih tinggi: pertahankan lebar penuh, potong tinggi seimbang dari tengah
        let cw = orig_w as f64;
        let ch = ((cw / target_aspect).round() as u32).min(orig_h);
        (orig_w, ch)
    };

    let cw = cw.max(1);
    let ch = ch.max(1);
    // Koordinat cx & cy membagi sisa ruang secara simetris kiri-kanan dan atas-bawah (Strict Center Crop)
    let cx = (orig_w.saturating_sub(cw)) / 2;
    let cy = (orig_h.saturating_sub(ch)) / 2;

    (cx, cy, cw, ch)
}

#[derive(Clone, Debug)]
struct ImageItem {
    path: PathBuf,
    name: String,
    orig_w: u32,
    orig_h: u32,
    target_w: u32,
    target_h: u32,
    scale: f32,
    crop_ratio: CropRatio,
    status: ItemStatus,
    selected: bool,
    upscaled_path: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum OutputFormat {
    SameAsInput,
    Png,
    Jpg,
    Webp,
    Psd,
}

impl OutputFormat {
    fn extension_for_path(&self, in_path: &Path) -> &'static str {
        match self {
            OutputFormat::SameAsInput => {
                let raw_ext = in_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_lowercase())
                    .unwrap_or_default();
                match raw_ext.as_str() {
                    "jpg" | "jpeg" => "jpg",
                    "webp" => "webp",
                    "png" => "png",
                    _ => "png",
                }
            }
            OutputFormat::Png => "png",
            OutputFormat::Jpg => "jpg",
            OutputFormat::Webp => "webp",
            OutputFormat::Psd => "psd",
        }
    }

    fn effective_extension(&self, in_path: &Path, needs_alpha: bool) -> &'static str {
        let ext = self.extension_for_path(in_path);
        if needs_alpha && ext == "jpg" {
            "png"
        } else {
            ext
        }
    }

    fn to_config_str(&self) -> &'static str {
        match self {
            OutputFormat::SameAsInput => "same",
            OutputFormat::Png => "png",
            OutputFormat::Jpg => "jpg",
            OutputFormat::Webp => "webp",
            OutputFormat::Psd => "psd",
        }
    }

    fn from_config_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "png" => OutputFormat::Png,
            "jpg" | "jpeg" => OutputFormat::Jpg,
            "webp" => OutputFormat::Webp,
            "psd" => OutputFormat::Psd,
            _ => OutputFormat::SameAsInput,
        }
    }
}

impl CropRatio {
    fn to_config_str(&self) -> &'static str {
        match self {
            CropRatio::None => "none",
            CropRatio::R1x1 => "1:1",
            CropRatio::R1x2 => "1:2",
            CropRatio::R16x9 => "16:9",
            CropRatio::R9x16 => "9:16",
            CropRatio::R2x1 => "2:1",
        }
    }

    fn from_config_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "1:1" => CropRatio::R1x1,
            "1:2" => CropRatio::R1x2,
            "16:9" => CropRatio::R16x9,
            "9:16" => CropRatio::R9x16,
            "2:1" => CropRatio::R2x1,
            _ => CropRatio::None,
        }
    }
}

impl ViewMode {
    fn to_config_str(&self) -> &'static str {
        match self {
            ViewMode::SplitSlider => "split",
            ViewMode::SideBySide => "side_by_side",
            ViewMode::SingleOriginal => "original",
            ViewMode::SingleUpscaled => "upscaled",
        }
    }

    fn from_config_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "side_by_side" => ViewMode::SideBySide,
            "original" => ViewMode::SingleOriginal,
            "upscaled" => ViewMode::SingleUpscaled,
            _ => ViewMode::SplitSlider,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct AppSettings {
    process_mode: ProcessMode,
    remove_bg: bool,
    bg_model: BgModel,
    selected_model_idx: usize,
    selected_scale: f32,
    selected_crop_ratio: CropRatio,
    lock_aspect_ratio: bool,
    dpi: u32,
    output_format: OutputFormat,
    output_quality: u8,
    smart_compress: bool,
    use_custom_output_dir: bool,
    custom_output_dir: Option<PathBuf>,
    view_mode: ViewMode,
    maximized: bool,
    fullscreen: bool,
    win_w: f32,
    win_h: f32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            process_mode: ProcessMode::Upscale,
            remove_bg: false,
            bg_model: BgModel::Lite,
            selected_model_idx: 0,
            selected_scale: 4.0,
            selected_crop_ratio: CropRatio::None,
            lock_aspect_ratio: true,
            dpi: 72,
            output_format: OutputFormat::SameAsInput,
            output_quality: 95,
            smart_compress: false,
            use_custom_output_dir: false,
            custom_output_dir: None,
            view_mode: ViewMode::SplitSlider,
            maximized: false,
            fullscreen: false,
            win_w: 1320.0,
            win_h: 840.0,
        }
    }
}

impl AppSettings {
    fn config_path() -> PathBuf {
        #[cfg(windows)]
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata)
                .join("AetherScale Studio")
                .join("settings.cfg");
        }
        #[cfg(not(windows))]
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg)
                    .join("aetherscale-studio")
                    .join("settings.cfg");
            }
        }
        #[cfg(not(windows))]
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".config")
                .join("aetherscale-studio")
                .join("settings.cfg");
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("aetherscale_settings.cfg")))
            .unwrap_or_else(|| PathBuf::from("aetherscale_settings.cfg"))
    }

    fn to_config_string(&self) -> String {
        let custom_dir = self
            .custom_output_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        format!(
            "process_mode={}\n\
             remove_bg={}\n\
             bg_model={}\n\
             selected_model_idx={}\n\
             selected_scale={:.4}\n\
             selected_crop_ratio={}\n\
             lock_aspect_ratio={}\n\
             dpi={}\n\
             output_format={}\n\
             output_quality={}\n\
             smart_compress={}\n\
             use_custom_output_dir={}\n\
             custom_output_dir={}\n\
             view_mode={}\n\
             maximized={}\n\
             fullscreen={}\n\
             win_w={:.1}\n\
             win_h={:.1}\n",
            self.process_mode.to_config_str(),
            self.remove_bg,
            self.bg_model.to_config_str(),
            self.selected_model_idx,
            self.selected_scale,
            self.selected_crop_ratio.to_config_str(),
            self.lock_aspect_ratio,
            self.dpi,
            self.output_format.to_config_str(),
            self.output_quality,
            self.smart_compress,
            self.use_custom_output_dir,
            custom_dir,
            self.view_mode.to_config_str(),
            self.maximized,
            self.fullscreen,
            self.win_w,
            self.win_h,
        )
    }

    fn from_config_str(content: &str) -> Self {
        let mut s = Self::default();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "process_mode" => s.process_mode = ProcessMode::from_config_str(v),
                "remove_bg" => {
                    if let Ok(b) = v.parse::<bool>() {
                        s.remove_bg = b;
                    }
                }
                "bg_model" => s.bg_model = BgModel::from_config_str(v),
                "selected_model_idx" => {
                    if let Ok(idx) = v.parse::<usize>() {
                        if idx < MODELS.len() {
                            s.selected_model_idx = idx;
                        }
                    }
                }
                "selected_scale" => {
                    if let Ok(sc) = v.parse::<f32>() {
                        if sc.is_finite() {
                            s.selected_scale = sc.clamp(0.1, 16.0);
                        }
                    }
                }
                "selected_crop_ratio" => s.selected_crop_ratio = CropRatio::from_config_str(v),
                "lock_aspect_ratio" => {
                    if let Ok(b) = v.parse::<bool>() {
                        s.lock_aspect_ratio = b;
                    }
                }
                "dpi" => {
                    if let Ok(d) = v.parse::<u32>() {
                        s.dpi = d.clamp(1, 2400);
                    }
                }
                "output_format" => s.output_format = OutputFormat::from_config_str(v),
                "output_quality" => {
                    if let Ok(q) = v.parse::<u8>() {
                        s.output_quality = q.clamp(10, 100);
                    }
                }
                "smart_compress" => {
                    if let Ok(b) = v.parse::<bool>() {
                        s.smart_compress = b;
                    }
                }
                "use_custom_output_dir" => {
                    if let Ok(b) = v.parse::<bool>() {
                        s.use_custom_output_dir = b;
                    }
                }
                "custom_output_dir" => {
                    s.custom_output_dir = if v.is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(v))
                    };
                }
                "view_mode" => s.view_mode = ViewMode::from_config_str(v),
                "maximized" => {
                    if let Ok(b) = v.parse::<bool>() {
                        s.maximized = b;
                    }
                }
                "fullscreen" => {
                    if let Ok(b) = v.parse::<bool>() {
                        s.fullscreen = b;
                    }
                }
                "win_w" => {
                    if let Ok(w) = v.parse::<f32>() {
                        if w.is_finite() {
                            s.win_w = w.clamp(640.0, 7680.0);
                        }
                    }
                }
                "win_h" => {
                    if let Ok(h) = v.parse::<f32>() {
                        if h.is_finite() {
                            s.win_h = h.clamp(480.0, 4320.0);
                        }
                    }
                }
                _ => {}
            }
        }
        s
    }

    fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = std::fs::read_to_string(path) {
            Self::from_config_str(&content)
        } else {
            Self::default()
        }
    }

    fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, self.to_config_string());
    }
}

enum WorkerMessage {
    ItemStarted(usize),
    ItemProgress(usize, f32),
    ItemFinished(usize, PathBuf, f32),
    ItemError(usize, String),
    AllFinished,
    QuickPreviewFinished(PathBuf),
    QuickPreviewError(String),
    ModelDownloadProgress(String, f32),
    ModelDownloadFinished(String),
    ModelDownloadError(String),
    UpdateCheckResult(Result<(String, String), String>),
}

struct CanvasState {
    current_path: Option<PathBuf>,
    tex_before: Option<egui::TextureHandle>,
    tex_after: Option<egui::TextureHandle>,
    tex_thumb: Option<egui::TextureHandle>,
    before_dim: [u32; 2],
    zoom: f32,
    pan: Vec2,
    split_pos: f32,
    is_dragging_split: bool,
    view_mode: ViewMode,
    is_rendering_preview: bool,
    last_canvas_size: Vec2,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            current_path: None,
            tex_before: None,
            tex_after: None,
            tex_thumb: None,
            before_dim: [0, 0],
            zoom: 1.0,
            pan: Vec2::ZERO,
            split_pos: 0.5,
            is_dragging_split: false,
            view_mode: ViewMode::SplitSlider,
            is_rendering_preview: false,
            last_canvas_size: Vec2::new(800.0, 600.0),
        }
    }
}

struct AetherScaleApp {
    queue: Vec<ImageItem>,
    active_index: Option<usize>,
    canvas: CanvasState,

    process_mode: ProcessMode,
    remove_bg: bool,
    bg_model: BgModel,
    selected_model_idx: usize,
    selected_scale: f32,
    selected_crop_ratio: CropRatio,
    custom_w: u32,
    custom_h: u32,
    lock_aspect_ratio: bool,
    dpi: u32,

    output_format: OutputFormat,
    output_quality: u8,
    smart_compress: bool,
    use_custom_output_dir: bool,
    custom_output_dir: Option<PathBuf>,
    bin_path: PathBuf,
    models_dir: PathBuf,
    onnx_models_dir: PathBuf,

    // Export pop-up dialog & suffix state
    show_export_dialog: bool,
    show_about_dialog: bool,
    export_suffix: String,

    // Dynamic resizable bottom drawer state
    prev_queue_len: usize,
    bottom_panel_epoch: usize,

    // Worker state
    is_processing: bool,
    cancel_flag: Arc<AtomicBool>,
    tx: Sender<WorkerMessage>,
    rx: Receiver<WorkerMessage>,
    current_processing_idx: Option<usize>,
    status_msg: String,
    gpu_name: String,
    is_downloading_model: bool,
    download_label: String,
    download_progress: f32,
    is_checking_update: bool,
    update_status: Option<String>,
    update_download_url: Option<String>,
    update_version: Option<String>,

    // Persistent window & settings state
    win_maximized: bool,
    win_fullscreen: bool,
    win_w: f32,
    win_h: f32,
    pending_restore_maximized: bool,
    pending_restore_fullscreen: bool,
    startup_frames: u8,
    last_saved_settings: AppSettings,
}

impl AetherScaleApp {
    fn new(_cc: &eframe::CreationContext<'_>, settings: AppSettings) -> Self {
        // Balanced, crisp typography
        let mut style = (*_cc.egui_ctx.style()).clone();
        style.text_styles = [
            (egui::TextStyle::Heading, FontId::new(16.5, egui::FontFamily::Proportional)),
            (egui::TextStyle::Body, FontId::new(12.5, egui::FontFamily::Proportional)),
            (egui::TextStyle::Monospace, FontId::new(12.0, egui::FontFamily::Monospace)),
            (egui::TextStyle::Button, FontId::new(12.5, egui::FontFamily::Proportional)),
            (egui::TextStyle::Small, FontId::new(10.5, egui::FontFamily::Proportional)),
        ].into();
        style.spacing.item_spacing = Vec2::new(8.0, 5.0);
        style.spacing.button_padding = Vec2::new(8.0, 4.0);

        // Refined Dark Studio Visuals
        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(Color32::from_rgb(241, 245, 249));
        visuals.panel_fill = Color32::from_rgb(18, 22, 31);
        visuals.window_fill = Color32::from_rgb(20, 25, 36);
        visuals.extreme_bg_color = Color32::from_rgb(12, 15, 22);
        visuals.faint_bg_color = Color32::from_rgb(26, 32, 45);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(24, 29, 42);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(226, 232, 240));
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(26, 33, 48);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(241, 245, 249));
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(37, 47, 68);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.active.bg_fill = Color32::from_rgb(37, 99, 235);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.selection.bg_fill = Color32::from_rgb(37, 99, 235);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.window_rounding = Rounding::same(10.0);

        _cc.egui_ctx.set_style(style);
        _cc.egui_ctx.set_visuals(visuals);

        let (bin_path, models_dir, onnx_models_dir) = Self::locate_resources();
        let (tx, rx) = channel();

        let gpu_name = _cc
            .gl
            .as_ref()
            .map(|gl| {
                use eframe::glow::HasContext;
                let raw = unsafe { gl.get_parameter_string(eframe::glow::RENDERER) };
                let cleaned = raw
                    .split('/')
                    .next()
                    .unwrap_or(&raw)
                    .trim()
                    .to_string();
                if cleaned.is_empty() {
                    "Auto GPU".to_string()
                } else {
                    cleaned
                }
            })
            .unwrap_or_else(|| "Auto GPU".to_string());

        let mut canvas = CanvasState::default();
        canvas.view_mode = settings.view_mode;

        let mut app = Self {
            queue: Vec::new(),
            active_index: None,
            canvas,

            process_mode: settings.process_mode,
            remove_bg: settings.remove_bg,
            bg_model: settings.bg_model,
            selected_model_idx: settings.selected_model_idx,
            selected_scale: settings.selected_scale,
            selected_crop_ratio: settings.selected_crop_ratio,
            custom_w: 3840,
            custom_h: 2160,
            lock_aspect_ratio: settings.lock_aspect_ratio,
            dpi: settings.dpi,

            output_format: settings.output_format,
            output_quality: settings.output_quality,
            smart_compress: settings.smart_compress,
            use_custom_output_dir: settings.use_custom_output_dir,
            custom_output_dir: settings.custom_output_dir.clone(),
            bin_path,
            models_dir,
            onnx_models_dir,

            show_export_dialog: false,
            show_about_dialog: false,
            export_suffix: String::new(),

            prev_queue_len: 0,
            bottom_panel_epoch: 0,

            is_processing: false,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
            current_processing_idx: None,
            status_msg: "Siap. Masukkan gambar untuk mulai preview dan upscale.".to_string(),
            gpu_name,
            is_downloading_model: false,
            download_label: String::new(),
            download_progress: 0.0,
            is_checking_update: false,
            update_status: None,
            update_download_url: None,
            update_version: None,

            win_maximized: settings.maximized,
            win_fullscreen: settings.fullscreen,
            win_w: settings.win_w,
            win_h: settings.win_h,
            pending_restore_maximized: settings.maximized,
            pending_restore_fullscreen: settings.fullscreen,
            startup_frames: 0,
            last_saved_settings: settings,
        };
        app.export_suffix = app.default_suffix();
        app
    }

    fn current_settings(&self) -> AppSettings {
        AppSettings {
            process_mode: self.process_mode,
            remove_bg: self.remove_bg,
            bg_model: self.bg_model,
            selected_model_idx: self.selected_model_idx,
            selected_scale: self.selected_scale,
            selected_crop_ratio: self.selected_crop_ratio,
            lock_aspect_ratio: self.lock_aspect_ratio,
            dpi: self.dpi,
            output_format: self.output_format,
            output_quality: self.output_quality,
            smart_compress: self.smart_compress,
            use_custom_output_dir: self.use_custom_output_dir,
            custom_output_dir: self.custom_output_dir.clone(),
            view_mode: self.canvas.view_mode,
            maximized: self.win_maximized,
            fullscreen: self.win_fullscreen,
            win_w: self.win_w,
            win_h: self.win_h,
        }
    }

    fn default_suffix(&self) -> String {
        let mut base = if self.process_mode == ProcessMode::ConvertCompress {
            "_Convert".to_string()
        } else {
            let model_tag = match MODELS.get(self.selected_model_idx) {
                Some(m) => match m.id {
                    "WinkyUpscaler2-Fast_x4_dynamic" => "WinkyFast2".to_string(),
                    "WinkyUpscaler2-Detailed_x4_dynamic" => "WinkyDetailed2".to_string(),
                    "4xNomosWebPhoto_RealPLKSR" => "NomosWebPhoto".to_string(),
                    "4xNomos8kSC" => "Nomos8kSC".to_string(),
                    "4x-UltraSharp" => "UltraSharp".to_string(),
                    "4xHFA2k" => "HFA2k".to_string(),
                    "4x_foolhardy_Remacri" => "Remacri".to_string(),
                    _ => m.name.replace([' ', '-'], ""),
                },
                None => "Model".to_string(),
            };
            let scale_str = if (self.selected_scale.fract()).abs() < 0.01 {
                format!("{:.0}x", self.selected_scale)
            } else {
                format!("{:.1}x", self.selected_scale)
            };
            format!("_{}_{}", model_tag, scale_str)
        };
        if self.remove_bg {
            base.push_str("_NoBG");
        }
        match self.selected_crop_ratio {
            CropRatio::None => base,
            r => format!("{}_{}", base, r.label().replace(':', "x")),
        }
    }

    fn user_data_dir() -> PathBuf {
        #[cfg(windows)]
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("AetherScale Studio");
        }
        #[cfg(not(windows))]
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("aetherscale-studio");
            }
        }
        #[cfg(not(windows))]
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local").join("share").join("aetherscale-studio");
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn locate_resources() -> (PathBuf, PathBuf, PathBuf) {
        #[cfg(windows)]
        let bin_name = "upscayl-bin.exe";
        #[cfg(not(windows))]
        let bin_name = "upscayl-bin";

        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let data_dir = Self::user_data_dir();

        let mut candidate_bins = vec![
            PathBuf::from("bin").join(bin_name),
            PathBuf::from("../bin").join(bin_name),
        ];
        if let Some(d) = &exe_dir {
            candidate_bins.push(d.join("bin").join(bin_name));
            candidate_bins.push(d.join("../bin").join(bin_name));
            candidate_bins.push(d.join(bin_name));
        }

        let bin_path = candidate_bins
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("bin").join(bin_name));

        let mut candidate_models = vec![
            PathBuf::from("models_ncnn"),
            PathBuf::from("../models_ncnn"),
            data_dir.join("models_ncnn"),
        ];
        if let Some(d) = &exe_dir {
            candidate_models.push(d.join("models_ncnn"));
            candidate_models.push(d.join("../models_ncnn"));
        }

        let models_dir = candidate_models
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| data_dir.join("models_ncnn"));

        let mut candidate_onnx = vec![
            PathBuf::from("models_onnx"),
            PathBuf::from("../models_onnx"),
            data_dir.join("models_onnx"),
        ];
        if let Some(d) = &exe_dir {
            candidate_onnx.push(d.join("models_onnx"));
            candidate_onnx.push(d.join("../models_onnx"));
        }

        let onnx_models_dir = candidate_onnx
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| data_dir.join("models_onnx"));

        (bin_path, models_dir, onnx_models_dir)
    }

    fn is_model_available(&self, model: &ModelInfo) -> bool {
        match model.engine {
            EngineKind::Onnx => self.onnx_models_dir.join(format!("{}.onnx", model.id)).is_file(),
            EngineKind::Ncnn => {
                self.models_dir.join(format!("{}.bin", model.id)).is_file()
                    && self.models_dir.join(format!("{}.param", model.id)).is_file()
            }
        }
    }

    fn is_bg_model_available(&self) -> bool {
        self.onnx_models_dir.join(self.bg_model.filename()).is_file()
    }

    fn writable_models_dir(preferred: &Path, sub: &str) -> PathBuf {
        let test_ok = std::fs::create_dir_all(preferred).is_ok()
            && std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .open(preferred.join(".write_test"))
                .map(|_| {
                    let _ = std::fs::remove_file(preferred.join(".write_test"));
                    true
                })
                .unwrap_or(false);
        if test_ok {
            preferred.to_path_buf()
        } else {
            let fallback = Self::user_data_dir().join(sub);
            let _ = std::fs::create_dir_all(&fallback);
            fallback
        }
    }

    fn trigger_model_download(&mut self, label: String, files: Vec<(PathBuf, String, String)>) {
        if self.is_downloading_model || files.is_empty() {
            return;
        }
        self.is_downloading_model = true;
        self.download_label = label.clone();
        self.download_progress = 0.0;
        self.status_msg = format!("Mengunduh {}...", label);
        let tx = self.tx.clone();

        thread::spawn(move || {
            use std::io::{Read, Write};

            let total_files = files.len().max(1) as f32;
            for (f_idx, (dest_path, primary_url, fallback_url)) in files.into_iter().enumerate() {
                if let Some(parent) = dest_path.parent() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        let _ = tx.send(WorkerMessage::ModelDownloadError(format!("Gagal membuat folder: {}", e)));
                        return;
                    }
                }
                let tmp_path = dest_path.with_extension("part");
                let resp = match ureq::get(&primary_url).call() {
                    Ok(r) => r,
                    Err(_) => match ureq::get(&fallback_url).call() {
                        Ok(r2) => r2,
                        Err(e) => {
                            let _ = tx.send(WorkerMessage::ModelDownloadError(format!("Gagal mengunduh {}: {}", label, e)));
                            return;
                        }
                    },
                };
                let content_len = resp
                    .headers()
                    .get("content-length")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);

                let mut reader = resp.into_body().into_reader();
                let mut file = match std::fs::File::create(&tmp_path) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = tx.send(WorkerMessage::ModelDownloadError(format!("Gagal menulis file: {}", e)));
                        return;
                    }
                };

                let mut buf = [0u8; 65536];
                let mut downloaded: u64 = 0;
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if let Err(e) = file.write_all(&buf[..n]) {
                                let _ = std::fs::remove_file(&tmp_path);
                                let _ = tx.send(WorkerMessage::ModelDownloadError(format!("Gagal menyimpan file: {}", e)));
                                return;
                            }
                            downloaded += n as u64;
                            let file_pct = if content_len > 0 {
                                (downloaded as f32 / content_len as f32).clamp(0.0, 1.0)
                            } else {
                                0.5
                            };
                            let overall = ((f_idx as f32 + file_pct) / total_files) * 100.0;
                            let _ = tx.send(WorkerMessage::ModelDownloadProgress(label.clone(), overall));
                        }
                        Err(e) => {
                            let _ = std::fs::remove_file(&tmp_path);
                            let _ = tx.send(WorkerMessage::ModelDownloadError(format!("Koneksi terputus: {}", e)));
                            return;
                        }
                    }
                }
                drop(file);
                if let Err(e) = std::fs::rename(&tmp_path, &dest_path) {
                    let _ = std::fs::remove_file(&tmp_path);
                    let _ = tx.send(WorkerMessage::ModelDownloadError(format!("Gagal memindahkan file: {}", e)));
                    return;
                }
            }

            let _ = tx.send(WorkerMessage::ModelDownloadFinished(label));
        });
    }

    fn trigger_update_check(&mut self) {
        if self.is_checking_update {
            return;
        }
        self.is_checking_update = true;
        self.update_status = Some("Menghubungi GitHub Releases...".to_string());
        let tx = self.tx.clone();

        thread::spawn(move || {
            let resp = match ureq::get("https://api.github.com/repos/bestattraction/aetherscale/releases/latest")
                .header("User-Agent", "AetherScale-Studio")
                .call()
            {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(WorkerMessage::UpdateCheckResult(Err(format!("{}", e))));
                    return;
                }
            };
            let body = match resp.into_body().read_to_string() {
                Ok(s) => s,
                Err(e) => {
                    let _ = tx.send(WorkerMessage::UpdateCheckResult(Err(format!("{}", e))));
                    return;
                }
            };

            let extract_str = |key: &str| -> Option<String> {
                let pat = format!("\"{}\":\"", key);
                let start = body.find(&pat)? + pat.len();
                let end = body[start..].find('"')? + start;
                Some(body[start..end].to_string())
            };

            let tag = match extract_str("tag_name") {
                Some(t) => t,
                None => {
                    let _ = tx.send(WorkerMessage::UpdateCheckResult(Err("Tag rilis tidak ditemukan".to_string())));
                    return;
                }
            };

            let mut urls = Vec::new();
            let mut search_from = 0;
            let url_pat = "\"browser_download_url\":\"";
            while let Some(pos) = body[search_from..].find(url_pat) {
                let s = search_from + pos + url_pat.len();
                if let Some(e) = body[s..].find('"') {
                    urls.push(body[s..s + e].to_string());
                    search_from = s + e + 1;
                } else {
                    break;
                }
            }

            let preferred_url = if cfg!(windows) {
                urls.iter()
                    .find(|u| u.ends_with("Setup.exe"))
                    .or_else(|| urls.iter().find(|u| u.contains("windows") && u.ends_with(".zip")))
                    .cloned()
            } else {
                let os_rel = std::fs::read_to_string("/etc/os-release").unwrap_or_default().to_lowercase();
                if os_rel.contains("arch") || os_rel.contains("manjaro") || os_rel.contains("endeavouros") {
                    urls.iter().find(|u| u.ends_with(".pkg.tar.zst"))
                } else if os_rel.contains("debian") || os_rel.contains("ubuntu") || os_rel.contains("mint") || os_rel.contains("pop") {
                    urls.iter().find(|u| u.ends_with(".deb"))
                } else if os_rel.contains("fedora") || os_rel.contains("opensuse") || os_rel.contains("rhel") {
                    urls.iter().find(|u| u.ends_with(".rpm"))
                } else {
                    None
                }
                .or_else(|| urls.iter().find(|u| u.ends_with(".AppImage")))
                .or_else(|| urls.iter().find(|u| u.ends_with(".tar.gz")))
                .cloned()
            };

            let final_url = preferred_url.unwrap_or_else(|| {
                format!("https://github.com/bestattraction/aetherscale/releases/tag/{}", tag)
            });

            let _ = tx.send(WorkerMessage::UpdateCheckResult(Ok((tag, final_url))));
        });
    }

    fn add_file(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.queue.iter().any(|item| item.path == path) {
            return;
        }

        let (orig_w, orig_h) = match image::image_dimensions(&path) {
            Ok((w, h)) => (w, h),
            Err(_) => (0, 0),
        };

        let crop = self.selected_crop_ratio;
        let (_, _, cw, ch) = compute_crop_box(orig_w, orig_h, crop);
        let target_w = (cw as f32 * self.selected_scale).round() as u32;
        let target_h = (ch as f32 * self.selected_scale).round() as u32;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();

        self.queue.push(ImageItem {
            path: path.clone(),
            name,
            orig_w,
            orig_h,
            target_w,
            target_h,
            scale: self.selected_scale,
            crop_ratio: crop,
            status: ItemStatus::Pending,
            selected: true,
            upscaled_path: None,
        });

        if self.active_index.is_none() {
            self.set_active_image(self.queue.len() - 1, ctx);
        }
    }

    fn set_active_image(&mut self, idx: usize, ctx: &egui::Context) {
        if idx >= self.queue.len() {
            return;
        }
        self.active_index = Some(idx);
        self.selected_crop_ratio = self.queue[idx].crop_ratio;
        self.selected_scale = self.queue[idx].scale;
        self.custom_w = self.queue[idx].target_w;
        self.custom_h = self.queue[idx].target_h;
        let path = self.queue[idx].path.clone();

        self.canvas.current_path = Some(path.clone());
        self.canvas.pan = Vec2::ZERO;
        self.canvas.zoom = 1.0;
        self.canvas.tex_after = None;

        // Load original texture
        if let Ok(img) = image::open(&path) {
            let (w, h) = (img.width(), img.height());
            self.canvas.before_dim = [w, h];

            let max_dim = 2560;
            let display_img = if w > max_dim || h > max_dim {
                img.thumbnail(max_dim, max_dim).to_rgba8()
            } else {
                img.to_rgba8()
            };
            let (dw, dh) = display_img.dimensions();
            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                [dw as usize, dh as usize],
                display_img.as_raw(),
            );
            self.canvas.tex_before = Some(ctx.load_texture(
                format!("before_{}", path.to_string_lossy()),
                color_img,
                egui::TextureOptions::LINEAR,
            ));

            let thumb_img = img.thumbnail(360, 240).to_rgba8();
            let (tw, th) = thumb_img.dimensions();
            let thumb_color = egui::ColorImage::from_rgba_unmultiplied(
                [tw as usize, th as usize],
                thumb_img.as_raw(),
            );
            let time_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            self.canvas.tex_thumb = Some(ctx.load_texture(
                format!("thumb_{}_{}", path.to_string_lossy(), time_ms),
                thumb_color,
                egui::TextureOptions::LINEAR,
            ));
        }

        let up_path_opt = self.queue[idx].upscaled_path.clone();
        if let Some(up_path) = up_path_opt {
            if up_path.exists() {
                self.load_after_texture(&up_path, ctx);
            }
        }
    }

    fn load_after_texture(&mut self, up_path: &Path, ctx: &egui::Context) {
        if let Ok(img) = image::open(up_path) {
            let max_dim = 2560;
            let display_img = if img.width() > max_dim || img.height() > max_dim {
                img.thumbnail(max_dim, max_dim).to_rgba8()
            } else {
                img.to_rgba8()
            };
            let (dw, dh) = display_img.dimensions();
            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                [dw as usize, dh as usize],
                display_img.as_raw(),
            );
            let time_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            self.canvas.tex_after = Some(ctx.load_texture(
                format!("after_{}_{}", up_path.to_string_lossy(), time_ms),
                color_img,
                egui::TextureOptions::LINEAR,
            ));
        }
    }

    fn update_all_targets(&mut self) {
        for item in &mut self.queue {
            item.scale = self.selected_scale;
            item.crop_ratio = self.selected_crop_ratio;
            let (_, _, cw, ch) = compute_crop_box(item.orig_w, item.orig_h, item.crop_ratio);
            item.target_w = (cw as f32 * self.selected_scale).round() as u32;
            item.target_h = (ch as f32 * self.selected_scale).round() as u32;
        }
        if let Some(idx) = self.active_index {
            self.custom_w = self.queue[idx].target_w;
            self.custom_h = self.queue[idx].target_h;
        }
        self.export_suffix = self.default_suffix();
    }

    fn on_custom_width_changed(&mut self, new_w: u32) {
        self.custom_w = new_w.max(64);
        if let Some(idx) = self.active_index {
            let item = &mut self.queue[idx];
            let (_, _, cw, ch) = compute_crop_box(item.orig_w, item.orig_h, item.crop_ratio);
            if self.lock_aspect_ratio && cw > 0 {
                self.custom_h = (self.custom_w as f32 * (ch as f32 / cw as f32)).round() as u32;
            }
            if cw > 0 {
                self.selected_scale = (self.custom_w as f32 / cw as f32).max(0.1);
            }
            item.target_w = self.custom_w;
            item.target_h = self.custom_h;
            item.scale = self.selected_scale;
        }
        self.export_suffix = self.default_suffix();
    }

    fn on_custom_height_changed(&mut self, new_h: u32) {
        self.custom_h = new_h.max(64);
        if let Some(idx) = self.active_index {
            let item = &mut self.queue[idx];
            let (_, _, cw, ch) = compute_crop_box(item.orig_w, item.orig_h, item.crop_ratio);
            if self.lock_aspect_ratio && ch > 0 {
                self.custom_w = (self.custom_h as f32 * (cw as f32 / ch as f32)).round() as u32;
            }
            if ch > 0 {
                self.selected_scale = (self.custom_h as f32 / ch as f32).max(0.1);
            }
            item.target_w = self.custom_w;
            item.target_h = self.custom_h;
            item.scale = self.selected_scale;
        }
        self.export_suffix = self.default_suffix();
    }

    fn trigger_quick_preview(&mut self) {
        let active_idx = match self.active_index {
            Some(i) => i,
            None => return,
        };

        if self.canvas.is_rendering_preview {
            return;
        }

        let in_path = self.queue[active_idx].path.clone();
        let crop_ratio = self.queue[active_idx].crop_ratio;
        let bin_path = self.bin_path.clone();
        let models_dir = self.models_dir.clone();
        let onnx_models_dir = self.onnx_models_dir.clone();
        let model = &MODELS[self.selected_model_idx];
        let model_id = model.id.to_string();
        let model_engine = model.engine;
        let process_mode = self.process_mode;
        let remove_bg = self.remove_bg;
        let bg_model_file = self.bg_model.filename().to_string();
        let scale = self.selected_scale;
        let tx = self.tx.clone();

        self.canvas.is_rendering_preview = true;
        self.status_msg = if remove_bg && process_mode == ProcessMode::ConvertCompress {
            "Sedang menghapus background (BiRefNet-lite)...".to_string()
        } else {
            "Sedang merender pratinjau AI nyata...".to_string()
        };

        thread::spawn(move || {
            let temp_dir = std::env::temp_dir();
            let preview_in = temp_dir.join("aether_preview_in.png");
            let preview_out = temp_dir.join("aether_preview_out.png");
            let _ = std::fs::remove_file(&preview_out);

            let preview_src = match image::open(&in_path) {
                Ok(mut img) => {
                    let (cx, cy, cw, ch) = compute_crop_box(img.width(), img.height(), crop_ratio);
                    if cw < img.width() || ch < img.height() {
                        img = img.crop_imm(cx, cy, cw, ch);
                    }
                    let (w, h) = (img.width(), img.height());
                    let max_dim = 1024u32;
                    if w > max_dim || h > max_dim {
                        img.thumbnail(max_dim, max_dim)
                    } else {
                        img
                    }
                }
                Err(_) => {
                    let _ = tx.send(WorkerMessage::QuickPreviewError("Gagal membaca file gambar".to_string()));
                    return;
                }
            };

            let mut result_img = if process_mode == ProcessMode::Upscale {
                match model_engine {
                    EngineKind::Onnx => {
                        let onnx_path = onnx_models_dir.join(format!("{}.onnx", model_id));
                        match ai_onnx::upscale_winky_onnx(&onnx_path, &preview_src, |_| {}) {
                            Ok(up) => up,
                            Err(e) => {
                                let _ = tx.send(WorkerMessage::QuickPreviewError(e));
                                return;
                            }
                        }
                    }
                    EngineKind::Ncnn => {
                        if save_fast_png(&preview_src, &preview_in).is_err() {
                            let _ = tx.send(WorkerMessage::QuickPreviewError("Gagal menyimpan preview temp".to_string()));
                            return;
                        }
                        let mut cmd = Command::new(&bin_path);
                        cmd.arg("-i")
                            .arg(&preview_in)
                            .arg("-o")
                            .arg(&preview_out)
                            .arg("-m")
                            .arg(&models_dir)
                            .arg("-n")
                            .arg(&model_id)
                            .arg("-s")
                            .arg(format!("{:.0}", scale.max(1.0).min(4.0)))
                            .arg("-t")
                            .arg("0")
                            .arg("-j")
                            .arg("2:4:4")
                            .arg("-f")
                            .arg("png")
                            .arg("-v")
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped());

                        #[cfg(windows)]
                        {
                            use std::os::windows::process::CommandExt;
                            const CREATE_NO_WINDOW: u32 = 0x08000000;
                            cmd.creation_flags(CREATE_NO_WINDOW);
                        }

                        match cmd.status() {
                            Ok(s) if s.success() && preview_out.exists() => match image::open(&preview_out) {
                                Ok(im) => im,
                                Err(_) => {
                                    let _ = tx.send(WorkerMessage::QuickPreviewError("Gagal membaca hasil preview".to_string()));
                                    return;
                                }
                            },
                            _ => {
                                let _ = tx.send(WorkerMessage::QuickPreviewError("Gagal merender preview AI".to_string()));
                                return;
                            }
                        }
                    }
                }
            } else {
                preview_src
            };

            if remove_bg {
                let birefnet_path = onnx_models_dir.join(&bg_model_file);
                match ai_onnx::remove_background_onnx(&birefnet_path, &result_img) {
                    Ok((cutout, _mask)) => {
                        result_img = image::DynamicImage::ImageRgba8(cutout);
                    }
                    Err(e) => {
                        let _ = tx.send(WorkerMessage::QuickPreviewError(e));
                        return;
                    }
                }
            }

            if save_fast_png(&result_img, &preview_out).is_ok() {
                let _ = tx.send(WorkerMessage::QuickPreviewFinished(preview_out));
            } else {
                let _ = tx.send(WorkerMessage::QuickPreviewError("Gagal menyimpan hasil preview".to_string()));
            }
        });
    }

    fn start_processing(&mut self) {
        if self.is_processing || self.queue.is_empty() {
            return;
        }

        let selected_indices: Vec<usize> = self
            .queue
            .iter()
            .enumerate()
            .filter(|(_, item)| item.selected)
            .map(|(i, _)| i)
            .collect();

        if selected_indices.is_empty() {
            self.status_msg = "Pilih minimal satu gambar untuk diekspor!".to_string();
            return;
        }

        let model = &MODELS[self.selected_model_idx];
        let model_id = model.id.to_string();
        let model_engine = model.engine;
        let process_mode = self.process_mode;
        let remove_bg = self.remove_bg;
        let bg_model_file = self.bg_model.filename().to_string();

        if process_mode == ProcessMode::Upscale && model_engine == EngineKind::Ncnn && !self.bin_path.exists() {
            self.status_msg = format!("Engine NCNN tidak ditemukan di: {:?}", self.bin_path);
            return;
        }

        self.is_processing = true;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_flag = Arc::clone(&self.cancel_flag);
        let tx = self.tx.clone();

        for &idx in &selected_indices {
            self.queue[idx].status = ItemStatus::Pending;
        }

        let items_data: Vec<(usize, PathBuf, f32, u32, u32, CropRatio)> = selected_indices
            .iter()
            .map(|&i| {
                let it = &self.queue[i];
                (i, it.path.clone(), it.scale, it.target_w, it.target_h, it.crop_ratio)
            })
            .collect();

        let bin_path = self.bin_path.clone();
        let models_dir = self.models_dir.clone();
        let onnx_models_dir = self.onnx_models_dir.clone();
        let format = self.output_format;
        let quality = self.output_quality;
        let smart_compress = self.smart_compress;
        let dpi = self.dpi;
        let custom_out_dir = if self.use_custom_output_dir {
            self.custom_output_dir.clone()
        } else {
            None
        };
        let suffix = self.export_suffix.trim().to_string();

        thread::spawn(move || {
            let (prep_tx, prep_rx) = sync_channel::<(usize, PathBuf, Option<image::DynamicImage>, PathBuf, Option<PathBuf>, f32, u32, u32)>(2);
            let prep_cancel = Arc::clone(&cancel_flag);
            let need_temp_png = process_mode == ProcessMode::Upscale && model_engine == EngineKind::Ncnn;

            // Producer thread: pre-crop upcoming images while GPU works
            thread::spawn(move || {
                for (idx, in_path, scale, target_w, target_h, crop_ratio) in items_data {
                    if prep_cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut cropped_opt: Option<image::DynamicImage> = None;
                    let mut actual_in_path = in_path.clone();
                    let mut temp_crop_file: Option<PathBuf> = None;

                    if crop_ratio != CropRatio::None {
                        if let Ok(img) = image::open(&in_path) {
                            let (cx, cy, cw, ch) = compute_crop_box(img.width(), img.height(), crop_ratio);
                            let cropped = if cw < img.width() || ch < img.height() {
                                img.crop_imm(cx, cy, cw, ch)
                            } else {
                                img
                            };
                            if need_temp_png {
                                let time_ms = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0);
                                let tmp_crop_path = std::env::temp_dir().join(format!("aether_crop_{}_{}.png", idx, time_ms));
                                if save_fast_png(&cropped, &tmp_crop_path).is_ok() {
                                    actual_in_path = tmp_crop_path.clone();
                                    temp_crop_file = Some(tmp_crop_path);
                                }
                            } else {
                                cropped_opt = Some(cropped);
                            }
                        }
                    }

                    if prep_tx.send((idx, in_path, cropped_opt, actual_in_path, temp_crop_file, scale, target_w, target_h)).is_err() {
                        break;
                    }
                }
            });

            for (idx, in_path, cropped_opt, actual_in_path, temp_crop_file, scale, target_w, target_h) in prep_rx {
                if cancel_flag.load(Ordering::Relaxed) {
                    if let Some(tmp) = &temp_crop_file {
                        let _ = std::fs::remove_file(tmp);
                    }
                    break;
                }

                let _ = tx.send(WorkerMessage::ItemStarted(idx));
                let start_time = Instant::now();

                let out_dir = match &custom_out_dir {
                    Some(d) => d.clone(),
                    None => in_path.parent().unwrap_or(Path::new(".")).to_path_buf(),
                };

                let file_stem = in_path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();

                let mut final_suffix = suffix.clone();
                if !final_suffix.is_empty() && !final_suffix.starts_with('_') && !final_suffix.starts_with('-') {
                    final_suffix = format!("_{}", final_suffix);
                }

                let out_ext = format.effective_extension(&in_path, remove_bg);
                let out_filename = format!("{}{}.{}", file_stem, final_suffix, out_ext);
                let out_path = out_dir.join(out_filename);

                let produced_img: Result<image::DynamicImage, String> = if process_mode == ProcessMode::ConvertCompress {
                    match cropped_opt {
                        Some(im) => Ok(im),
                        None => image::open(&actual_in_path).map_err(|e| format!("Gagal membuka gambar: {}", e)),
                    }
                } else if model_engine == EngineKind::Onnx {
                    let src_img = match cropped_opt {
                        Some(im) => Ok(im),
                        None => image::open(&actual_in_path).map_err(|e| format!("Gagal membuka gambar: {}", e)),
                    };
                    match src_img {
                        Ok(im) => {
                            let onnx_path = onnx_models_dir.join(format!("{}.onnx", model_id));
                            ai_onnx::upscale_winky_onnx(&onnx_path, &im, |pct| {
                                let _ = tx.send(WorkerMessage::ItemProgress(idx, pct));
                            })
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    // NCNN Vulkan CLI
                    let needs_post_process = remove_bg || out_ext == "psd" || (smart_compress && out_ext == "png");
                    let ncnn_out_ext = if needs_post_process { "png" } else { out_ext };
                    let ncnn_out_path = if needs_post_process {
                        std::env::temp_dir().join(format!("aether_ncnn_{}.png", idx))
                    } else {
                        out_path.clone()
                    };

                    let mut cmd = Command::new(&bin_path);
                    cmd.arg("-i")
                        .arg(&actual_in_path)
                        .arg("-o")
                        .arg(&ncnn_out_path)
                        .arg("-m")
                        .arg(&models_dir)
                        .arg("-n")
                        .arg(&model_id)
                        .arg("-s")
                        .arg(format!("{:.0}", scale.max(1.0).min(4.0)))
                        .arg("-t")
                        .arg("0")
                        .arg("-j")
                        .arg("2:4:4")
                        .arg("-f")
                        .arg(ncnn_out_ext)
                        .arg("-c")
                        .arg(format!("{}", (100 - quality.min(100))))
                        .arg("-v");

                    if target_w > 0 && target_h > 0 {
                        cmd.arg("-r").arg(format!("{}x{}", target_w, target_h));
                    }

                    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        const CREATE_NO_WINDOW: u32 = 0x08000000;
                        cmd.creation_flags(CREATE_NO_WINDOW);
                    }

                    match cmd.spawn() {
                        Ok(mut child) => {
                            if let Some(stdout) = child.stdout.take() {
                                let reader = BufReader::new(stdout);
                                for line in reader.lines().map_while(Result::ok) {
                                    if cancel_flag.load(Ordering::Relaxed) {
                                        let _ = child.kill();
                                        break;
                                    }
                                    if let Some(pct) = parse_percentage(&line) {
                                        let _ = tx.send(WorkerMessage::ItemProgress(idx, pct));
                                    }
                                }
                            }
                            let status = child.wait();
                            if cancel_flag.load(Ordering::Relaxed) {
                                Err("Dibatalkan oleh pengguna".to_string())
                            } else {
                                match status {
                                    Ok(s) if s.success() && ncnn_out_path.exists() => {
                                        if needs_post_process {
                                            let loaded = image::open(&ncnn_out_path)
                                                .map_err(|e| format!("Gagal membaca output NCNN: {}", e));
                                            let _ = std::fs::remove_file(&ncnn_out_path);
                                            loaded
                                        } else {
                                            // Already saved directly to out_path; check resize if needed
                                            if target_w > 0 && target_h > 0 {
                                                let needs_resize = match image::image_dimensions(&out_path) {
                                                    Ok((w, h)) => w != target_w || h != target_h,
                                                    Err(_) => false,
                                                };
                                                if needs_resize {
                                                    if let Ok(img) = image::open(&out_path) {
                                                        let resized = img.resize_to_fill(
                                                            target_w,
                                                            target_h,
                                                            image::imageops::FilterType::Lanczos3,
                                                        );
                                                        let _ = save_encoded_image(&resized, None, &out_path, out_ext, quality, smart_compress);
                                                    }
                                                }
                                            }
                                            set_image_dpi(&out_path, dpi);
                                            if let Some(tmp) = &temp_crop_file {
                                                let _ = std::fs::remove_file(tmp);
                                            }
                                            let elapsed = start_time.elapsed().as_secs_f32();
                                            let _ = tx.send(WorkerMessage::ItemFinished(idx, out_path, elapsed));
                                            continue;
                                        }
                                    }
                                    Ok(s) => Err(format!("Engine error code: {:?}", s.code())),
                                    Err(e) => Err(format!("Gagal menjalankan engine: {}", e)),
                                }
                            }
                        }
                        Err(e) => Err(format!("Gagal memulai proses: {}", e)),
                    }
                };

                if let Some(tmp) = &temp_crop_file {
                    let _ = std::fs::remove_file(tmp);
                }

                if cancel_flag.load(Ordering::Relaxed) {
                    let _ = tx.send(WorkerMessage::ItemError(idx, "Dibatalkan oleh pengguna".to_string()));
                    break;
                }

                match produced_img {
                    Ok(mut final_img) => {
                        if target_w > 0 && target_h > 0 && (final_img.width() != target_w || final_img.height() != target_h) {
                            final_img = final_img.resize_to_fill(
                                target_w,
                                target_h,
                                image::imageops::FilterType::Lanczos3,
                            );
                        }

                        let mut mask_opt: Option<image::GrayImage> = None;
                        if remove_bg {
                            let birefnet_path = onnx_models_dir.join(&bg_model_file);
                            match ai_onnx::remove_background_onnx(&birefnet_path, &final_img) {
                                Ok((cutout, mask)) => {
                                    // For PSD, keep original RGB intact and attach mask as editable Layer Mask!
                                    if out_ext != "psd" {
                                        final_img = image::DynamicImage::ImageRgba8(cutout);
                                    }
                                    mask_opt = Some(mask);
                                }
                                Err(e) => {
                                    let _ = tx.send(WorkerMessage::ItemError(idx, e));
                                    continue;
                                }
                            }
                        }

                        match save_encoded_image(&final_img, mask_opt.as_ref(), &out_path, out_ext, quality, smart_compress) {
                            Ok(()) => {
                                set_image_dpi(&out_path, dpi);
                                let elapsed = start_time.elapsed().as_secs_f32();
                                let _ = tx.send(WorkerMessage::ItemFinished(idx, out_path, elapsed));
                            }
                            Err(e) => {
                                let _ = tx.send(WorkerMessage::ItemError(idx, e));
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(WorkerMessage::ItemError(idx, e));
                    }
                }
            }

            let _ = tx.send(WorkerMessage::AllFinished);
        });
    }

    fn cancel_processing(&mut self) {
        if self.is_processing {
            self.cancel_flag.store(true, Ordering::Relaxed);
            self.status_msg = "Membatalkan proses upscale...".to_string();
        }
    }

    fn handle_worker_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMessage::ItemStarted(idx) => {
                    self.current_processing_idx = Some(idx);
                    self.queue[idx].status = ItemStatus::Processing(0.0);
                    self.status_msg = format!("Memproses: {}", self.queue[idx].name);
                }
                WorkerMessage::ItemProgress(idx, pct) => {
                    self.queue[idx].status = ItemStatus::Processing(pct);
                }
                WorkerMessage::ItemFinished(idx, out_path, elapsed) => {
                    self.queue[idx].status = ItemStatus::Done(out_path.clone(), elapsed);
                    self.queue[idx].upscaled_path = Some(out_path.clone());
                    self.status_msg = format!(
                        "Selesai: {} ({:.1}s)",
                        self.queue[idx].name, elapsed
                    );
                    if self.active_index == Some(idx) {
                        self.load_after_texture(&out_path, ctx);
                    }
                }
                WorkerMessage::ItemError(idx, err) => {
                    self.queue[idx].status = ItemStatus::Failed(err.clone());
                    self.status_msg = format!("Error di {}: {}", self.queue[idx].name, err);
                }
                WorkerMessage::AllFinished => {
                    self.is_processing = false;
                    self.current_processing_idx = None;
                    self.status_msg = "Semua antrean selesai diproses!".to_string();
                }
                WorkerMessage::QuickPreviewFinished(preview_out) => {
                    self.canvas.is_rendering_preview = false;
                    self.load_after_texture(&preview_out, ctx);
                    self.status_msg = "Pratinjau AI berhasil di-render!".to_string();
                }
                WorkerMessage::QuickPreviewError(err) => {
                    self.canvas.is_rendering_preview = false;
                    self.status_msg = format!("Pratinjau gagal: {}", err);
                }
                WorkerMessage::ModelDownloadProgress(label, pct) => {
                    self.download_label = label;
                    self.download_progress = pct;
                }
                WorkerMessage::ModelDownloadFinished(label) => {
                    self.is_downloading_model = false;
                    self.download_progress = 100.0;
                    self.status_msg = format!("Model {} siap digunakan!", label);
                }
                WorkerMessage::ModelDownloadError(err) => {
                    self.is_downloading_model = false;
                    self.status_msg = format!("Download model gagal: {}", err);
                }
                WorkerMessage::UpdateCheckResult(res) => {
                    self.is_checking_update = false;
                    match res {
                        Ok((tag, url)) => {
                            let latest_clean = tag.trim_start_matches('v');
                            let current = env!("CARGO_PKG_VERSION");
                            if latest_clean != current {
                                self.update_version = Some(tag.clone());
                                self.update_download_url = Some(url);
                                self.update_status = Some(format!("Tersedia versi baru: {} (saat ini v{})", tag, current));
                            } else {
                                self.update_version = None;
                                self.update_download_url = None;
                                self.update_status = Some(format!("Aplikasi sudah versi terbaru (v{}).", current));
                            }
                        }
                        Err(e) => {
                            self.update_status = Some(format!("Gagal cek update: {}", e));
                        }
                    }
                }
            }
        }
    }
}

// ----------------------------------------------------------------------------
// DPI / PPI METADATA EMBEDDING (JPEG JFIF & PNG pHYs)
// ----------------------------------------------------------------------------
fn set_image_dpi(path: &Path, dpi: u32) {
    if dpi == 0 {
        return;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if ext == "jpg" || ext == "jpeg" {
        set_jpeg_dpi(path, dpi);
    } else if ext == "png" {
        set_png_dpi(path, dpi);
    }
}

fn set_jpeg_dpi(path: &Path, dpi: u32) {
    if let Ok(mut data) = std::fs::read(path) {
        if data.len() > 18 && data[0] == 0xFF && data[1] == 0xD8 {
            if data[2] == 0xFF && data[3] == 0xE0 && &data[6..11] == b"JFIF\0" {
                data[13] = 1;
                let dpi_bytes = (dpi.min(65535) as u16).to_be_bytes();
                data[14] = dpi_bytes[0];
                data[15] = dpi_bytes[1];
                data[16] = dpi_bytes[0];
                data[17] = dpi_bytes[1];
                let _ = std::fs::write(path, data);
            }
        }
    }
}

fn set_png_dpi(path: &Path, dpi: u32) {
    if let Ok(data) = std::fs::read(path) {
        if data.len() > 33 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
            let ppm = (dpi as f32 * 39.37007874).round() as u32;
            let mut phys = Vec::with_capacity(21);
            phys.extend_from_slice(&9u32.to_be_bytes());
            phys.extend_from_slice(b"pHYs");
            phys.extend_from_slice(&ppm.to_be_bytes());
            phys.extend_from_slice(&ppm.to_be_bytes());
            phys.push(1);
            let crc = crc32_compute(&phys[4..17]);
            phys.extend_from_slice(&crc.to_be_bytes());

            let mut has_phys = false;
            let mut phys_offset = 0;
            let mut i = 8;
            while i + 8 <= data.len() {
                let chunk_len = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
                if i + 8 + chunk_len + 4 > data.len() {
                    break;
                }
                if &data[i + 4..i + 8] == b"pHYs" {
                    has_phys = true;
                    phys_offset = i;
                    break;
                }
                if &data[i + 4..i + 8] == b"IDAT" {
                    break;
                }
                i += 8 + chunk_len + 4;
            }

            let mut new_data = Vec::with_capacity(data.len() + 25);
            if has_phys {
                new_data.extend_from_slice(&data[..phys_offset]);
                new_data.extend_from_slice(&phys);
                new_data.extend_from_slice(&data[phys_offset + 21..]);
            } else {
                let ihdr_end = 33;
                new_data.extend_from_slice(&data[..ihdr_end]);
                new_data.extend_from_slice(&phys);
                new_data.extend_from_slice(&data[ihdr_end..]);
            }
            let _ = std::fs::write(path, new_data);
        }
    }
}

fn crc32_compute(data: &[u8]) -> u32 {
    let mut crc = 0xFFFFFFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB88320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn parse_percentage(line: &str) -> Option<f32> {
    let trimmed = line.trim();
    if trimmed.ends_with('%') {
        let num_str = trimmed.trim_end_matches('%').replace(',', ".");
        if let Ok(val) = num_str.parse::<f32>() {
            return Some(val / 100.0);
        }
    }
    None
}

impl eframe::App for AetherScaleApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_worker_messages(ctx);

        if self.is_processing || self.canvas.is_rendering_preview || self.is_downloading_model {
            ctx.request_repaint();
        }

        // 1. TOP HEADER / TITLEBAR
        egui::TopBottomPanel::top("top_panel")
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(16, 20, 29))
                    .inner_margin(egui::Margin::symmetric(16.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("AETHER UPSCALER")
                            .font(FontId::proportional(16.0))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);
                    egui::Frame::none()
                        .fill(Color32::from_rgb(37, 99, 235))
                        .rounding(Rounding::same(4.0))
                        .inner_margin(egui::Margin::symmetric(6.0, 2.5))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("STUDIO")
                                    .font(FontId::proportional(10.5))
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                        });

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(concat!("v", env!("CARGO_PKG_VERSION"), " Vulkan + DirectML ONNX"))
                            .font(FontId::proportional(11.5))
                            .color(Color32::from_rgb(148, 163, 184)),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let about_btn = egui::Button::new(
                            RichText::new("Tentang / About")
                                .font(FontId::proportional(11.5))
                                .color(Color32::from_rgb(203, 213, 225)),
                        )
                        .fill(Color32::from_rgb(26, 33, 48))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(45, 56, 78)))
                        .rounding(Rounding::same(5.0));

                        if ui.add(about_btn).clicked() {
                            self.show_about_dialog = true;
                        }

                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(format!("GPU: {} (Vulkan + DirectML)", self.gpu_name))
                                .font(FontId::proportional(12.0))
                                .strong()
                                .color(Color32::from_rgb(56, 189, 248)),
                        );
                    });
                });
            });

        // 2. RESIZABLE BOTTOM DRAWER (HEIGHT ADAPTS UP TO 3 ITEMS, CAN BE RESIZED)
        if self.queue.len() != self.prev_queue_len {
            self.prev_queue_len = self.queue.len();
            self.bottom_panel_epoch = self.bottom_panel_epoch.wrapping_add(1);
        }

        let item_count = self.queue.len().min(3);
        let desired_bottom_h = match item_count {
            0 => 50.0,
            1 => 96.0,
            2 => 140.0,
            _ => 184.0, // 3 or more (maks 3)
        };

        let bottom_panel_id = egui::Id::new("bottom_tray").with(self.bottom_panel_epoch);

        egui::TopBottomPanel::bottom(bottom_panel_id)
            .resizable(true)
            .min_height(48.0)
            .max_height(450.0)
            .default_height(desired_bottom_h)
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(16, 20, 29))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(32, 40, 58)))
                    .inner_margin(egui::Margin::symmetric(14.0, 7.0)),
            )
            .show(ctx, |ui| {
                // Top toolbar row of bottom tray
                ui.horizontal(|ui| {
                    let add_btn = egui::Button::new(
                        RichText::new("+ Tambah Gambar")
                            .font(FontId::proportional(12.0))
                            .strong()
                            .color(Color32::from_rgb(56, 189, 248)),
                    )
                    .fill(Color32::from_rgb(24, 34, 52))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(40, 60, 90)))
                    .min_size(Vec2::new(0.0, 28.0))
                    .rounding(Rounding::same(5.0));

                    if ui.add_enabled(!self.is_processing, add_btn).clicked() {
                        if let Some(files) = rfd::FileDialog::new()
                            .add_filter("Gambar", &["png", "jpg", "jpeg", "webp", "bmp"])
                            .pick_files()
                        {
                            for file in files {
                                self.add_file(file, ctx);
                            }
                        }
                    }

                    let folder_btn = egui::Button::new(
                        RichText::new("+ Folder")
                            .font(FontId::proportional(12.0))
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(28, 35, 50))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(45, 55, 75)))
                    .min_size(Vec2::new(0.0, 28.0))
                    .rounding(Rounding::same(5.0));

                    if ui.add_enabled(!self.is_processing, folder_btn).clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            for entry in walkdir::WalkDir::new(&folder)
                                .max_depth(2)
                                .into_iter()
                                .filter_map(|e| e.ok())
                            {
                                let p = entry.path().to_path_buf();
                                if let Some(ext) = p.extension() {
                                    let ext_str = ext.to_string_lossy().to_lowercase();
                                    if matches!(ext_str.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
                                        self.add_file(p, ctx);
                                    }
                                }
                            }
                        }
                    }

                    let has_queue = !self.queue.is_empty();
                    let clear_btn = if has_queue {
                        egui::Button::new(
                            RichText::new("Bersihkan")
                                .font(FontId::proportional(12.0))
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(127, 29, 29))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(239, 68, 68)))
                        .min_size(Vec2::new(0.0, 28.0))
                        .rounding(Rounding::same(5.0))
                    } else {
                        egui::Button::new(
                            RichText::new("Bersihkan")
                                .font(FontId::proportional(12.0))
                                .color(Color32::from_rgb(100, 116, 139)),
                        )
                        .fill(Color32::from_rgb(24, 28, 38))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 44, 58)))
                        .min_size(Vec2::new(0.0, 28.0))
                        .rounding(Rounding::same(5.0))
                    };

                    if ui.add_enabled(!self.is_processing && has_queue, clear_btn).clicked() {
                        self.queue.clear();
                        self.active_index = None;
                        self.canvas = CanvasState::default();
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    let total = self.queue.len();
                    let done = self
                        .queue
                        .iter()
                        .filter(|it| matches!(it.status, ItemStatus::Done(_, _)))
                        .count();
                    ui.label(
                        RichText::new(format!("Antrean: {}  |  Selesai: {}", total, done))
                            .font(FontId::proportional(12.0))
                            .strong()
                            .color(Color32::from_rgb(203, 213, 225)),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("Tarik pembatas atas untuk resize ⬍")
                                .font(FontId::proportional(10.5))
                                .color(Color32::from_rgb(100, 116, 139)),
                        );
                    });
                });

                // List of queue items
                if !self.queue.is_empty() {
                    ui.add_space(5.0);
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        let mut to_remove = None;
                        let mut to_select = None;
                        for idx in 0..self.queue.len() {
                            let is_active = self.active_index == Some(idx);
                            let border_color = if is_active {
                                Color32::from_rgb(56, 189, 248)
                            } else {
                                Color32::from_rgb(38, 48, 68)
                            };

                            let bg = if is_active {
                                Color32::from_rgb(28, 38, 58)
                            } else {
                                Color32::from_rgb(22, 27, 39)
                            };

                            ui.push_id(idx, |ui| {
                                egui::Frame::none()
                                    .fill(bg)
                                    .stroke(Stroke::new(if is_active { 1.5_f32 } else { 1.0_f32 }, border_color))
                                    .rounding(Rounding::same(6.0))
                                    .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.checkbox(&mut self.queue[idx].selected, "");

                                            // Right side status & remove button
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                let del_btn = egui::Button::new(
                                                    RichText::new("✕")
                                                        .font(FontId::monospace(11.0))
                                                        .strong()
                                                        .color(Color32::from_rgb(248, 113, 113)),
                                                )
                                                .fill(Color32::from_rgb(45, 20, 25))
                                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(120, 40, 50)))
                                                .rounding(Rounding::same(4.0))
                                                .min_size(Vec2::new(22.0, 22.0));

                                                if ui.add_enabled(!self.is_processing, del_btn)
                                                    .on_hover_text("Hapus dari daftar antrean")
                                                    .clicked()
                                                {
                                                    to_remove = Some(idx);
                                                }

                                                ui.add_space(8.0);

                                                match &self.queue[idx].status {
                                                    ItemStatus::Pending => {
                                                        ui.label(RichText::new("Menunggu").font(FontId::proportional(10.5)).color(Color32::from_rgb(148, 163, 184)));
                                                    }
                                                    ItemStatus::Processing(pct) => {
                                                        ui.label(RichText::new(format!("Memproses {:.0}%", pct * 100.0)).font(FontId::proportional(10.5)).color(Color32::from_rgb(56, 189, 248)).strong());
                                                    }
                                                    ItemStatus::Done(_, sec) => {
                                                        ui.label(RichText::new(format!("Selesai ({:.1}s)", sec)).font(FontId::proportional(10.5)).color(Color32::from_rgb(74, 222, 128)).strong());
                                                    }
                                                    ItemStatus::Failed(_) => {
                                                        ui.label(RichText::new("Gagal").font(FontId::proportional(10.5)).color(Color32::from_rgb(244, 63, 94)).strong());
                                                    }
                                                }

                                                // Middle area: clickable file info to preview
                                                let info_rect = ui.available_rect_before_wrap();
                                                let info_id = ui.id().with("select_item");
                                                let info_resp = ui.interact(info_rect, info_id, egui::Sense::click());
                                                if info_resp.clicked() {
                                                    to_select = Some(idx);
                                                }

                                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                                    let l1 = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&self.queue[idx].name)
                                                                .font(FontId::proportional(12.0))
                                                                .strong()
                                                                .color(if is_active { Color32::WHITE } else { Color32::from_rgb(226, 232, 240) })
                                                        ).truncate().sense(egui::Sense::click())
                                                    );
                                                    if l1.clicked() {
                                                        to_select = Some(idx);
                                                    }

                                                    ui.add_space(6.0);
                                                    ui.label(RichText::new("•").color(Color32::from_rgb(80, 95, 120)));
                                                    ui.add_space(6.0);

                                                    let crop_str = match self.queue[idx].crop_ratio {
                                                        CropRatio::None => "".to_string(),
                                                        r => format!(" [{}]", r.label()),
                                                    };
                                                    let l2 = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "{}x{}{} -> {}x{}",
                                                                self.queue[idx].orig_w,
                                                                self.queue[idx].orig_h,
                                                                crop_str,
                                                                self.queue[idx].target_w,
                                                                self.queue[idx].target_h
                                                            ))
                                                            .font(FontId::monospace(11.0))
                                                            .color(Color32::from_rgb(148, 163, 184))
                                                        ).sense(egui::Sense::click())
                                                    );
                                                    if l2.clicked() {
                                                        to_select = Some(idx);
                                                    }

                                                    ui.add_space(6.0);
                                                    ui.label(RichText::new("•").color(Color32::from_rgb(80, 95, 120)));
                                                    ui.add_space(6.0);

                                                    let l3 = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!("{:.1}x", self.queue[idx].scale))
                                                                .font(FontId::monospace(11.0))
                                                                .color(Color32::from_rgb(56, 189, 248))
                                                        ).sense(egui::Sense::click())
                                                    );
                                                    if l3.clicked() {
                                                        to_select = Some(idx);
                                                    }
                                                });
                                            });
                                        });
                                    });
                            });

                            ui.add_space(3.0);
                        }

                        if let Some(sel_idx) = to_select {
                            if to_remove != Some(sel_idx) {
                                self.set_active_image(sel_idx, ctx);
                            }
                        }

                        if let Some(rem_idx) = to_remove {
                            self.queue.remove(rem_idx);
                            if let Some(act) = self.active_index {
                                if act == rem_idx {
                                    if !self.queue.is_empty() {
                                        let new_idx = rem_idx.min(self.queue.len() - 1);
                                        self.set_active_image(new_idx, ctx);
                                    } else {
                                        self.active_index = None;
                                        self.canvas = CanvasState::default();
                                    }
                                } else if act > rem_idx {
                                    self.active_index = Some(act - 1);
                                }
                            }
                        }
                    });
                }
            });

        // 3. RIGHT INSPECTOR SETTINGS PANEL
        egui::SidePanel::right("settings_panel")
            .min_width(330.0)
            .max_width(360.0)
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(20, 25, 36))
                    .inner_margin(egui::Margin::same(14.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // A. NAVIGATOR MINI-MAP
                    ui.label(
                        RichText::new("NAVIGATOR")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(3.0);

                    let nav_size = Vec2::new(ui.available_width(), 120.0);
                    let (nav_resp, nav_painter) = ui.allocate_painter(nav_size, egui::Sense::click_and_drag());
                    let nav_rect = nav_resp.rect;

                    nav_painter.rect_filled(nav_rect, 6.0, Color32::from_rgb(12, 15, 22));
                    nav_painter.rect_stroke(nav_rect, 6.0, Stroke::new(1.0_f32, Color32::from_rgb(38, 48, 68)));

                    if let Some(thumb) = &self.canvas.tex_thumb {
                        let orig_w = self.canvas.before_dim[0] as f32;
                        let orig_h = self.canvas.before_dim[1] as f32;

                        if orig_w > 0.0 && orig_h > 0.0 {
                            let nav_inner = nav_rect.shrink(6.0);
                            let fit_ratio = (nav_inner.width() / orig_w).min(nav_inner.height() / orig_h);
                            let thumb_w = (orig_w * fit_ratio).max(1.0);
                            let thumb_h = (orig_h * fit_ratio).max(1.0);
                            let thumb_rect = Rect::from_center_size(nav_inner.center(), Vec2::new(thumb_w, thumb_h));

                            // Draw image strictly preserving its aspect ratio (NO DISTORTION!)
                            nav_painter.image(
                                thumb.id(),
                                thumb_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            nav_painter.rect_stroke(thumb_rect, 2.0, Stroke::new(1.0_f32, Color32::from_rgb(45, 55, 75)));

                            // Draw crop box on thumbnail if active (dim outside for clear center focus)
                            if self.selected_crop_ratio != CropRatio::None {
                                let (cx, cy, cw, ch) = compute_crop_box(orig_w as u32, orig_h as u32, self.selected_crop_ratio);
                                let u_min = cx as f32 / orig_w;
                                let v_min = cy as f32 / orig_h;
                                let u_max = (cx + cw) as f32 / orig_w;
                                let v_max = (cy + ch) as f32 / orig_h;
                                let crop_thumb = Rect::from_min_max(
                                    Pos2::new(thumb_rect.left() + u_min * thumb_rect.width(), thumb_rect.top() + v_min * thumb_rect.height()),
                                    Pos2::new(thumb_rect.left() + u_max * thumb_rect.width(), thumb_rect.top() + v_max * thumb_rect.height()),
                                );

                                let thumb_dark = Color32::from_black_alpha(110);
                                if crop_thumb.top() > thumb_rect.top() {
                                    nav_painter.rect_filled(Rect::from_min_max(thumb_rect.min, Pos2::new(thumb_rect.right(), crop_thumb.top())), 0.0, thumb_dark);
                                }
                                if crop_thumb.bottom() < thumb_rect.bottom() {
                                    nav_painter.rect_filled(Rect::from_min_max(Pos2::new(thumb_rect.left(), crop_thumb.bottom()), thumb_rect.max), 0.0, thumb_dark);
                                }
                                if crop_thumb.left() > thumb_rect.left() {
                                    nav_painter.rect_filled(Rect::from_min_max(Pos2::new(thumb_rect.left(), crop_thumb.top()), Pos2::new(crop_thumb.left(), crop_thumb.bottom())), 0.0, thumb_dark);
                                }
                                if crop_thumb.right() < thumb_rect.right() {
                                    nav_painter.rect_filled(Rect::from_min_max(Pos2::new(crop_thumb.right(), crop_thumb.top()), Pos2::new(thumb_rect.right(), crop_thumb.bottom())), 0.0, thumb_dark);
                                }

                                nav_painter.rect_stroke(crop_thumb, 1.0, Stroke::new(1.2_f32, Color32::from_rgb(56, 189, 248)));
                            }

                            // Viewport indicator frame
                            let c_size = self.canvas.last_canvas_size;
                            let c_w = c_size.x.max(100.0);
                            let c_h = c_size.y.max(100.0);
                            let fit_scale = (c_w / orig_w).min(c_h / orig_h) * 0.92;
                            let current_scale = fit_scale * self.canvas.zoom;
                            let disp_w = orig_w * current_scale;
                            let disp_h = orig_h * current_scale;

                            let img_center = Vec2::new(c_w / 2.0, c_h / 2.0) + self.canvas.pan;
                            let img_left = img_center.x - disp_w / 2.0;
                            let img_top = img_center.y - disp_h / 2.0;

                            let u0 = (-img_left) / disp_w;
                            let v0 = (-img_top) / disp_h;
                            let u1 = (c_w - img_left) / disp_w;
                            let v1 = (c_h - img_top) / disp_h;

                            let box_min = Pos2::new(
                                thumb_rect.left() + u0.clamp(0.0, 1.0) * thumb_rect.width(),
                                thumb_rect.top() + v0.clamp(0.0, 1.0) * thumb_rect.height(),
                            );
                            let box_max = Pos2::new(
                                thumb_rect.left() + u1.clamp(0.0, 1.0) * thumb_rect.width(),
                                thumb_rect.top() + v1.clamp(0.0, 1.0) * thumb_rect.height(),
                            );
                            let view_box = Rect::from_min_max(box_min, box_max);

                            // Viewport indicator: pure hollow viewfinder frame (NO BLUE TINT / NO FILL!)
                            // Only displayed when zoomed in or panned, so the full thumbnail remains 100% clear.
                            let is_zoomed_or_panned = self.canvas.zoom > 1.02 || self.canvas.pan.length() > 3.0;
                            if is_zoomed_or_panned && view_box.width() > 2.0 && view_box.height() > 2.0 {
                                // Outer dark drop shadow for high contrast on light backgrounds
                                nav_painter.rect_stroke(
                                    view_box.expand(1.0),
                                    1.0,
                                    Stroke::new(1.0_f32, Color32::from_black_alpha(150)),
                                );
                                // Clean bright cyan viewfinder stroke (no interior tint!)
                                nav_painter.rect_stroke(
                                    view_box,
                                    1.0,
                                    Stroke::new(1.5_f32, Color32::from_rgb(56, 189, 248)),
                                );
                            }

                            if nav_resp.dragged() || nav_resp.clicked() {
                                if let Some(pos) = nav_resp.hover_pos() {
                                    let u = ((pos.x - thumb_rect.left()) / thumb_rect.width()).clamp(0.0, 1.0);
                                    let v = ((pos.y - thumb_rect.top()) / thumb_rect.height()).clamp(0.0, 1.0);
                                    self.canvas.pan = Vec2::new((0.5 - u) * disp_w, (0.5 - v) * disp_h);
                                }
                            }
                        }
                    } else {
                        nav_painter.text(
                            nav_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "Pratinjau Kosong",
                            FontId::proportional(12.0),
                            Color32::from_rgb(90, 105, 130),
                        );
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // B. MODE PROSES, REMOVE BACKGROUND & AI MODEL SELECTION
                    ui.label(
                        RichText::new("MODE PROSES")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        let spacing = 6.0_f32;
                        ui.spacing_mut().item_spacing.x = spacing;
                        let btn_w = ((ui.available_width() - spacing) / 2.0).max(100.0);

                        let is_up = self.process_mode == ProcessMode::Upscale;
                        let btn_up = egui::Button::new(
                            RichText::new("Upscale AI")
                                .font(FontId::proportional(12.0))
                                .strong()
                                .color(if is_up { Color32::WHITE } else { Color32::from_rgb(203, 213, 225) }),
                        )
                        .fill(if is_up { Color32::from_rgb(37, 99, 235) } else { Color32::from_rgb(30, 38, 54) })
                        .stroke(Stroke::new(1.0_f32, if is_up { Color32::from_rgb(96, 165, 250) } else { Color32::from_rgb(45, 56, 78) }))
                        .min_size(Vec2::new(btn_w, 28.0))
                        .rounding(Rounding::same(5.0));

                        if ui.add(btn_up).clicked() && !is_up {
                            self.process_mode = ProcessMode::Upscale;
                            if (self.selected_scale - 1.0).abs() < 0.05 {
                                self.selected_scale = 4.0;
                            }
                            self.update_all_targets();
                            self.canvas.tex_after = None;
                        }

                        let is_conv = self.process_mode == ProcessMode::ConvertCompress;
                        let btn_conv = egui::Button::new(
                            RichText::new("Konversi / Kompresi (1x)")
                                .font(FontId::proportional(11.5))
                                .strong()
                                .color(if is_conv { Color32::WHITE } else { Color32::from_rgb(203, 213, 225) }),
                        )
                        .fill(if is_conv { Color32::from_rgb(37, 99, 235) } else { Color32::from_rgb(30, 38, 54) })
                        .stroke(Stroke::new(1.0_f32, if is_conv { Color32::from_rgb(96, 165, 250) } else { Color32::from_rgb(45, 56, 78) }))
                        .min_size(Vec2::new(btn_w, 28.0))
                        .rounding(Rounding::same(5.0));

                        if ui.add(btn_conv).clicked() && !is_conv {
                            self.process_mode = ProcessMode::ConvertCompress;
                            self.selected_scale = 1.0;
                            self.update_all_targets();
                            self.canvas.tex_after = None;
                        }
                    });

                    ui.add_space(6.0);

                    egui::Frame::none()
                        .fill(if self.remove_bg { Color32::from_rgb(22, 42, 52) } else { Color32::from_rgb(24, 29, 42) })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if self.remove_bg { Color32::from_rgb(45, 212, 191) } else { Color32::from_rgb(38, 48, 68) },
                        ))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(9.0, 6.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let mut rbg = self.remove_bg;
                            if ui
                                .checkbox(
                                    &mut rbg,
                                    RichText::new("Hapus Background (BiRefNet AI)")
                                        .font(FontId::proportional(12.0))
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .changed()
                            {
                                self.remove_bg = rbg;
                                self.export_suffix = self.default_suffix();
                                self.canvas.tex_after = None;
                            }
                            if self.remove_bg {
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    ui.radio_value(&mut self.bg_model, BgModel::Lite, BgModel::Lite.label());
                                    ui.radio_value(&mut self.bg_model, BgModel::Full, BgModel::Full.label());
                                });
                            }
                            ui.label(
                                RichText::new("Output transparan (PNG/WEBP) atau Layer Mask (.PSD)")
                                    .font(FontId::proportional(10.5))
                                    .color(Color32::from_rgb(148, 163, 184)),
                            );
                            if self.remove_bg && !self.is_bg_model_available() {
                                ui.add_space(4.0);
                                if self.is_downloading_model {
                                    ui.add(
                                        egui::ProgressBar::new((self.download_progress / 100.0).clamp(0.0, 1.0))
                                            .text(format!("Mengunduh {} ({:.0}%)", self.download_label, self.download_progress)),
                                    );
                                } else {
                                    let dl_btn = egui::Button::new(
                                        RichText::new(format!("⬇ Unduh {}", self.bg_model.label()))
                                            .font(FontId::proportional(11.0))
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(13, 148, 136))
                                    .rounding(Rounding::same(4.0));
                                    if ui.add(dl_btn).clicked() {
                                        let dir = Self::writable_models_dir(&self.onnx_models_dir, "models_onnx");
                                        self.onnx_models_dir = dir.clone();
                                        let fname = self.bg_model.filename().to_string();
                                        let mirror_url = format!(
                                            "https://github.com/bestattraction/aetherscale/releases/download/models-v1/{}",
                                            fname
                                        );
                                        self.trigger_model_download(
                                            format!("BiRefNet ({})", self.bg_model.to_config_str()),
                                            vec![(
                                                dir.join(&fname),
                                                mirror_url,
                                                self.bg_model.fallback_url().to_string(),
                                            )],
                                        );
                                    }
                                }
                            }
                        });

                    if self.process_mode == ProcessMode::Upscale {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("AI MODEL")
                                .font(FontId::proportional(12.5))
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.add_space(3.0);

                        // 3 quick-pick favorite pills in 1 compact row
                        ui.horizontal(|ui| {
                            let spacing = 5.0_f32;
                            ui.spacing_mut().item_spacing.x = spacing;
                            let quick_picks = [
                                (0usize, "Winky Fast"),
                                (1usize, "Winky Detail"),
                                (3usize, "Nomos 8K"),
                            ];
                            let btn_w = ((ui.available_width() - spacing * 2.0) / 3.0).max(70.0);
                            for (m_idx, short_label) in quick_picks {
                                let is_sel = self.selected_model_idx == m_idx;
                                let btn = egui::Button::new(
                                    RichText::new(short_label)
                                        .font(FontId::proportional(11.5))
                                        .strong()
                                        .color(if is_sel { Color32::WHITE } else { Color32::from_rgb(203, 213, 225) }),
                                )
                                .fill(if is_sel { Color32::from_rgb(37, 99, 235) } else { Color32::from_rgb(30, 38, 54) })
                                .stroke(Stroke::new(1.0_f32, if is_sel { Color32::from_rgb(96, 165, 250) } else { Color32::from_rgb(45, 56, 78) }))
                                .min_size(Vec2::new(btn_w, 26.0))
                                .rounding(Rounding::same(5.0));
                                if ui.add(btn).clicked() {
                                    self.selected_model_idx = m_idx;
                                    self.export_suffix = self.default_suffix();
                                    self.canvas.tex_after = None;
                                }
                            }
                        });

                        ui.add_space(4.0);

                        let active_model = &MODELS[self.selected_model_idx];
                        let combo_w = ui.available_width();
                        egui::ComboBox::from_id_salt("ai_model_combo")
                            .width(combo_w)
                            .selected_text(format!("[{}] {}", active_model.badge, active_model.name))
                            .show_ui(ui, |ui| {
                                for (idx, model) in MODELS.iter().enumerate() {
                                    let tag_str = model
                                        .recommended_tag
                                        .map(|t| format!(" ({})", t))
                                        .unwrap_or_default();
                                    let label = format!("[{}] {}{}", model.badge, model.name, tag_str);
                                    if ui.selectable_label(self.selected_model_idx == idx, label).clicked() {
                                        self.selected_model_idx = idx;
                                        self.export_suffix = self.default_suffix();
                                        self.canvas.tex_after = None;
                                    }
                                }
                            });

                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(MODELS[self.selected_model_idx].desc)
                                .font(FontId::proportional(10.5))
                                .color(Color32::from_rgb(148, 163, 184)),
                        );

                        let sel_model = &MODELS[self.selected_model_idx];
                        if !self.is_model_available(sel_model) {
                            ui.add_space(4.0);
                            if self.is_downloading_model {
                                ui.add(
                                    egui::ProgressBar::new((self.download_progress / 100.0).clamp(0.0, 1.0))
                                        .text(format!("Mengunduh {} ({:.0}%)", self.download_label, self.download_progress)),
                                );
                            } else {
                                let dl_btn = egui::Button::new(
                                    RichText::new(format!("⬇ Unduh Model {}", sel_model.name))
                                        .font(FontId::proportional(11.0))
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgb(217, 119, 6))
                                .rounding(Rounding::same(4.0));
                                if ui.add(dl_btn).clicked() {
                                    let files = match sel_model.engine {
                                        EngineKind::Onnx => {
                                            let dir = Self::writable_models_dir(&self.onnx_models_dir, "models_onnx");
                                            self.onnx_models_dir = dir.clone();
                                            let fname = format!("{}.onnx", sel_model.id);
                                            let mirror_url = format!(
                                                "https://github.com/bestattraction/aetherscale/releases/download/models-v1/{}",
                                                fname
                                            );
                                            let fallback_url = match sel_model.id {
                                                "WinkyUpscaler2-Fast_x4_dynamic" => "https://github.com/zyromay/WinkyUpscaler-2/releases/download/v2.0/WinkyUpscaler2-Fast_x4_dynamic.onnx",
                                                "WinkyUpscaler2-Detailed_x4_dynamic" => "https://github.com/zyromay/WinkyUpscaler-2/releases/download/v2.0/WinkyUpscaler2-Detailed_x4_dynamic.onnx",
                                                _ => "https://github.com/bestattraction/aetherscale/releases/download/models-v1/4xNomosWebPhoto_RealPLKSR.onnx",
                                            };
                                            vec![(dir.join(&fname), mirror_url, fallback_url.to_string())]
                                        }
                                        EngineKind::Ncnn => {
                                            let dir = Self::writable_models_dir(&self.models_dir, "models_ncnn");
                                            self.models_dir = dir.clone();
                                            let (param_fb, bin_fb) = match sel_model.id {
                                                "4xNomos8kSC" => (
                                                    "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xNomos8kSC.param",
                                                    "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xNomos8kSC.bin",
                                                ),
                                                "4x_foolhardy_Remacri" => (
                                                    "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/remacri-4x.param",
                                                    "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/remacri-4x.bin",
                                                ),
                                                "4x-UltraSharp" => (
                                                    "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/ultrasharp-4x.param",
                                                    "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/ultrasharp-4x.bin",
                                                ),
                                                _ => (
                                                    "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xHFA2k.param",
                                                    "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xHFA2k.bin",
                                                ),
                                            };
                                            vec![
                                                (
                                                    dir.join(format!("{}.param", sel_model.id)),
                                                    format!("https://github.com/bestattraction/aetherscale/releases/download/models-v1/{}.param", sel_model.id),
                                                    param_fb.to_string(),
                                                ),
                                                (
                                                    dir.join(format!("{}.bin", sel_model.id)),
                                                    format!("https://github.com/bestattraction/aetherscale/releases/download/models-v1/{}.bin", sel_model.id),
                                                    bin_fb.to_string(),
                                                ),
                                            ]
                                        }
                                    };
                                    self.trigger_model_download(sel_model.name.to_string(), files);
                                }
                            }
                        }
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // C. DIRECT UKURAN & RESOLUSI
                    ui.label(
                        RichText::new("UKURAN & RESOLUSI OUTPUT")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);

                    // Preset Scale Pills
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Skala:").font(FontId::proportional(12.0)).color(Color32::from_rgb(160, 175, 195)));
                        for &s in &[1.0, 2.0, 4.0, 6.0] {
                            let label = format!("{:.0}x", s);
                            let is_sel = (self.selected_scale - s).abs() < 0.05;
                            let btn = egui::Button::new(RichText::new(&label).font(FontId::proportional(12.0)).strong())
                                .fill(if is_sel { Color32::from_rgb(37, 99, 235) } else { Color32::from_rgb(30, 38, 54) })
                                .stroke(Stroke::new(1.0_f32, if is_sel { Color32::from_rgb(96, 165, 250) } else { Color32::from_rgb(45, 56, 78) }))
                                .min_size(Vec2::new(44.0, 26.0))
                                .rounding(Rounding::same(5.0));
                            if ui.add(btn).clicked() {
                                self.selected_scale = s;
                                self.update_all_targets();
                            }
                        }
                    });

                    ui.add_space(5.0);

                    // Crop Aspect Ratio Pills (Neat header + 6 equal-width buttons in 1 row)
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Crop:")
                                .font(FontId::proportional(12.0))
                                .strong()
                                .color(Color32::from_rgb(160, 175, 195)),
                        );
                        ui.label(
                            RichText::new("(dari tengah)")
                                .font(FontId::proportional(11.0))
                                .color(Color32::from_rgb(56, 189, 248)),
                        );
                    });

                    ui.add_space(3.0);

                    ui.horizontal(|ui| {
                        let crop_options = [
                            (CropRatio::None, "Asli"),
                            (CropRatio::R1x1, "1:1"),
                            (CropRatio::R1x2, "1:2"),
                            (CropRatio::R16x9, "16:9"),
                            (CropRatio::R9x16, "9:16"),
                            (CropRatio::R2x1, "2:1"),
                        ];

                        let spacing = 5.0_f32;
                        ui.spacing_mut().item_spacing.x = spacing;
                        let count = crop_options.len() as f32;
                        let btn_w = ((ui.available_width() - spacing * (count - 1.0)) / count).max(38.0);

                        for (ratio, label) in crop_options {
                            let is_sel = self.selected_crop_ratio == ratio;
                            let btn = egui::Button::new(
                                RichText::new(label)
                                    .font(FontId::proportional(11.5))
                                    .strong()
                                    .color(if is_sel { Color32::WHITE } else { Color32::from_rgb(203, 213, 225) }),
                            )
                            .fill(if is_sel { Color32::from_rgb(37, 99, 235) } else { Color32::from_rgb(30, 38, 54) })
                            .stroke(Stroke::new(1.0_f32, if is_sel { Color32::from_rgb(96, 165, 250) } else { Color32::from_rgb(45, 56, 78) }))
                            .min_size(Vec2::new(btn_w, 26.0))
                            .rounding(Rounding::same(5.0));

                            if ui.add(btn).clicked() {
                                self.selected_crop_ratio = ratio;
                                self.update_all_targets();
                                self.canvas.tex_after = None;
                            }
                        }
                    });

                    ui.add_space(5.0);

                    // Direct Width & Height inputs with lock
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("W:").font(FontId::proportional(12.5)).strong().color(Color32::from_rgb(160, 175, 195)));
                        let mut w = self.custom_w;
                        if ui.add(egui::DragValue::new(&mut w).speed(10.0).range(64..=16384)).changed() {
                            self.on_custom_width_changed(w);
                        }
                        ui.label(RichText::new("px").font(FontId::proportional(11.0)).color(Color32::from_rgb(120, 135, 155)));

                        let lock_text = if self.lock_aspect_ratio { "[Kunci]" } else { "[Bebas]" };
                        let lock_color = if self.lock_aspect_ratio { Color32::from_rgb(56, 189, 248) } else { Color32::from_rgb(160, 175, 195) };
                        if ui.button(RichText::new(lock_text).font(FontId::proportional(11.0)).strong().color(lock_color)).clicked() {
                            self.lock_aspect_ratio = !self.lock_aspect_ratio;
                        }

                        ui.label(RichText::new("H:").font(FontId::proportional(12.5)).strong().color(Color32::from_rgb(160, 175, 195)));
                        let mut h = self.custom_h;
                        if ui.add(egui::DragValue::new(&mut h).speed(10.0).range(64..=16384)).changed() {
                            self.on_custom_height_changed(h);
                        }
                        ui.label(RichText::new("px").font(FontId::proportional(11.0)).color(Color32::from_rgb(120, 135, 155)));
                    });

                    // Dimension summary label
                    if let Some(idx) = self.active_index {
                        ui.add_space(3.0);
                        let crop_desc = match self.queue[idx].crop_ratio {
                            CropRatio::None => format!("{}x{} px (Asli)", self.queue[idx].orig_w, self.queue[idx].orig_h),
                            r => {
                                let (_, _, cw, ch) = compute_crop_box(self.queue[idx].orig_w, self.queue[idx].orig_h, r);
                                format!("Crop {} Tengah ({}x{} px)", r.label(), cw, ch)
                            }
                        };
                        ui.label(
                            RichText::new(format!(
                                "{} -> {}x{} px ({:.2}x)",
                                crop_desc,
                                self.queue[idx].target_w,
                                self.queue[idx].target_h,
                                self.queue[idx].scale
                            ))
                            .font(FontId::monospace(11.0))
                            .color(Color32::from_rgb(56, 189, 248)),
                        );
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // D. RESOLUSI CETAK (DPI / PPI) - DEFAULT 72
                    ui.label(
                        RichText::new("RESOLUSI CETAK (DPI / PPI)")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        for &d in &[72, 150, 300] {
                            let label = format!("{}", d);
                            let is_sel = self.dpi == d;
                            let btn = egui::Button::new(RichText::new(&label).font(FontId::proportional(12.0)).strong())
                                .fill(if is_sel { Color32::from_rgb(37, 99, 235) } else { Color32::from_rgb(30, 38, 54) })
                                .stroke(Stroke::new(1.0_f32, if is_sel { Color32::from_rgb(96, 165, 250) } else { Color32::from_rgb(45, 56, 78) }))
                                .min_size(Vec2::new(44.0, 26.0))
                                .rounding(Rounding::same(5.0));
                            if ui.add(btn).clicked() {
                                self.dpi = d;
                            }
                        }

                        ui.add_space(4.0);
                        ui.add(egui::DragValue::new(&mut self.dpi).speed(1.0).range(30..=1200));
                        ui.label(RichText::new("DPI").font(FontId::proportional(11.0)).color(Color32::from_rgb(160, 175, 195)));
                    });

                    ui.add_space(14.0);

                    // E. PRIMARY EXPORT BUTTON (CENTERED & PROPORTIONAL)
                    let btn_height = 46.0;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), btn_height), egui::Sense::click());
                    let painter = ui.painter();

                    if self.is_processing {
                        let is_hovered = resp.hovered();
                        let bg = if is_hovered {
                            Color32::from_rgb(244, 63, 94)
                        } else {
                            Color32::from_rgb(225, 29, 72)
                        };
                        painter.rect_filled(rect, 7.0, bg);
                        painter.rect_stroke(rect, 7.0, Stroke::new(1.0_f32, Color32::from_rgb(251, 113, 133)));
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "BATALKAN PROSES",
                            FontId::proportional(14.0),
                            Color32::WHITE,
                        );
                        if resp.clicked() {
                            self.cancel_processing();
                        }
                    } else {
                        let can_start = !self.queue.is_empty();
                        if can_start {
                            let is_hovered = resp.hovered();
                            let is_active = resp.is_pointer_button_down_on();

                            let bg = if is_active {
                                Color32::from_rgb(29, 78, 216)
                            } else if is_hovered {
                                Color32::from_rgb(37, 99, 235)
                            } else {
                                Color32::from_rgb(26, 86, 219)
                            };

                            let stroke_color = if is_hovered {
                                Color32::from_rgb(147, 197, 253)
                            } else {
                                Color32::from_rgb(59, 130, 246)
                            };

                            painter.rect_filled(rect, 7.0, bg);
                            painter.rect_stroke(rect, 7.0, Stroke::new(1.2_f32, stroke_color));

                            painter.text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                if self.process_mode == ProcessMode::Upscale {
                                    "EKSPOR GAMBAR (UPSCALE)"
                                } else {
                                    "EKSPOR GAMBAR (PROSES)"
                                },
                                FontId::proportional(14.0),
                                Color32::WHITE,
                            );

                            if resp.clicked() {
                                self.export_suffix = self.default_suffix();
                                self.show_export_dialog = true;
                            }
                        } else {
                            painter.rect_filled(rect, 7.0, Color32::from_rgb(26, 32, 46));
                            painter.rect_stroke(rect, 7.0, Stroke::new(1.0_f32, Color32::from_rgb(38, 48, 68)));
                            painter.text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                if self.process_mode == ProcessMode::Upscale {
                                    "EKSPOR GAMBAR (UPSCALE)"
                                } else {
                                    "EKSPOR GAMBAR (PROSES)"
                                },
                                FontId::proportional(14.0),
                                Color32::from_rgb(100, 116, 139),
                            );
                        }
                    }
                });
            });

        // 4. CENTRAL VIEWPORT & PREVIEW CONTROLS DIRECTLY ABOVE IT
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(12, 15, 21))
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                // TOP PREVIEW CONTROLS STRIP
                egui::Frame::none()
                    .fill(Color32::from_rgb(18, 23, 33))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(32, 40, 58)))
                    .inner_margin(egui::Margin::symmetric(14.0, 7.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Mode:").font(FontId::proportional(12.0)).strong().color(Color32::from_rgb(160, 175, 195)));

                            if ui.selectable_label(self.canvas.view_mode == ViewMode::SplitSlider, RichText::new("Split Slider").font(FontId::proportional(12.0))).clicked() {
                                self.canvas.view_mode = ViewMode::SplitSlider;
                            }
                            if ui.selectable_label(self.canvas.view_mode == ViewMode::SideBySide, RichText::new("Side by Side").font(FontId::proportional(12.0))).clicked() {
                                self.canvas.view_mode = ViewMode::SideBySide;
                            }
                            if ui.selectable_label(self.canvas.view_mode == ViewMode::SingleOriginal, RichText::new("Asli").font(FontId::proportional(12.0))).clicked() {
                                self.canvas.view_mode = ViewMode::SingleOriginal;
                            }
                            if ui.selectable_label(self.canvas.view_mode == ViewMode::SingleUpscaled, RichText::new("Upscale").font(FontId::proportional(12.0))).clicked() {
                                self.canvas.view_mode = ViewMode::SingleUpscaled;
                            }

                            ui.separator();

                            ui.label(RichText::new("Zoom:").font(FontId::proportional(12.0)).strong().color(Color32::from_rgb(160, 175, 195)));
                            if ui.button(RichText::new("[-]").font(FontId::monospace(12.0))).clicked() {
                                self.canvas.zoom = (self.canvas.zoom / 1.25).max(0.15);
                            }

                            let zoom_pct = (self.canvas.zoom * 100.0).round() as u32;
                            ui.label(
                                RichText::new(format!("{}%", zoom_pct))
                                    .font(FontId::monospace(12.5))
                                    .color(Color32::from_rgb(56, 189, 248))
                                    .strong(),
                            );

                            if ui.button(RichText::new("[+]").font(FontId::monospace(12.0))).clicked() {
                                self.canvas.zoom = (self.canvas.zoom * 1.25).min(8.0);
                            }

                            if ui.button(RichText::new("Fit").font(FontId::proportional(12.0))).clicked() {
                                self.canvas.zoom = 1.0;
                                self.canvas.pan = Vec2::ZERO;
                            }

                            if ui.button(RichText::new("1:1").font(FontId::proportional(12.0))).clicked() {
                                let orig_w = self.canvas.before_dim[0] as f32;
                                let orig_h = self.canvas.before_dim[1] as f32;
                                if orig_w > 0.0 && orig_h > 0.0 {
                                    let available_w = ui.available_width().max(400.0);
                                    let available_h = ui.available_height().max(400.0);
                                    let fit_scale = (available_w / orig_w).min(available_h / orig_h) * 0.92;
                                    self.canvas.zoom = (1.0 / fit_scale).clamp(0.2, 8.0);
                                    self.canvas.pan = Vec2::ZERO;
                                }
                            }

                            if self.active_index.is_some() {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let preview_btn = egui::Button::new(
                                        RichText::new(if self.canvas.is_rendering_preview {
                                            "⏳ Merender Preview AI..."
                                        } else {
                                            "⚡ Render Preview AI"
                                        })
                                        .font(FontId::proportional(12.0))
                                        .color(Color32::WHITE)
                                        .strong(),
                                    )
                                    .fill(if self.canvas.is_rendering_preview {
                                        Color32::from_rgb(30, 58, 138)
                                    } else {
                                        Color32::from_rgb(37, 99, 235)
                                    })
                                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(96, 165, 250)))
                                    .min_size(Vec2::new(0.0, 28.0))
                                    .rounding(Rounding::same(5.0));

                                    if ui.add_enabled(!self.canvas.is_rendering_preview, preview_btn)
                                        .on_hover_text("Klik untuk merender pratinjau AI resolusi tinggi untuk gambar aktif")
                                        .clicked()
                                    {
                                        self.trigger_quick_preview();
                                    }
                                });
                            }
                        });
                    });

                let available = ui.available_size();
                self.canvas.last_canvas_size = available;
                let (response, painter) = ui.allocate_painter(available, egui::Sense::click_and_drag());
                let canvas_rect = response.rect;

                painter.rect_filled(canvas_rect, 0.0, Color32::from_rgb(12, 15, 21));

                if self.canvas.tex_before.is_none() {
                    let center = canvas_rect.center();
                    painter.text(
                        center - Vec2::new(0.0, 16.0),
                        egui::Align2::CENTER_CENTER,
                        "Tarik & Letakkan Gambar ke Sini",
                        FontId::proportional(18.0),
                        Color32::from_rgb(241, 245, 249),
                    );
                    painter.text(
                        center + Vec2::new(0.0, 16.0),
                        egui::Align2::CENTER_CENTER,
                        "atau klik tombol '+ Tambah Gambar' di bawah untuk memulai",
                        FontId::proportional(13.0),
                        Color32::from_rgb(148, 163, 184),
                    );
                } else if let Some(tex_before) = &self.canvas.tex_before {
                    let orig_w = self.canvas.before_dim[0] as f32;
                    let orig_h = self.canvas.before_dim[1] as f32;

                    let fit_scale = (canvas_rect.width() / orig_w).min(canvas_rect.height() / orig_h) * 0.92;
                    let current_scale = fit_scale * self.canvas.zoom;
                    let disp_w = orig_w * current_scale;
                    let disp_h = orig_h * current_scale;
                    let img_center = canvas_rect.center() + self.canvas.pan;
                    let img_rect = Rect::from_center_size(img_center, Vec2::new(disp_w, disp_h));

                    if response.dragged() && !self.canvas.is_dragging_split {
                        self.canvas.pan += response.drag_delta();
                    }

                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if response.hovered() && scroll.abs() > 0.1 {
                        let zoom_factor = (1.0 + scroll * 0.002).clamp(0.8, 1.25);
                        if let Some(mouse_pos) = ui.input(|i| i.pointer.hover_pos()) {
                            let mouse_rel = mouse_pos - img_center;
                            self.canvas.pan -= mouse_rel * (zoom_factor - 1.0);
                        }
                        self.canvas.zoom = (self.canvas.zoom * zoom_factor).clamp(0.15, 8.0);
                    }

                    // Compute centered crop box and normalized UV bounds
                    let crop_info = if self.selected_crop_ratio != CropRatio::None && orig_w > 0.0 && orig_h > 0.0 {
                        let (cx, cy, cw, ch) = compute_crop_box(
                            self.canvas.before_dim[0],
                            self.canvas.before_dim[1],
                            self.selected_crop_ratio,
                        );
                        let u_min = cx as f32 / orig_w;
                        let v_min = cy as f32 / orig_h;
                        let u_max = (cx + cw) as f32 / orig_w;
                        let v_max = (cy + ch) as f32 / orig_h;

                        let crop_min = Pos2::new(
                            img_rect.left() + u_min * img_rect.width(),
                            img_rect.top() + v_min * img_rect.height(),
                        );
                        let crop_max = Pos2::new(
                            img_rect.left() + u_max * img_rect.width(),
                            img_rect.top() + v_max * img_rect.height(),
                        );
                        let crop_rect = Rect::from_min_max(crop_min, crop_max);
                        Some((cx, cy, cw, ch, u_min, v_min, u_max, v_max, crop_rect))
                    } else {
                        None
                    };

                    let target_after_rect = crop_info.as_ref().map(|(_, _, _, _, _, _, _, _, r)| *r).unwrap_or(img_rect);

                    let draw_crop_hud = |painter: &egui::Painter, parent_rect: Rect, c_rect: Rect, ratio_label: &str, cw: u32, ch: u32| {
                        // 1. Dark overlay outside center-cropped area
                        let dark = Color32::from_black_alpha(205);
                        if c_rect.top() > parent_rect.top() {
                            painter.rect_filled(
                                Rect::from_min_max(parent_rect.min, Pos2::new(parent_rect.right(), c_rect.top())),
                                0.0,
                                dark,
                            );
                        }
                        if c_rect.bottom() < parent_rect.bottom() {
                            painter.rect_filled(
                                Rect::from_min_max(Pos2::new(parent_rect.left(), c_rect.bottom()), parent_rect.max),
                                0.0,
                                dark,
                            );
                        }
                        if c_rect.left() > parent_rect.left() {
                            painter.rect_filled(
                                Rect::from_min_max(Pos2::new(parent_rect.left(), c_rect.top()), Pos2::new(c_rect.left(), c_rect.bottom())),
                                0.0,
                                dark,
                            );
                        }
                        if c_rect.right() < parent_rect.right() {
                            painter.rect_filled(
                                Rect::from_min_max(Pos2::new(c_rect.right(), c_rect.top()), Pos2::new(parent_rect.right(), c_rect.bottom())),
                                0.0,
                                dark,
                            );
                        }

                        // 2. Crop frame border
                        painter.rect_stroke(
                            c_rect,
                            0.0,
                            Stroke::new(1.5_f32, Color32::from_rgb(56, 189, 248)),
                        );

                        // 3. Precision Corner Accents
                        let c_len = 16.0_f32.min(c_rect.width() / 4.0).min(c_rect.height() / 4.0);
                        let c_stroke = Stroke::new(2.5_f32, Color32::WHITE);
                        painter.line_segment([c_rect.left_top(), Pos2::new(c_rect.left() + c_len, c_rect.top())], c_stroke);
                        painter.line_segment([c_rect.left_top(), Pos2::new(c_rect.left(), c_rect.top() + c_len)], c_stroke);
                        painter.line_segment([c_rect.right_top(), Pos2::new(c_rect.right() - c_len, c_rect.top())], c_stroke);
                        painter.line_segment([c_rect.right_top(), Pos2::new(c_rect.right(), c_rect.top() + c_len)], c_stroke);
                        painter.line_segment([c_rect.left_bottom(), Pos2::new(c_rect.left() + c_len, c_rect.bottom())], c_stroke);
                        painter.line_segment([c_rect.left_bottom(), Pos2::new(c_rect.left(), c_rect.bottom() - c_len)], c_stroke);
                        painter.line_segment([c_rect.right_bottom(), Pos2::new(c_rect.right() - c_len, c_rect.bottom())], c_stroke);
                        painter.line_segment([c_rect.right_bottom(), Pos2::new(c_rect.right(), c_rect.bottom() - c_len)], c_stroke);

                        // 4. Rule of thirds grid
                        let grid_stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(35));
                        let x1 = c_rect.left() + c_rect.width() / 3.0;
                        let x2 = c_rect.left() + c_rect.width() * 2.0 / 3.0;
                        let y1 = c_rect.top() + c_rect.height() / 3.0;
                        let y2 = c_rect.top() + c_rect.height() * 2.0 / 3.0;
                        painter.line_segment([Pos2::new(x1, c_rect.top()), Pos2::new(x1, c_rect.bottom())], grid_stroke);
                        painter.line_segment([Pos2::new(x2, c_rect.top()), Pos2::new(x2, c_rect.bottom())], grid_stroke);
                        painter.line_segment([Pos2::new(c_rect.left(), y1), Pos2::new(c_rect.right(), y1)], grid_stroke);
                        painter.line_segment([Pos2::new(c_rect.left(), y2), Pos2::new(c_rect.right(), y2)], grid_stroke);

                        // 5. Center Reticle / Crosshair (Visual proof of exact center lock)
                        let center_pt = c_rect.center();
                        let ch_len = 8.0_f32;
                        let ch_stroke = Stroke::new(1.2_f32, Color32::from_rgb(56, 189, 248));
                        painter.line_segment([Pos2::new(center_pt.x - ch_len, center_pt.y), Pos2::new(center_pt.x + ch_len, center_pt.y)], ch_stroke);
                        painter.line_segment([Pos2::new(center_pt.x, center_pt.y - ch_len), Pos2::new(center_pt.x, center_pt.y + ch_len)], ch_stroke);
                        painter.circle_filled(center_pt, 2.0, Color32::WHITE);

                        // 6. Explicit Center Crop Badge Tag
                        let tag_str = format!("Crop {} (Tengah) • {}x{} px", ratio_label, cw, ch);
                        let tag_pos = Pos2::new(c_rect.left() + 6.0, c_rect.top() + 6.0);
                        let tag_rect = Rect::from_min_size(tag_pos, Vec2::new(tag_str.len() as f32 * 7.2 + 16.0, 22.0));
                        painter.rect_filled(tag_rect, 4.0, Color32::from_black_alpha(200));
                        painter.rect_stroke(tag_rect, 4.0, Stroke::new(1.0_f32, Color32::from_rgb(56, 189, 248)));
                        painter.text(
                            tag_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            tag_str,
                            FontId::monospace(10.5),
                            Color32::from_rgb(224, 231, 255),
                        );
                    };

                    match self.canvas.view_mode {
                        ViewMode::SplitSlider => {
                            let split_x = canvas_rect.left() + canvas_rect.width() * self.canvas.split_pos;
                            let _left_clip = Rect::from_min_max(canvas_rect.min, Pos2::new(split_x, canvas_rect.max.y));
                            let right_clip = Rect::from_min_max(Pos2::new(split_x, canvas_rect.min.y), canvas_rect.max);

                            // Base image: original image
                            painter.image(
                                tex_before.id(),
                                img_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );

                            // Right side: Real AI Upscale (drawn onto target_after_rect: centered crop_rect if cropped, else img_rect)
                            if let Some(tex_after) = &self.canvas.tex_after {
                                if self.remove_bg {
                                    draw_checkerboard(&painter.with_clip_rect(right_clip), target_after_rect);
                                }
                                painter.with_clip_rect(right_clip).image(
                                    tex_after.id(),
                                    target_after_rect,
                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                let badge_y = target_after_rect.center().y.clamp(canvas_rect.top() + 40.0, canvas_rect.bottom() - 40.0);
                                let badge_rect = Rect::from_center_size(
                                    Pos2::new(((split_x + canvas_rect.right()) / 2.0).clamp(canvas_rect.left() + 120.0, canvas_rect.right() - 120.0), badge_y),
                                    Vec2::new(230.0, 36.0),
                                );
                                let is_hover_badge = response.hover_pos().map_or(false, |p| badge_rect.contains(p));
                                if is_hover_badge && !self.canvas.is_rendering_preview {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    if response.clicked() {
                                        self.trigger_quick_preview();
                                    }
                                }

                                let badge_bg = if is_hover_badge && !self.canvas.is_rendering_preview {
                                    Color32::from_rgb(30, 58, 138)
                                } else {
                                    Color32::from_black_alpha(220)
                                };

                                painter.with_clip_rect(right_clip).rect_filled(badge_rect, 18.0, badge_bg);
                                painter.with_clip_rect(right_clip).rect_stroke(badge_rect, 18.0, Stroke::new(1.2_f32, Color32::from_rgb(56, 189, 248)));
                                let status_label = if self.canvas.is_rendering_preview {
                                    "⏳ Merender Preview AI..."
                                } else {
                                    "⚡ Klik untuk Render Preview AI"
                                };
                                painter.with_clip_rect(right_clip).text(
                                    badge_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    status_label,
                                    FontId::proportional(12.0),
                                    Color32::from_rgb(224, 231, 255),
                                );
                            }

                            // Split vertical dividing line
                            painter.line_segment(
                                [Pos2::new(split_x, canvas_rect.top()), Pos2::new(split_x, canvas_rect.bottom())],
                                Stroke::new(2.0_f32, Color32::from_rgb(56, 189, 248)),
                            );

                            let handle_center = Pos2::new(split_x, canvas_rect.center().y);
                            painter.circle_filled(handle_center, 15.0, Color32::from_rgb(15, 23, 42));
                            painter.circle_stroke(handle_center, 15.0, Stroke::new(2.0_f32, Color32::from_rgb(56, 189, 248)));
                            painter.text(handle_center, egui::Align2::CENTER_CENTER, "< >", FontId::monospace(11.0), Color32::WHITE);

                            let split_line_rect = Rect::from_min_max(
                                Pos2::new(split_x - 14.0, canvas_rect.top()),
                                Pos2::new(split_x + 14.0, canvas_rect.bottom()),
                            );

                            let is_hover_split = response.hover_pos().map_or(false, |p| split_line_rect.contains(p));
                            if is_hover_split || self.canvas.is_dragging_split {
                                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            }

                            if response.drag_started() && is_hover_split {
                                self.canvas.is_dragging_split = true;
                            }
                            if self.canvas.is_dragging_split {
                                if ui.input(|i| i.pointer.primary_down()) {
                                    if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                                        self.canvas.split_pos = ((pos.x - canvas_rect.left()) / canvas_rect.width()).clamp(0.05, 0.95);
                                    }
                                } else {
                                    self.canvas.is_dragging_split = false;
                                }
                            }

                            // Draw Crop HUD overlay if crop active
                            if let Some((_, _, cw, ch, _, _, _, _, crop_rect)) = crop_info {
                                draw_crop_hud(&painter, img_rect, crop_rect, self.selected_crop_ratio.label(), cw, ch);
                            }

                            // Corner labels
                            let b1 = Rect::from_min_size(Pos2::new(canvas_rect.left() + 14.0, canvas_rect.top() + 14.0), Vec2::new(120.0, 26.0));
                            painter.rect_filled(b1, 13.0, Color32::from_black_alpha(200));
                            painter.text(b1.center(), egui::Align2::CENTER_CENTER, "ORIGINAL (1x)", FontId::proportional(11.5), Color32::WHITE);

                            let b2 = Rect::from_min_size(Pos2::new(canvas_rect.right() - 165.0, canvas_rect.top() + 14.0), Vec2::new(150.0, 26.0));
                            painter.rect_filled(b2, 13.0, Color32::from_black_alpha(200));
                            painter.text(
                                b2.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("AI UPSCALE ({:.1}x)", self.selected_scale),
                                FontId::proportional(11.5),
                                Color32::from_rgb(56, 189, 248),
                            );
                        }
                        ViewMode::SideBySide => {
                            let half_w = canvas_rect.width() / 2.0;
                            let left_rect = Rect::from_min_size(canvas_rect.min, Vec2::new(half_w, canvas_rect.height()));
                            let right_rect = Rect::from_min_size(Pos2::new(canvas_rect.min.x + half_w, canvas_rect.min.y), Vec2::new(half_w, canvas_rect.height()));

                            let l_center = left_rect.center() + self.canvas.pan;
                            let l_img_rect = Rect::from_center_size(l_center, Vec2::new(disp_w * 0.5, disp_h * 0.5));
                            painter.with_clip_rect(left_rect).image(
                                tex_before.id(),
                                l_img_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );

                            let r_center = right_rect.center() + self.canvas.pan;
                            let r_img_rect = Rect::from_center_size(r_center, Vec2::new(disp_w * 0.5, disp_h * 0.5));
                            painter.with_clip_rect(right_rect).image(
                                tex_before.id(),
                                r_img_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );

                            let r_target_rect = if let Some((_, _, _, _, u_min, v_min, u_max, v_max, _)) = crop_info {
                                Rect::from_min_max(
                                    Pos2::new(r_img_rect.left() + u_min * r_img_rect.width(), r_img_rect.top() + v_min * r_img_rect.height()),
                                    Pos2::new(r_img_rect.left() + u_max * r_img_rect.width(), r_img_rect.top() + v_max * r_img_rect.height()),
                                )
                            } else {
                                r_img_rect
                            };

                            if let Some(tex_after) = &self.canvas.tex_after {
                                if self.remove_bg {
                                    draw_checkerboard(&painter.with_clip_rect(right_rect), r_target_rect);
                                }
                                painter.with_clip_rect(right_rect).image(
                                    tex_after.id(),
                                    r_target_rect,
                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }

                            if let Some((_, _, cw, ch, u_min, v_min, u_max, v_max, _)) = crop_info {
                                let l_c_rect = Rect::from_min_max(
                                    Pos2::new(l_img_rect.left() + u_min * l_img_rect.width(), l_img_rect.top() + v_min * l_img_rect.height()),
                                    Pos2::new(l_img_rect.left() + u_max * l_img_rect.width(), l_img_rect.top() + v_max * l_img_rect.height()),
                                );
                                let r_c_rect = r_target_rect;
                                let l_painter = painter.with_clip_rect(left_rect);
                                draw_crop_hud(&l_painter, l_img_rect, l_c_rect, self.selected_crop_ratio.label(), cw, ch);
                                let r_painter = painter.with_clip_rect(right_rect);
                                draw_crop_hud(&r_painter, r_img_rect, r_c_rect, self.selected_crop_ratio.label(), cw, ch);
                            }

                            painter.line_segment(
                                [Pos2::new(canvas_rect.min.x + half_w, canvas_rect.top()), Pos2::new(canvas_rect.min.x + half_w, canvas_rect.bottom())],
                                Stroke::new(1.5_f32, Color32::from_rgb(40, 50, 72)),
                            );
                        }
                        ViewMode::SingleOriginal => {
                            painter.image(
                                tex_before.id(),
                                img_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            if let Some((_, _, cw, ch, _, _, _, _, crop_rect)) = crop_info {
                                draw_crop_hud(&painter, img_rect, crop_rect, self.selected_crop_ratio.label(), cw, ch);
                            }
                        }
                        ViewMode::SingleUpscaled => {
                            if let Some(tex_after) = &self.canvas.tex_after {
                                if self.remove_bg {
                                    draw_checkerboard(&painter, target_after_rect);
                                }
                                painter.image(
                                    tex_after.id(),
                                    target_after_rect,
                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                if let Some((_, _, cw, ch, _, _, _, _, crop_rect)) = crop_info {
                                    draw_crop_hud(&painter, crop_rect, crop_rect, self.selected_crop_ratio.label(), cw, ch);
                                }
                            } else {
                                painter.image(
                                    tex_before.id(),
                                    img_rect,
                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                if let Some((_, _, cw, ch, _, _, _, _, crop_rect)) = crop_info {
                                    draw_crop_hud(&painter, img_rect, crop_rect, self.selected_crop_ratio.label(), cw, ch);
                                }
                            }
                        }
                    }
                }
            });

        // 5. POP-UP MODAL WINDOW: KONFIGURASI EKSPOR & SUFFIX
        if self.show_export_dialog {
            let screen_rect = ctx.screen_rect();
            ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("modal_backdrop")))
                .rect_filled(screen_rect, 0.0, Color32::from_black_alpha(200));

            egui::Window::new("Konfigurasi Ekspor & Suffix Nama File")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(470.0)
                .order(egui::Order::Foreground)
                .frame(
                    egui::Frame::none()
                        .fill(Color32::from_rgb(22, 28, 40))
                        .stroke(Stroke::new(1.5_f32, Color32::from_rgb(56, 189, 248)))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(egui::Margin::same(18.0)),
                )
                .show(ctx, |ui| {
                    let selected_count = self.queue.iter().filter(|i| i.selected).count();
                    let model_name = MODELS.get(self.selected_model_idx).map(|m| m.name).unwrap_or("Model");

                    ui.label(
                        RichText::new("Pengaturan Ekspor & Suffix")
                            .font(FontId::proportional(15.0))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} gambar terpilih • Model: {} • Resolusi: {} DPI",
                            selected_count, model_name, self.dpi
                        ))
                        .font(FontId::proportional(11.5))
                        .color(Color32::from_rgb(160, 175, 195)),
                    );

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // A. Suffix Section
                    ui.label(
                        RichText::new("Akhiran Nama File (Suffix):")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("Format otomatis: _[NamaModel]_[Skala]x (dapat diedit)")
                            .font(FontId::proportional(11.0))
                            .color(Color32::from_rgb(160, 175, 195)),
                    );
                    ui.add_space(3.0);

                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.export_suffix)
                                .desired_width(330.0)
                                .font(FontId::monospace(12.0)),
                        );
                        if ui.button(RichText::new("Reset").font(FontId::proportional(12.0))).clicked() {
                            self.export_suffix = self.default_suffix();
                        }
                    });

                    // Live Filename Preview
                    let sample_path = self
                        .queue
                        .iter()
                        .find(|i| i.selected)
                        .map(|i| i.path.as_path())
                        .unwrap_or(Path::new("gambar_sample.jpg"));
                    let stem = sample_path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy();
                    let ext = self.output_format.effective_extension(sample_path, self.remove_bg);
                    let mut sfx_display = self.export_suffix.trim().to_string();
                    if !sfx_display.is_empty() && !sfx_display.starts_with('_') && !sfx_display.starts_with('-') {
                        sfx_display = format!("_{}", sfx_display);
                    }

                    ui.add_space(4.0);
                    egui::Frame::none()
                        .fill(Color32::from_rgb(14, 18, 26))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Contoh Nama:")
                                        .font(FontId::proportional(11.5))
                                        .color(Color32::from_rgb(160, 175, 195)),
                                );
                                ui.label(
                                    RichText::new(format!("{}{}.{}", stem, sfx_display, ext))
                                        .font(FontId::monospace(11.5))
                                        .color(Color32::from_rgb(74, 222, 128))
                                        .strong(),
                                );
                            });
                        });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // B. Format Output Section
                    ui.label(
                        RichText::new("Format Output:")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(3.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.radio_value(&mut self.output_format, OutputFormat::SameAsInput, "Sama Seperti Asli");
                        ui.radio_value(&mut self.output_format, OutputFormat::Png, "PNG");
                        ui.radio_value(&mut self.output_format, OutputFormat::Jpg, "JPG");
                        ui.radio_value(&mut self.output_format, OutputFormat::Webp, "WEBP");
                        ui.radio_value(&mut self.output_format, OutputFormat::Psd, "PSD (Layer Mask)");
                    });

                    if self.remove_bg && (self.output_format == OutputFormat::Jpg || (self.output_format == OutputFormat::SameAsInput && self.output_format.extension_for_path(sample_path) == "jpg")) {
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("Catatan: Hapus Background otomatis disimpan sebagai PNG agar transparansi terjaga.")
                                .font(FontId::proportional(10.5))
                                .color(Color32::from_rgb(56, 189, 248)),
                        );
                    }

                    ui.add_space(4.0);
                    if ui
                        .checkbox(
                            &mut self.smart_compress,
                            RichText::new("Kompresi Pintar (Ala TinyPNG — hemat hingga 70% tanpa terlihat bedanya)")
                                .font(FontId::proportional(11.5))
                                .strong()
                                .color(Color32::from_rgb(74, 222, 128)),
                        )
                        .changed()
                    {
                        if self.smart_compress && self.output_quality > 88 {
                            self.output_quality = 88;
                        } else if !self.smart_compress && self.output_quality == 88 {
                            self.output_quality = 95;
                        }
                    }

                    if self.output_format != OutputFormat::Psd && (self.output_format != OutputFormat::Png || self.smart_compress) {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Kualitas Kompresi:").font(FontId::proportional(12.0)));
                            ui.add(egui::Slider::new(&mut self.output_quality, 50..=100).suffix("%"));
                        });
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // C. Output Folder Destination
                    ui.label(
                        RichText::new("Lokasi Penyimpanan:")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(3.0);
                    ui.radio_value(&mut self.use_custom_output_dir, false, "Folder yang sama dengan gambar asli");
                    ui.radio_value(&mut self.use_custom_output_dir, true, "Simpan di folder khusus");

                    if self.use_custom_output_dir {
                        ui.add_space(3.0);
                        ui.horizontal(|ui| {
                            let text = self
                                .custom_output_dir
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| "Belum dipilih...".to_string());
                            ui.add(egui::Label::new(RichText::new(&text).font(FontId::proportional(11.5)).color(Color32::LIGHT_GRAY)).truncate());
                            if ui.button(RichText::new("Pilih Folder...").font(FontId::proportional(11.5))).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    self.custom_output_dir = Some(dir);
                                }
                            }
                        });
                    }

                    ui.add_space(14.0);

                    // Action Buttons
                    ui.horizontal(|ui| {
                        if ui
                            .button(
                                RichText::new("Batal")
                                    .font(FontId::proportional(12.5))
                                    .color(Color32::from_rgb(203, 213, 225)),
                            )
                            .clicked()
                        {
                            self.show_export_dialog = false;
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let btn = egui::Button::new(
                                RichText::new(if self.process_mode == ProcessMode::Upscale {
                                    "Mulai Upscale"
                                } else {
                                    "Mulai Proses"
                                })
                                    .font(FontId::proportional(13.0))
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(37, 99, 235))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(96, 165, 250)))
                            .min_size(Vec2::new(140.0, 34.0))
                            .rounding(Rounding::same(6.0));

                            if ui.add(btn).clicked() {
                                self.show_export_dialog = false;
                                self.start_processing();
                            }
                        });
                    });
                });
        }

        // 6. POP-UP MODAL WINDOW: TENTANG / ABOUT
        if self.show_about_dialog {
            let screen_rect = ctx.screen_rect();
            ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("about_backdrop")))
                .rect_filled(screen_rect, 0.0, Color32::from_black_alpha(200));

            egui::Window::new("Tentang AetherScale Studio")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(470.0)
                .order(egui::Order::Foreground)
                .frame(
                    egui::Frame::none()
                        .fill(Color32::from_rgb(22, 28, 40))
                        .stroke(Stroke::new(1.5_f32, Color32::from_rgb(56, 189, 248)))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(egui::Margin::same(18.0)),
                )
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(concat!("AetherScale Studio v", env!("CARGO_PKG_VERSION")))
                            .font(FontId::proportional(16.0))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("Native Windows AI Image Upscaler, Background Remover & Converter (Vulkan + DirectML ONNX)")
                            .font(FontId::proportional(11.5))
                            .color(Color32::from_rgb(160, 175, 195)),
                    );

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    ui.label(
                        RichText::new("Referensi & Repository Model:")
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("• AetherScale Repo:").font(FontId::proportional(11.5)));
                        ui.hyperlink_to(
                            "github.com/bestattraction/aetherscale",
                            "https://github.com/bestattraction/aetherscale",
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("• WinkyUpscaler-2 (Fast & Detailed):").font(FontId::proportional(11.5)));
                        ui.hyperlink_to(
                            "github.com/zyromay/WinkyUpscaler-2",
                            "https://github.com/zyromay/WinkyUpscaler-2",
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("• Winky App & Arsitektur:").font(FontId::proportional(11.5)));
                        ui.hyperlink_to(
                            "github.com/zyromay/Winky",
                            "https://github.com/zyromay/Winky",
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("• LocalSR (4xHFA2k, BiRefNet & RealPLKSR):").font(FontId::proportional(11.5)));
                        ui.hyperlink_to(
                            "github.com/HerRei/local-upscale",
                            "https://github.com/HerRei/local-upscale",
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("• BiRefNet-lite ONNX (rembg):").font(FontId::proportional(11.5)));
                        ui.hyperlink_to(
                            "github.com/danielgatis/rembg",
                            "https://github.com/danielgatis/rembg",
                        );
                    });

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        let chk_btn = egui::Button::new(
                            RichText::new(if self.is_checking_update {
                                "Mengecek update..."
                            } else {
                                "Cek Update (Sesuai OS/Arsitektur)"
                            })
                            .font(FontId::proportional(11.5))
                            .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(37, 99, 235))
                        .rounding(Rounding::same(5.0));

                        if ui.add_enabled(!self.is_checking_update, chk_btn).clicked() {
                            self.trigger_update_check();
                        }

                        if let Some(url) = &self.update_download_url {
                            let ver_lbl = self.update_version.as_deref().unwrap_or("Baru");
                            let dl_upd = egui::Button::new(
                                RichText::new(format!("⬇ Unduh {}", ver_lbl))
                                    .font(FontId::proportional(11.5))
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(13, 148, 136))
                            .rounding(Rounding::same(5.0));
                            if ui.add(dl_upd).clicked() {
                                let _ = open::that(url);
                            }
                        }
                    });

                    if let Some(st) = &self.update_status {
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new(st)
                                .font(FontId::proportional(11.0))
                                .color(Color32::from_rgb(56, 189, 248)),
                        );
                    }

                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(
                                RichText::new("Tutup")
                                    .font(FontId::proportional(12.5))
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .clicked()
                        {
                            self.show_about_dialog = false;
                        }
                    });
                });
        }

        // Drag and drop handler
        if !ctx.input(|i| i.raw.dropped_files.is_empty()) {
            let dropped = ctx.input(|i| i.raw.dropped_files.clone());
            for f in dropped {
                if let Some(path) = f.path {
                    self.add_file(path, ctx);
                }
            }
        }

        // Restore maximized / fullscreen after window is created (avoids Windows winit inner_size+maximized bug)
        if self.startup_frames < 4 {
            if self.startup_frames == 1 {
                if self.pending_restore_fullscreen {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    self.pending_restore_fullscreen = false;
                } else if self.pending_restore_maximized {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                    self.pending_restore_maximized = false;
                }
            }
            self.startup_frames += 1;
            ctx.request_repaint();
        } else {
            // Track window maximized / fullscreen / size and persist settings when changed
            ctx.input(|i| {
                let vp = i.viewport();
                if let Some(max) = vp.maximized {
                    self.win_maximized = max;
                }
                if let Some(fs) = vp.fullscreen {
                    self.win_fullscreen = fs;
                }
                if !self.win_maximized && !self.win_fullscreen {
                    if let Some(rect) = vp.inner_rect {
                        if rect.width() >= 640.0 && rect.height() >= 480.0 {
                            self.win_w = rect.width();
                            self.win_h = rect.height();
                        }
                    }
                }
            });
        }

        let cur = self.current_settings();
        if cur != self.last_saved_settings {
            cur.save();
            self.last_saved_settings = cur;
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.current_settings().save();
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    let icon_bytes = include_bytes!("../../app_icon.png");
    let image = image::load_from_memory(icon_bytes).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    Some(egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let settings = AppSettings::load();

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([settings.win_w, settings.win_h])
        .with_min_inner_size([1080.0, 680.0])
        .with_title("Aether Upscaler — NCNN Vulkan Studio (AMD Radeon Edition)");

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Aether Upscaler",
        native_options,
        Box::new(move |cc| Ok(Box::new(AetherScaleApp::new(cc, settings)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_crop_box_strictly_centered() {
        let test_dims = [
            (1920, 1080),
            (1080, 1920),
            (1000, 1000),
            (3840, 2160),
            (1921, 1081),
            (500, 1500),
            (2560, 1440),
        ];

        let ratios = [
            CropRatio::R1x1,
            CropRatio::R1x2,
            CropRatio::R16x9,
            CropRatio::R9x16,
            CropRatio::R2x1,
        ];

        for &(orig_w, orig_h) in &test_dims {
            for &r in &ratios {
                let (cx, cy, cw, ch) = compute_crop_box(orig_w, orig_h, r);
                assert!(cw <= orig_w, "cw ({}) > orig_w ({})", cw, orig_w);
                assert!(ch <= orig_h, "ch ({}) > orig_h ({})", ch, orig_h);
                assert!(cx + cw <= orig_w, "cx + cw ({}) > orig_w ({})", cx + cw, orig_w);
                assert!(cy + ch <= orig_h, "cy + ch ({}) > orig_h ({})", cy + ch, orig_h);

                let left_margin = cx;
                let right_margin = orig_w - (cx + cw);
                let top_margin = cy;
                let bottom_margin = orig_h - (cy + ch);

                let diff_x = (left_margin as i32 - right_margin as i32).abs();
                let diff_y = (top_margin as i32 - bottom_margin as i32).abs();

                assert!(
                    diff_x <= 1,
                    "Horizontal margin not centered for {}x{} {:?}: left={}, right={}",
                    orig_w, orig_h, r, left_margin, right_margin
                );
                assert!(
                    diff_y <= 1,
                    "Vertical margin not centered for {}x{} {:?}: top={}, bottom={}",
                    orig_w, orig_h, r, top_margin, bottom_margin
                );
            }
        }
    }

    #[test]
    fn test_settings_roundtrip() {
        let original = AppSettings {
            process_mode: ProcessMode::ConvertCompress,
            remove_bg: true,
            bg_model: BgModel::Full,
            selected_model_idx: 2,
            selected_scale: 2.0,
            selected_crop_ratio: CropRatio::R16x9,
            lock_aspect_ratio: false,
            dpi: 300,
            output_format: OutputFormat::Webp,
            output_quality: 88,
            smart_compress: true,
            use_custom_output_dir: true,
            custom_output_dir: Some(PathBuf::from(r"D:\Exports\Upscaled")),
            view_mode: ViewMode::SideBySide,
            maximized: true,
            fullscreen: false,
            win_w: 1440.0,
            win_h: 900.0,
        };
        let serialized = original.to_config_string();
        let parsed = AppSettings::from_config_str(&serialized);
        assert_eq!(original, parsed);
    }

    #[test]
    fn test_smart_png_compression_reduces_size() {
        let mut rgba = image::RgbaImage::new(128, 128);
        for y in 0..128 {
            for x in 0..128 {
                let r = ((x * 2) % 256) as u8;
                let g = ((y * 2) % 256) as u8;
                let b = (((x + y) * 3) % 256) as u8;
                rgba.put_pixel(x, y, image::Rgba([r, g, b, 255]));
            }
        }
        let std_path = std::env::temp_dir().join("aether_test_std.png");
        let smart_path = std::env::temp_dir().join("aether_test_smart.png");
        image::DynamicImage::ImageRgba8(rgba.clone())
            .save_with_format(&std_path, image::ImageFormat::Png)
            .expect("standard png save");
        save_smart_png(&rgba, &smart_path, 90).expect("smart png save");

        let std_size = std::fs::metadata(&std_path).unwrap().len();
        let smart_size = std::fs::metadata(&smart_path).unwrap().len();
        let _ = std::fs::remove_file(&std_path);
        let _ = std::fs::remove_file(&smart_path);

        assert!(smart_size > 0 && smart_size < std_size, "smart={} should be < std={}", smart_size, std_size);
    }
}
