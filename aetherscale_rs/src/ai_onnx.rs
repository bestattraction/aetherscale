use image::{imageops::FilterType, DynamicImage, GrayImage, Luma, Rgba, RgbaImage};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

static ORT_ENV: OnceLock<Arc<Environment>> = OnceLock::new();
static SESSION_CACHE: OnceLock<Mutex<HashMap<(PathBuf, bool), Arc<Mutex<Session>>>>> = OnceLock::new();

fn find_ort_dll() -> Option<PathBuf> {
    #[cfg(windows)]
    let lib_name = "onnxruntime.dll";
    #[cfg(not(windows))]
    let lib_name = "libonnxruntime.so";

    let candidates = [
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(lib_name)))
            .unwrap_or_default(),
        PathBuf::from(lib_name),
        PathBuf::from("..").join(lib_name),
        PathBuf::from("../..").join(lib_name),
        PathBuf::from("bin").join(lib_name),
        PathBuf::from("../bin").join(lib_name),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn get_env() -> Result<Arc<Environment>, String> {
    if let Some(env) = ORT_ENV.get() {
        return Ok(Arc::clone(env));
    }
    let builder = if let Some(dll_path) = find_ort_dll() {
        ort::init_from(&dll_path)
            .map_err(|e| format!("Gagal memuat {}: {}", dll_path.display(), e))?
    } else {
        ort::init()
    };
    let env = builder
        .with_name("AetherScale Studio")
        .build()
        .map_err(|e| format!("Gagal inisialisasi ONNX Runtime: {}", e))?;
    let arc_env = Arc::new(env);
    let _ = ORT_ENV.set(Arc::clone(&arc_env));
    Ok(arc_env)
}

fn get_or_load_session(model_path: &Path, force_cpu: bool) -> Result<(Arc<Mutex<Session>>, bool), String> {
    let cache = SESSION_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (model_path.to_path_buf(), force_cpu);
    {
        let guard = cache.lock().map_err(|_| "Session cache lock poisoned".to_string())?;
        if let Some(sess) = guard.get(&key) {
            return Ok((Arc::clone(sess), !force_cpu));
        }
    }

    if !model_path.exists() {
        return Err(format!("Model ONNX tidak ditemukan: {}", model_path.display()));
    }

    let env = get_env()?;

    let mut used_dml = false;
    #[cfg(windows)]
    let session = if !force_cpu {
        let dml_attempt = (|| -> Result<Session, String> {
            let b = Session::builder(&env).map_err(|e| e.to_string())?;
            let mut b = b
                .with_execution_providers([ort::ep::DirectML::default().build()])
                .map_err(|e| e.to_string())?;
            b.commit_from_file(model_path).map_err(|e| e.to_string())
        })();
        match dml_attempt {
            Ok(s) => {
                used_dml = true;
                s
            }
            Err(_) => {
                let mut b = Session::builder(&env).map_err(|e| format!("Gagal membuat session ONNX: {}", e))?;
                b.commit_from_file(model_path)
                    .map_err(|e| format!("Gagal memuat model ONNX {}: {}", model_path.display(), e))?
            }
        }
    } else {
        let mut b = Session::builder(&env).map_err(|e| format!("Gagal membuat session ONNX: {}", e))?;
        b.commit_from_file(model_path)
            .map_err(|e| format!("Gagal memuat model ONNX {}: {}", model_path.display(), e))?
    };

    #[cfg(not(windows))]
    let session = {
        let _ = force_cpu;
        let mut b = Session::builder(&env).map_err(|e| format!("Gagal membuat session ONNX: {}", e))?;
        b.commit_from_file(model_path)
            .map_err(|e| format!("Gagal memuat model ONNX {}: {}", model_path.display(), e))?
    };

    let arc_sess = Arc::new(Mutex::new(session));
    let mut guard = cache.lock().map_err(|_| "Session cache lock poisoned".to_string())?;
    guard.insert(key, Arc::clone(&arc_sess));
    Ok((arc_sess, used_dml))
}

/// Upscale an image 4x using WinkyUpscaler-2 ONNX (tiled 384x384 with 32px overlap padding,
/// ensuring even input dimensions per WinkyNet ONNX requirement).
pub fn upscale_winky_onnx<F>(
    model_path: &Path,
    img: &DynamicImage,
    mut on_progress: F,
) -> Result<DynamicImage, String>
where
    F: FnMut(f32),
{
    match upscale_winky_onnx_impl(model_path, img, false, &mut on_progress) {
        Ok(res) => Ok(res),
        Err(_) => upscale_winky_onnx_impl(model_path, img, true, &mut on_progress),
    }
}

fn upscale_winky_onnx_impl<F>(
    model_path: &Path,
    img: &DynamicImage,
    force_cpu: bool,
    on_progress: &mut F,
) -> Result<DynamicImage, String>
where
    F: FnMut(f32),
{
    let (sess_arc, _) = get_or_load_session(model_path, force_cpu)?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("Dimensi gambar tidak valid".to_string());
    }

    let has_alpha = rgba.pixels().any(|p| p[3] < 255);
    let out_w = w * 4;
    let out_h = h * 4;
    let mut out_rgba = RgbaImage::new(out_w, out_h);

    // Pre-upscale alpha if present
    let upscaled_alpha = if has_alpha {
        let mut alpha_gray = GrayImage::new(w, h);
        for (x, y, px) in rgba.enumerate_pixels() {
            alpha_gray.put_pixel(x, y, Luma([px[3]]));
        }
        Some(image::imageops::resize(&alpha_gray, out_w, out_h, FilterType::CatmullRom))
    } else {
        None
    };

    let tile: u32 = 384;
    let pad: u32 = 32;
    let tiles_y = (h + tile - 1) / tile;
    let tiles_x = (w + tile - 1) / tile;
    let total_tiles = (tiles_x * tiles_y).max(1) as f32;
    let mut done_tiles = 0u32;

    let mut session = sess_arc.lock().map_err(|_| "ONNX session lock poisoned".to_string())?;

    for ty in 0..tiles_y {
        let y = ty * tile;
        let y1 = (y + tile).min(h);
        let y0 = y.saturating_sub(pad);
        let y_end = (y1 + pad).min(h);
        let raw_th = y_end - y0;
        let even_th = raw_th + (raw_th % 2);

        for tx_idx in 0..tiles_x {
            let x = tx_idx * tile;
            let x1 = (x + tile).min(w);
            let x0 = x.saturating_sub(pad);
            let x_end = (x1 + pad).min(w);
            let raw_tw = x_end - x0;
            let even_tw = raw_tw + (raw_tw % 2);

            let th = even_th as usize;
            let tw = even_tw as usize;
            let plane_len = th * tw;
            let mut input_data = vec![0.0f32; 3 * plane_len];

            for py in 0..even_th {
                let sy = (y0 + py).min(y_end - 1);
                for px_i in 0..even_tw {
                    let sx = (x0 + px_i).min(x_end - 1);
                    let p = rgba.get_pixel(sx, sy);
                    let off = (py as usize) * tw + (px_i as usize);
                    input_data[off] = (p[0] as f32) / 255.0;
                    input_data[plane_len + off] = (p[1] as f32) / 255.0;
                    input_data[2 * plane_len + off] = (p[2] as f32) / 255.0;
                }
            }

            let tensor = Tensor::from_array(([1usize, 3, th, tw], input_data))
                .map_err(|e| format!("Gagal membuat tensor input ONNX: {}", e))?;
            let outputs = session
                .run(ort::inputs![tensor])
                .map_err(|e| format!("Gagal menjalankan inferensi WinkyNet ONNX: {}", e))?;

            let (out_shape, out_slice) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Gagal membaca output tensor ONNX: {}", e))?;

            if out_shape.len() != 4 {
                return Err(format!("Bentuk output ONNX tidak sesuai: {:?}", out_shape));
            }
            let oh = out_shape[2] as usize;
            let ow = out_shape[3] as usize;
            let out_plane = oh * ow;

            let crop_x0 = ((x - x0) * 4) as usize;
            let crop_y0 = ((y - y0) * 4) as usize;
            let copy_w = ((x1 - x) * 4) as usize;
            let copy_h = ((y1 - y) * 4) as usize;

            for dy in 0..copy_h {
                let sy = crop_y0 + dy;
                let dst_y = (y * 4) + dy as u32;
                for dx in 0..copy_w {
                    let sx = crop_x0 + dx;
                    let dst_x = (x * 4) + dx as u32;
                    let idx = sy * ow + sx;
                    let r = (out_slice[idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let g = (out_slice[out_plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let b = (out_slice[2 * out_plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let a = upscaled_alpha
                        .as_ref()
                        .map(|am| am.get_pixel(dst_x, dst_y)[0])
                        .unwrap_or(255);
                    out_rgba.put_pixel(dst_x, dst_y, Rgba([r, g, b, a]));
                }
            }

            done_tiles += 1;
            on_progress((done_tiles as f32 / total_tiles) * 100.0);
        }
    }

    Ok(DynamicImage::ImageRgba8(out_rgba))
}

/// Remove background using BiRefNet-lite ONNX (1024x1024 ImageNet-normalized RGB).
/// Returns `(cutout_rgba, alpha_mask_gray)` at the input image's exact dimensions.
pub fn remove_background_onnx(
    model_path: &Path,
    img: &DynamicImage,
) -> Result<(RgbaImage, GrayImage), String> {
    match remove_background_onnx_impl(model_path, img, false) {
        Ok(res) => Ok(res),
        Err(_) => remove_background_onnx_impl(model_path, img, true),
    }
}

fn remove_background_onnx_impl(
    model_path: &Path,
    img: &DynamicImage,
    force_cpu: bool,
) -> Result<(RgbaImage, GrayImage), String> {
    let (sess_arc, _) = get_or_load_session(model_path, force_cpu)?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("Dimensi gambar tidak valid".to_string());
    }

    let resized = image::imageops::resize(&rgba, 1024, 1024, FilterType::Triangle);
    let side = 1024usize;
    let plane = side * side;
    let mut input_data = vec![0.0f32; 3 * plane];

    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];

    for (idx, px) in resized.pixels().enumerate() {
        let r = (px[0] as f32 / 255.0 - MEAN[0]) / STD[0];
        let g = (px[1] as f32 / 255.0 - MEAN[1]) / STD[1];
        let b = (px[2] as f32 / 255.0 - MEAN[2]) / STD[2];
        input_data[idx] = r;
        input_data[plane + idx] = g;
        input_data[2 * plane + idx] = b;
    }

    let mut session = sess_arc.lock().map_err(|_| "ONNX session lock poisoned".to_string())?;
    let tensor = Tensor::from_array(([1usize, 3, side, side], input_data))
        .map_err(|e| format!("Gagal membuat tensor BiRefNet: {}", e))?;
    let outputs = session
        .run(ort::inputs![tensor])
        .map_err(|e| format!("Gagal menjalankan BiRefNet ONNX: {}", e))?;

    // BiRefNet exports may output multiple refinement maps; the last output is the final mask
    let out_idx = outputs.len().saturating_sub(1);
    let (out_shape, out_slice) = outputs[out_idx]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Gagal membaca output mask BiRefNet: {}", e))?;

    if out_slice.len() < plane {
        return Err(format!("Ukuran mask BiRefNet tidak sesuai: {:?}", out_shape));
    }

    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for &v in &out_slice[..plane] {
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    let needs_sigmoid = min_v < 0.0 || max_v > 1.0;

    let mut mask_1024 = GrayImage::new(side as u32, side as u32);
    for (idx, px) in mask_1024.pixels_mut().enumerate() {
        let raw = out_slice[idx];
        let prob = if needs_sigmoid {
            1.0 / (1.0 + (-raw).exp())
        } else {
            raw
        };
        px[0] = (prob.clamp(0.0, 1.0) * 255.0).round() as u8;
    }

    let mask_full = if w != 1024 || h != 1024 {
        image::imageops::resize(&mask_1024, w, h, FilterType::CatmullRom)
    } else {
        mask_1024
    };

    let mut cutout = rgba;
    for (idx, px) in cutout.pixels_mut().enumerate() {
        let mut m = mask_full.as_raw()[idx];
        // Clean up faint background haze (< 6) and solidify near-opaque foreground (> 250)
        if m < 6 {
            m = 0;
        } else if m > 250 {
            m = 255;
        }
        px[3] = ((px[3] as u16 * m as u16) / 255) as u8;
    }

    Ok((cutout, mask_full))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_onnx_winky_and_birefnet_if_present() {
        let winky = Path::new("../models_onnx/WinkyUpscaler2-Fast_x4_dynamic.onnx");
        let biref = Path::new("../models_onnx/BiRefNet-lite.onnx");
        if !winky.exists() || !biref.exists() {
            return;
        }
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(17, 15, Rgba([120, 180, 220, 255])));
        let up = upscale_winky_onnx(winky, &img, |_| {}).expect("WinkyUpscaler2 ONNX failed");
        assert_eq!(up.width(), 17 * 4);
        assert_eq!(up.height(), 15 * 4);

        let (cutout, mask) = remove_background_onnx(biref, &up).expect("BiRefNet-lite ONNX failed");
        assert_eq!(cutout.width(), 17 * 4);
        assert_eq!(cutout.height(), 15 * 4);
        assert_eq!(mask.width(), 17 * 4);
    }
}
