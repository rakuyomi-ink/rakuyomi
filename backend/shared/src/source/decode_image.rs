use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;
use zune_png::PngDecoder;

use anyhow::{Context, Result};

use crate::source::wasm_store::ImageData;

pub fn decode_image_fast(data: &[u8]) -> Option<Result<ImageData>> {
    let is_png = data.starts_with(b"\x89PNG\r\n\x1a\n");
    let is_jpeg = data.starts_with(b"\xFF\xD8\xFF");

    if is_png {
        return Some(decode_png(data));
    } else if is_jpeg {
        return Some(decode_jpeg(data));
    }

    None
}

fn rgba_to_argb(raw: &[u8], width: i32, height: i32) -> Result<Vec<u32>> {
    let pixels = (width as u64)
        .checked_mul(height as u64)
        .ok_or_else(|| anyhow::anyhow!("image dimensions overflow: {}x{}", width, height))?;
    if raw.len() as u64 != pixels * 4 {
        anyhow::bail!(
            "RGBA buffer length {} does not match dimensions {}x{}",
            raw.len(),
            width,
            height
        );
    }
    let mut out = Vec::with_capacity(pixels as usize);
    for chunk in raw.as_chunks::<4>().0 {
        let r = chunk[0] as u32;
        let g = chunk[1] as u32;
        let b = chunk[2] as u32;
        let a = chunk[3] as u32;
        out.push((a << 24) | (r << 16) | (g << 8) | b);
    }
    Ok(out)
}

fn decode_png(data: &[u8]) -> Result<ImageData> {
    let options = DecoderOptions::default()
        .png_set_strip_to_8bit(true)
        .png_set_add_alpha_channel(true);

    let mut decoder = PngDecoder::new_with_options(ZCursor::new(data), options);

    let raw = decoder.decode_raw()?;

    if decoder.colorspace() != Some(ColorSpace::RGBA) {
        anyhow::bail!("unsupported PNG colorspace for fast decode");
    }

    let info = decoder.info().context("invalid info png")?;

    let width = info.width as i32;
    let height = info.height as i32;

    Ok(ImageData {
        width,
        height,
        data: rgba_to_argb(&raw, width, height)?,
        raw_byte_len: raw.len(),
    })
}

fn decode_jpeg(data: &[u8]) -> Result<ImageData> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);

    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);

    let raw = decoder.decode()?;
    let info = decoder.info().context("invalid info png")?;

    let width = info.width as i32;
    let height = info.height as i32;

    Ok(ImageData {
        width,
        height,
        data: rgba_to_argb(&raw, width, height)?,
        raw_byte_len: raw.len(),
    })
}

pub fn encode_rgb_to_jpeg(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>> {
    let mut comp = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_RGB);
    comp.set_size(width as usize, height as usize);
    comp.set_fastest_defaults();

    let mut comp = comp.start_compress(Vec::new())?;
    comp.write_scanlines(rgb)?;

    Ok(comp.finish()?)
}

/// Convert ARGB `u32` pixel data to RGB bytes for JPEG encoding.
/// Validates dimensions with checked arithmetic and length matching.
pub fn decode_argb_to_rgb(width: i32, height: i32, data: &[u32]) -> Result<Vec<u8>> {
    let pixels = (width as u64)
        .checked_mul(height as u64)
        .ok_or_else(|| anyhow::anyhow!("image dimensions overflow: {}x{}", width, height))?;
    let rgb_len_u64 = pixels
        .checked_mul(3)
        .ok_or_else(|| anyhow::anyhow!("image dimensions overflow: {}x{}", width, height))?;

    let rgb_len = usize::try_from(rgb_len_u64)
        .map_err(|_| anyhow::anyhow!("RGB buffer too large for usize: {}", rgb_len_u64))?;
    if data.len() as u64 != pixels {
        anyhow::bail!(
            "pixel buffer length {} does not match dimensions {}x{}",
            data.len(),
            width,
            height
        );
    }
    let mut rgb_pixels = vec![0u8; rgb_len];

    for (i, px) in data.iter().enumerate() {
        let base = i * 3;
        rgb_pixels[base] = ((px >> 16) & 0xFF) as u8;
        rgb_pixels[base + 1] = ((px >> 8) & 0xFF) as u8;
        rgb_pixels[base + 2] = (px & 0xFF) as u8;
    }

    Ok(rgb_pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAYSCALE_2X2_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x00, 0x00, 0x00, 0x00, 0x57,
        0xdd, 0x52, 0xf8, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60,
        0x00, 0x01, 0x00, 0x00, 0x06, 0x00, 0x01, 0xfe, 0x8c, 0x67, 0xc8, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn grayscale_png_is_rejected_for_fallback() {
        assert!(decode_image_fast(GRAYSCALE_2X2_PNG).unwrap().is_err());
    }

    #[test]
    fn rgba_length_must_match_dimensions() {
        assert!(rgba_to_argb(&[0; 8], 2, 2).is_err());
        assert_eq!(rgba_to_argb(&[1, 2, 3, 4], 1, 1).unwrap(), vec![0x04010203]);
    }
}
