use apolline_scene::dxt::{self, Kind as DxtKind};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder, ImageReader, Limits};
use rayon::prelude::*;
use std::borrow::Cow;
use std::fs::File;
use std::io::{BufWriter, Cursor, Write};
use std::path::Path;

const FORMAT_RGBA8888: i32 = 0;
const FORMAT_DXT5: i32 = 4;
const FORMAT_DXT3: i32 = 6;
const FORMAT_DXT1: i32 = 7;
const FORMAT_RG88: i32 = 8;
const FORMAT_R8: i32 = 9;
const FLAG_SPRITE_SHEET: i32 = 0x04;
const MAX_TEX_PIXELS: usize = 67_108_864;
const MAX_LZ4_BYTES: usize = 256 * 1024 * 1024;
const MAX_EMBEDDED_DIM: u32 = 8192;

#[derive(Debug, Clone)]
pub struct DecodedTexRgba { pub rgba: Vec<u8>, pub stride_width: i32, pub width: i32, pub height: i32 }

#[derive(Debug, Clone, Copy)]
pub struct TexHeaderInfo { pub image_width: i32, pub image_height: i32, pub is_sprite_sheet: bool, pub is_video_mp4: bool }

#[derive(Debug, Clone, Copy)]
struct TexMipmapInfo {
    format: i32, width: i32, height: i32, image_width: i32, image_height: i32,
    is_lz4: bool, is_embedded_image: bool, decompressed_size: i32, data_offset: usize, data_length: usize,
}

/// Fast header-only inspection (~64B) for scoring `.tex` candidates before full decode.
pub fn inspect_tex_header(header: &[u8]) -> Option<TexHeaderInfo> {
    let mut pos = 0usize;
    if !read_cstr(header, &mut pos)?.starts_with("TEXV") || !read_cstr(header, &mut pos)?.starts_with("TEXI") { return None; }
    let flags = read_i32_le(header, pos + 4)?;
    let (tex_w, tex_h, img_w, img_h) = (
        read_i32_le(header, pos + 8).unwrap_or(0),
        read_i32_le(header, pos + 12).unwrap_or(0),
        read_i32_le(header, pos + 16).unwrap_or(0),
        read_i32_le(header, pos + 20).unwrap_or(0),
    );
    pos = pos.checked_add(28)?;
    let is_video_mp4 = read_cstr(header, &mut pos)
        .and_then(|t| t.strip_prefix("TEXB"))
        .is_some_and(|v| v.parse::<i32>().unwrap_or(0) >= 4 && read_i32_le(header, pos + 8).is_some_and(|f| f != 0));
    Some(TexHeaderInfo {
        image_width: if img_w > 0 { img_w } else { tex_w },
        image_height: if img_h > 0 { img_h } else { tex_h },
        is_sprite_sheet: (flags & FLAG_SPRITE_SHEET) != 0,
        is_video_mp4,
    })
}

pub fn try_decode_to_rgba(tex_bytes: &[u8]) -> Option<DecodedTexRgba> {
    let m = try_parse_first_mipmap(tex_bytes)?;
    if m.width <= 0 || m.height <= 0 || m.image_width <= 0 || m.image_height <= 0 || m.width > 16384 || m.height > 16384 { return None; }
    let pixel_count = (m.width as usize).checked_mul(m.height as usize)?;
    if pixel_count > MAX_TEX_PIXELS { return None; }

    let raw_slice = tex_bytes.get(m.data_offset..m.data_offset.checked_add(m.data_length)?)?;
    let raw_pixels: Cow<'_, [u8]> = if m.is_lz4 {
        let dec_len = usize::try_from(m.decompressed_size).ok().filter(|&n| n > 0 && n <= MAX_LZ4_BYTES)?;
        Cow::Owned(decompress_lz4_block(raw_slice, dec_len)?)
    } else { Cow::Borrowed(raw_slice) };

    if m.is_embedded_image {
        let mut reader = ImageReader::new(Cursor::new(raw_pixels.as_ref())).with_guessed_format().ok()?;
        let mut limits = Limits::default();
        (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(MAX_EMBEDDED_DIM), Some(MAX_EMBEDDED_DIM), Some(MAX_LZ4_BYTES as u64));
        reader.limits(limits);
        let dyn_img = reader.decode().ok()?;
        let (w, h) = (i32::try_from(dyn_img.width()).ok()?, i32::try_from(dyn_img.height()).ok()?);
        return (w > 0 && h > 0).then(|| DecodedTexRgba { rgba: dyn_img.to_rgba8().into_raw(), stride_width: w, width: w, height: h });
    }

    let (w, h, rgba_needed) = (m.width as usize, m.height as usize, pixel_count.checked_mul(4)?);
    let rgba = match m.format {
        FORMAT_RGBA8888 => (raw_pixels.len() >= rgba_needed).then(|| raw_pixels.into_owned())?,
        FORMAT_RG88 => decode_rg88(&raw_pixels, pixel_count)?,
        FORMAT_R8 => decode_r8(&raw_pixels, pixel_count)?,
        FORMAT_DXT1 => decode_dxt_parallel(DxtKind::Dxt1, &raw_pixels, w, h)?,
        FORMAT_DXT3 => decode_dxt_parallel(DxtKind::Dxt3, &raw_pixels, w, h)?,
        FORMAT_DXT5 => decode_dxt_parallel(DxtKind::Dxt5, &raw_pixels, w, h)?,
        _ => return None,
    };
    Some(DecodedTexRgba { rgba, stride_width: m.width, width: m.image_width.min(m.width), height: m.image_height.min(m.height) })
}

pub fn try_decode_to_png(tex_bytes: &[u8], output_png_path: &Path) -> bool {
    try_decode_to_rgba(tex_bytes).is_some_and(|d| write_rgba_to_png(output_png_path, &d.rgba, d.stride_width, d.width, d.height).is_ok())
}

pub fn write_rgba_to_png(output_png_path: &Path, rgba: &[u8], stride_width: i32, out_width: i32, out_height: i32) -> std::io::Result<()> {
    write_rgba_to_png_with_mode(output_png_path, rgba, stride_width, out_width, out_height, false)
}

pub fn encode_rgba_to_png_bytes(rgba: &[u8], stride_width: i32, out_width: i32, out_height: i32, fast_preview: bool) -> std::io::Result<Vec<u8>> {
    let cap = usize::try_from(out_width).ok().and_then(|w| w.checked_mul(usize::try_from(out_height).ok()?)).unwrap_or(0).min(4 * 1024 * 1024);
    let mut out = Vec::with_capacity(cap);
    encode_rgba_png_to_writer(&mut out, rgba, stride_width, out_width, out_height, fast_preview, if fast_preview { FilterType::NoFilter } else { FilterType::Adaptive })?;
    Ok(out)
}

pub fn write_rgba_to_png_with_mode(output_png_path: &Path, rgba: &[u8], stride_width: i32, out_width: i32, out_height: i32, fast_preview: bool) -> std::io::Result<()> {
    if out_width <= 0 || out_height <= 0 || stride_width < out_width {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid PNG dimensions"));
    }
    if let Some(parent) = output_png_path.parent() { std::fs::create_dir_all(parent)?; }
    let writer = BufWriter::with_capacity(256 * 1024, File::create(output_png_path)?);
    encode_rgba_png_to_writer(writer, rgba, stride_width, out_width, out_height, fast_preview, if fast_preview { FilterType::Sub } else { FilterType::Adaptive })
}

fn encode_rgba_png_to_writer<W: Write>(writer: W, rgba: &[u8], stride_width: i32, out_width: i32, out_height: i32, fast_preview: bool, filter: FilterType) -> std::io::Result<()> {
    if out_width <= 0 || out_height <= 0 || stride_width < out_width {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid PNG dimensions"));
    }
    let (ow, oh, sw) = (out_width as usize, out_height as usize, stride_width as usize);
    let total_rgba = ow.checked_mul(oh).and_then(|n| n.checked_mul(4))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "PNG dimensions overflow"))?;
    let encoder = PngEncoder::new_with_quality(writer, if fast_preview { CompressionType::Fast } else { CompressionType::Default }, filter);

    if !fast_preview && is_rgba_fully_opaque(rgba, sw, ow, oh) {
        let rgb = pack_rgba_to_rgb(rgba, sw, ow, oh);
        return encoder.write_image(&rgb, out_width as u32, out_height as u32, ColorType::Rgb8.into()).map_err(|e| std::io::Error::other(e.to_string()));
    }
    if sw == ow && rgba.len() >= total_rgba {
        encoder.write_image(&rgba[..total_rgba], out_width as u32, out_height as u32, ColorType::Rgba8.into()).map_err(|e| std::io::Error::other(e.to_string()))
    } else {
        let (mut tight, row_bytes) = (vec![0u8; total_rgba], ow * 4);
        for y in 0..oh {
            if let Some(src) = rgba.get(y * sw * 4..y * sw * 4 + row_bytes) { tight[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src); }
        }
        encoder.write_image(&tight, out_width as u32, out_height as u32, ColorType::Rgba8.into()).map_err(|e| std::io::Error::other(e.to_string()))
    }
}

fn is_rgba_fully_opaque(rgba: &[u8], sw: usize, ow: usize, oh: usize) -> bool {
    (0..oh).all(|y| rgba.get(y * sw * 4..y * sw * 4 + ow * 4).is_some_and(|r| r.as_chunks::<4>().0.iter().all(|px| px[3] == 255)))
}

fn pack_rgba_to_rgb(rgba: &[u8], sw: usize, ow: usize, oh: usize) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(ow * oh * 3);
    for y in 0..oh {
        if let Some(row) = rgba.get(y * sw * 4..y * sw * 4 + ow * 4) {
            for px in row.as_chunks::<4>().0 { rgb.extend_from_slice(&px[..3]); }
        } else { rgb.resize(rgb.len() + ow * 3, 0); }
    }
    rgb
}

fn try_parse_first_mipmap(buf: &[u8]) -> Option<TexMipmapInfo> {
    if buf.len() < 64 { return None; }
    let mut pos = 0usize;
    if !read_cstr(buf, &mut pos)?.starts_with("TEXV") || !read_cstr(buf, &mut pos)?.starts_with("TEXI") { return None; }
    let (format, flags) = (read_i32_le(buf, pos)?, read_i32_le(buf, pos + 4)?);
    if (flags & FLAG_SPRITE_SHEET) != 0 { return None; }
    let (tex_w, tex_h, img_w, img_h) = (read_i32_le(buf, pos + 8)?, read_i32_le(buf, pos + 12)?, read_i32_le(buf, pos + 16)?, read_i32_le(buf, pos + 20)?);
    pos = pos.checked_add(28)?;
    let texb_ver: i32 = read_cstr(buf, &mut pos)?.strip_prefix("TEXB")?.parse().unwrap_or(0);
    if read_i32_le(buf, pos)? <= 0 { return None; }
    pos += 4;
    let free_image_format = if texb_ver >= 3 { let f = read_i32_le(buf, pos)?; pos += 4; f } else { -1 };
    if texb_ver >= 4 {
        let is_mp4 = read_i32_le(buf, pos)?; pos += 4;
        if is_mp4 != 0 { return None; }
    }
    let (mip_cnt, mip_w, mip_h) = (read_i32_le(buf, pos)?, read_i32_le(buf, pos + 4)?, read_i32_le(buf, pos + 8)?);
    pos += 12;
    if mip_cnt <= 0 { return None; }
    let (is_lz4, decompressed_size) = if texb_ver >= 2 { let t = (read_i32_le(buf, pos)? == 1, read_i32_le(buf, pos + 4)?); pos += 8; t } else { (false, 0) };
    let data_length = usize::try_from(read_i32_le(buf, pos)?).ok().filter(|&n| n > 0)?;
    pos += 4;
    if pos.checked_add(data_length)? > buf.len() { return None; }
    Some(TexMipmapInfo {
        format, width: if mip_w > 0 { mip_w } else { tex_w }, height: if mip_h > 0 { mip_h } else { tex_h },
        image_width: if img_w > 0 { img_w } else { mip_w }, image_height: if img_h > 0 { img_h } else { mip_h },
        is_lz4, is_embedded_image: free_image_format != -1, decompressed_size, data_offset: pos, data_length,
    })
}

fn read_cstr<'a>(buf: &'a [u8], pos: &mut usize) -> Option<&'a str> {
    let (start, limit) = (*pos, pos.saturating_add(32).min(buf.len()));
    while *pos < limit && buf[*pos] != 0 { *pos += 1; }
    if buf.get(*pos).copied() != Some(0) { return None; }
    let s = std::str::from_utf8(buf.get(start..*pos)?).ok()?;
    *pos += 1;
    Some(s)
}

#[inline]
fn read_i32_le(buf: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_le_bytes(buf.get(off..off.checked_add(4)?)?.try_into().ok()?))
}

pub fn decompress_lz4_block(input: &[u8], output_len: usize) -> Option<Vec<u8>> {
    if output_len == 0 || output_len > MAX_LZ4_BYTES { return None; }
    if let Ok(out) = lz4_flex::block::decompress(input, output_len) && out.len() == output_len { return Some(out); }
    // Lenient fallback for Wallpaper Engine blocks that omit the 5-byte trailing-literals rule.
    let (mut out, mut ip) = (Vec::with_capacity(output_len), 0usize);
    let read_ext = |ip: &mut usize, mut len: usize| -> Option<usize> {
        loop { let e = *input.get(*ip)? as usize; *ip += 1; len = len.checked_add(e)?; if e != 255 { return Some(len); } }
    };
    while ip < input.len() {
        let token = input[ip]; ip += 1;
        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 { lit_len = read_ext(&mut ip, lit_len)?; }
        let lit_end = ip.checked_add(lit_len)?;
        let lit = input.get(ip..lit_end)?;
        if out.len().checked_add(lit.len())? > output_len { return None; }
        out.extend_from_slice(lit);
        ip = lit_end;
        if ip >= input.len() { break; }
        let off = u16::from_le_bytes([*input.get(ip)?, *input.get(ip + 1)?]) as usize;
        ip += 2;
        if off == 0 || off > out.len() { return None; }
        let mut match_len = ((token & 0x0F) as usize).checked_add(4)?;
        if (token & 0x0F) == 15 { match_len = read_ext(&mut ip, match_len)?; }
        if out.len().checked_add(match_len)? > output_len { return None; }
        for _ in 0..match_len { let b = out[out.len() - off]; out.push(b); }
    }
    (out.len() == output_len).then_some(out)
}

fn decode_rg88(raw: &[u8], pixel_count: usize) -> Option<Vec<u8>> {
    let src = raw.get(..pixel_count.checked_mul(2)?)?;
    let mut rgba = Vec::with_capacity(pixel_count.checked_mul(4)?);
    for px in src.as_chunks::<2>().0 { rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]); }
    Some(rgba)
}

fn decode_r8(raw: &[u8], pixel_count: usize) -> Option<Vec<u8>> {
    let src = raw.get(..pixel_count)?;
    let mut rgba = Vec::with_capacity(pixel_count.checked_mul(4)?);
    for &r in src { rgba.extend_from_slice(&[r, r, r, 255]); }
    Some(rgba)
}

/// Multi-core band-striped DXT decode backed by `apolline_scene::dxt::decode`.
fn decode_dxt_parallel(kind: DxtKind, data: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let (stored, total_bytes) = (dxt::size(kind, width, height)?, width.checked_mul(height)?.checked_mul(4)?);
    if total_bytes == 0 || data.len() < stored { return None; }
    if width * height < 262_144 { return dxt::decode(kind, data, width, height); }
    let block_bytes = match kind { DxtKind::Dxt1 => 8usize, DxtKind::Dxt3 | DxtKind::Dxt5 => 16usize };
    let band_rows = 64usize;
    let band_block_bytes = width.div_ceil(4).checked_mul(band_rows / 4)?.checked_mul(block_bytes)?;
    let (mut out, row_bytes) = (vec![0u8; total_bytes], width * 4);
    out.par_chunks_mut(band_rows * row_bytes).enumerate().try_for_each(|(band_idx, dst)| {
        let band_h = dst.len() / row_bytes;
        let src_start = band_idx * band_block_bytes;
        let decoded = dxt::decode(kind, data.get(src_start..src_start + dxt::size(kind, width, band_h)?)?, width, band_h)?;
        dst.copy_from_slice(&decoded);
        Some(())
    })?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_rgba_tex_and_write_png() {
        let mut tex = b"TEXV0005\0TEXI0001\0".to_vec();
        for v in [FORMAT_RGBA8888, 0, 2, 2, 2, 2, 0] { tex.extend_from_slice(&v.to_le_bytes()); }
        tex.extend_from_slice(b"TEXB0003\0");
        for v in [1i32, -1, 1, 2, 2, 0, 16, 16] { tex.extend_from_slice(&v.to_le_bytes()); }
        tex.extend_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128]);
        let hdr = inspect_tex_header(&tex).expect("header info");
        assert_eq!((hdr.image_width, hdr.image_height, hdr.is_sprite_sheet, hdr.is_video_mp4), (2, 2, false, false));
        let dec = try_decode_to_rgba(&tex).expect("decode rgba");
        assert_eq!((dec.width, dec.height, &dec.rgba[0..4]), (2, 2, &[255, 0, 0, 255][..]));
        let tmp = std::env::temp_dir().join("wallpull_tex_test.png");
        assert!(try_decode_to_png(&tex, &tmp));
        assert_eq!(image::image_dimensions(&tmp).expect("valid png"), (2, 2));
        let _ = std::fs::remove_file(tmp);
    }

    #[test]
    fn sprite_sheet_flag_detected() {
        let tex = [b"TEXV0005\0TEXI0001\0".as_slice(), &0i32.to_le_bytes(), &FLAG_SPRITE_SHEET.to_le_bytes()].concat();
        assert!(inspect_tex_header(&tex).is_some_and(|h| h.is_sprite_sheet));
    }

    #[test]
    fn malformed_lz4_rejects_overflow_truncation_and_overrun() {
        assert!(decompress_lz4_block(&[0x20u8, b'a', b'b', 0x01, 0x00], 4).is_none());
        assert!(decompress_lz4_block(&[0x20u8, b'a', b'b'], 8).is_none());
        assert_eq!(&decompress_lz4_block(&[0x22u8, b'a', b'b', 0x02, 0x00], 8).expect("valid lz4"), b"abababab");
    }

    #[test]
    fn truncated_dxt_stream_is_rejected_instead_of_zero_filled() {
        let mut tex = b"TEXV0005\0TEXI0001\0".to_vec();
        for v in [FORMAT_DXT5, 0, 8, 8, 8, 8, 0] { tex.extend_from_slice(&v.to_le_bytes()); }
        tex.extend_from_slice(b"TEXB0003\0");
        for v in [1i32, -1, 1, 8, 8, 0, 16, 16] { tex.extend_from_slice(&v.to_le_bytes()); }
        tex.extend_from_slice(&[0u8; 16]);
        assert!(try_decode_to_rgba(&tex).is_none());
    }
}
