use image::{GrayImage, RgbaImage};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// Writes a Photoshop `.psd` (8-bit RGB) with one non-destructive image layer
/// and an editable User Layer Mask (channel -2) plus a composited RGBA preview.
pub fn save_psd_with_mask(
    rgb_source: &RgbaImage,
    mask: Option<&GrayImage>,
    out_path: &Path,
) -> Result<(), String> {
    let w = rgb_source.width();
    let h = rgb_source.height();
    if w == 0 || h == 0 {
        return Err("Dimensi gambar 0x0 tidak valid untuk PSD".to_string());
    }
    let npix = (w as usize) * (h as usize);

    let mut r_plane = Vec::with_capacity(npix);
    let mut g_plane = Vec::with_capacity(npix);
    let mut b_plane = Vec::with_capacity(npix);
    let mut a_plane = Vec::with_capacity(npix);
    let mut m_plane = Vec::with_capacity(npix);

    for (idx, px) in rgb_source.pixels().enumerate() {
        r_plane.push(px[0]);
        g_plane.push(px[1]);
        b_plane.push(px[2]);
        let m_val = if let Some(m) = mask {
            m.as_raw().get(idx).copied().unwrap_or(px[3])
        } else {
            px[3]
        };
        m_plane.push(m_val);
        a_plane.push(m_val);
    }

    let file = File::create(out_path).map_err(|e| format!("Gagal membuat file PSD: {}", e))?;
    let mut out = BufWriter::new(file);

    // 1. File Header (26 bytes)
    out.write_all(b"8BPS").map_err(|e| e.to_string())?;
    out.write_all(&1u16.to_be_bytes()).map_err(|e| e.to_string())?; // Version 1
    out.write_all(&[0u8; 6]).map_err(|e| e.to_string())?; // Reserved
    out.write_all(&4u16.to_be_bytes()).map_err(|e| e.to_string())?; // Composite channels: R, G, B, A
    out.write_all(&h.to_be_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&w.to_be_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&8u16.to_be_bytes()).map_err(|e| e.to_string())?; // 8-bit depth
    out.write_all(&3u16.to_be_bytes()).map_err(|e| e.to_string())?; // RGB mode

    // 2. Color Mode Data Section (4 bytes)
    out.write_all(&0u32.to_be_bytes()).map_err(|e| e.to_string())?;

    // 3. Image Resources Section (4 bytes)
    out.write_all(&0u32.to_be_bytes()).map_err(|e| e.to_string())?;

    // 4. Layer and Mask Information Section
    // Layer name: Pascal string padded to 4-byte boundary: len=11 + "AetherScale" = 12 bytes
    let layer_name_padded: &[u8] = b"\x0bAetherScale";
    let has_mask = mask.is_some();
    let layer_channels: u16 = 4; // R (0), G (1), B (2), and either User Mask (-2) or Alpha (-1)
    let mask_channel_id: i16 = if has_mask { -2 } else { -1 };

    let mask_data_len: u32 = if has_mask { 20 } else { 0 };
    let extra_data_len: u32 =
        4 + mask_data_len + // Layer mask data (4-byte len + 20 bytes)
        4 +                 // Layer blending ranges (4-byte len = 0)
        (layer_name_padded.len() as u32);

    let layer_record_len: u32 =
        16 +                        // Bounding rect (top, left, bottom, right)
        2 +                         // Channel count
        (layer_channels as u32) * 6 + // Channel info (id: i16, len: u32)
        4 + 4 + 4 +                 // 8BIM + norm + opacity/clipping/flags/filler
        4 + extra_data_len;         // Extra data length field + extra data

    let chan_data_len = 2u32 + (npix as u32); // 2 bytes compression=0 (raw) + npix bytes
    let all_chans_len = (layer_channels as u32) * chan_data_len;

    let layer_info_len: u32 = 2 + layer_record_len + all_chans_len;
    // Pad layer_info_len to even if needed (npix + 2 + record is already even when padded)
    let layer_info_pad = layer_info_len % 2;
    let layer_info_len_padded = layer_info_len + layer_info_pad;

    let global_mask_len: u32 = 0;
    let total_layer_mask_section_len: u32 = (4 + layer_info_len_padded) + (4 + global_mask_len);

    out.write_all(&total_layer_mask_section_len.to_be_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&layer_info_len_padded.to_be_bytes()).map_err(|e| e.to_string())?;

    // Layer count (1)
    out.write_all(&1i16.to_be_bytes()).map_err(|e| e.to_string())?;

    // Layer Record: Rect (top, left, bottom, right)
    out.write_all(&0i32.to_be_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&0i32.to_be_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&(h as i32).to_be_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&(w as i32).to_be_bytes()).map_err(|e| e.to_string())?;

    // Number of channels
    out.write_all(&layer_channels.to_be_bytes()).map_err(|e| e.to_string())?;
    for cid in [0i16, 1i16, 2i16, mask_channel_id] {
        out.write_all(&cid.to_be_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&chan_data_len.to_be_bytes()).map_err(|e| e.to_string())?;
    }

    // Blend mode, opacity, clipping, flags, filler
    out.write_all(b"8BIM").map_err(|e| e.to_string())?;
    out.write_all(b"norm").map_err(|e| e.to_string())?;
    out.write_all(&[255u8, 0u8, 0u8, 0u8]).map_err(|e| e.to_string())?;

    // Extra data
    out.write_all(&extra_data_len.to_be_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&mask_data_len.to_be_bytes()).map_err(|e| e.to_string())?;
    if has_mask {
        out.write_all(&0i32.to_be_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&0i32.to_be_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&(h as i32).to_be_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&(w as i32).to_be_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&[0u8, 0u8, 0u8, 0u8]).map_err(|e| e.to_string())?; // default=0, flags=0, pad=0
    }
    out.write_all(&0u32.to_be_bytes()).map_err(|e| e.to_string())?; // Blending ranges length = 0
    out.write_all(layer_name_padded).map_err(|e| e.to_string())?;

    // Channel image data (compression 0 = raw)
    for plane in [&r_plane, &g_plane, &b_plane, &m_plane] {
        out.write_all(&0u16.to_be_bytes()).map_err(|e| e.to_string())?;
        out.write_all(plane).map_err(|e| e.to_string())?;
    }
    if layer_info_pad == 1 {
        out.write_all(&[0u8]).map_err(|e| e.to_string())?;
    }

    // Global layer mask info
    out.write_all(&0u32.to_be_bytes()).map_err(|e| e.to_string())?;

    // 5. Image Data (Composite RGBA, compression 0 = raw)
    out.write_all(&0u16.to_be_bytes()).map_err(|e| e.to_string())?;
    for plane in [&r_plane, &g_plane, &b_plane, &a_plane] {
        out.write_all(plane).map_err(|e| e.to_string())?;
    }

    out.flush().map_err(|e| format!("Gagal menulis file PSD: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn test_psd_header_and_size() {
        let mut img = RgbaImage::new(4, 3);
        for p in img.pixels_mut() {
            *p = Rgba([100, 150, 200, 255]);
        }
        let mask = GrayImage::from_pixel(4, 3, image::Luma([128]));
        let tmp = std::env::temp_dir().join("aether_test_mask.psd");
        save_psd_with_mask(&img, Some(&mask), &tmp).expect("PSD save should succeed");
        let bytes = std::fs::read(&tmp).expect("Read PSD");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(&bytes[0..4], b"8BPS");
        assert_eq!(u16::from_be_bytes([bytes[4], bytes[5]]), 1);
        assert_eq!(u16::from_be_bytes([bytes[12], bytes[13]]), 4);
    }
}
