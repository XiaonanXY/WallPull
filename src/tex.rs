use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder, ImageReader, Limits};
use rayon::prelude::*;
use std::borrow::Cow;
use std::fs::File;
use std::io::{BufWriter, Cursor, Write};
use std::path::Path;

pub const FORMAT_RGBA8888: i32 = 0;
const FORMAT_DXT5: i32 = 4;
const FORMAT_DXT3: i32 = 6;
const FORMAT_DXT1: i32 = 7;
pub const FORMAT_RG88: i32 = 8;
pub const FORMAT_R8: i32 = 9;
pub const FLAG_SPRITE_SHEET: i32 = 0x04;
pub const FLAG_VIDEO_MP4: i32 = 0x20;
#[allow(dead_code)]
const FIF_PNG: i32 = 13;
const MAX_TEX_PIXELS: usize = 67_108_864;
const MAX_LZ4_BYTES: usize = 256 * 1024 * 1024;
pub(crate) const MAX_EMBEDDED_DIM: u32 = 8192;

#[derive(Debug, Clone)]
pub struct DecodedTexRgba {
    pub rgba: Vec<u8>,
    pub stride_width: i32,
    pub width: i32,
    pub height: i32,
    pub opaque_bounds: Option<(i32, i32, i32, i32)>,
    pub is_fully_opaque: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct TexHeaderInfo {
    pub image_width: i32,
    pub image_height: i32,
    pub is_sprite_sheet: bool,
    pub is_video_mp4: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct TexFullMeta {
    pub format: i32,
    pub flags: u32,
    pub tex_width: u32,
    pub tex_height: u32,
    pub image_width: u32,
    pub image_height: u32,
    pub unknown: u32,
    pub image_count: u32,
    pub is_sprite_sheet: bool,
    pub is_video_mp4: bool,
}

#[derive(Debug, Clone, Copy)]
struct TexMipmapInfo {
    format: i32,
    width: i32,
    height: i32,
    image_width: i32,
    image_height: i32,
    is_lz4: bool,
    is_embedded_image: bool,
    decompressed_size: i32,
    data_offset: usize,
    data_length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DxtKind {
    Dxt1,
    Dxt3,
    Dxt5,
}

/// Fast header-only inspection (~64B) for scoring `.tex` candidates before full decode.
pub fn inspect_tex_header(header: &[u8]) -> Option<TexHeaderInfo> {
    let mut pos = 0usize;
    if !read_cstr(header, &mut pos)?.starts_with("TEXV")
        || !read_cstr(header, &mut pos)?.starts_with("TEXI")
    {
        return None;
    }
    let flags = read_i32_le(header, pos + 4)?;
    let (tex_w, tex_h, img_w, img_h) = (
        read_i32_le(header, pos + 8).unwrap_or(0),
        read_i32_le(header, pos + 12).unwrap_or(0),
        read_i32_le(header, pos + 16).unwrap_or(0),
        read_i32_le(header, pos + 20).unwrap_or(0),
    );
    pos = pos.checked_add(28)?;
    let texb_flag_mp4 = (flags & FLAG_VIDEO_MP4) != 0
        || read_cstr(header, &mut pos)
            .and_then(|t| t.strip_prefix("TEXB"))
            .is_some_and(|v| {
                v.parse::<i32>().unwrap_or(0) >= 4
                    && read_i32_le(header, pos + 8).is_some_and(|f| f != 0)
            })
        || header
            .get(48..header.len().min(128))
            .is_some_and(|s| s.windows(4).any(|w| w == b"ftyp"));
    Some(TexHeaderInfo {
        image_width: if img_w > 0 { img_w } else { tex_w },
        image_height: if img_h > 0 { img_h } else { tex_h },
        is_sprite_sheet: (flags & FLAG_SPRITE_SHEET) != 0,
        is_video_mp4: texb_flag_mp4,
    })
}

#[allow(dead_code)]
pub fn inspect_tex_full(buf: &[u8]) -> Option<TexFullMeta> {
    let mut pos = 0usize;
    if !read_cstr(buf, &mut pos)?.starts_with("TEXV")
        || !read_cstr(buf, &mut pos)?.starts_with("TEXI")
    {
        return None;
    }
    let format = read_i32_le(buf, pos)?;
    let flags = read_i32_le(buf, pos + 4)? as u32;
    let tex_w = u32::try_from(read_i32_le(buf, pos + 8)?).ok()?;
    let tex_h = u32::try_from(read_i32_le(buf, pos + 12)?).ok()?;
    let img_w = u32::try_from(read_i32_le(buf, pos + 16)?).ok()?;
    let img_h = u32::try_from(read_i32_le(buf, pos + 20)?).ok()?;
    let unknown = read_i32_le(buf, pos + 24)? as u32;
    pos = pos.checked_add(28)?;
    let texb_ver: i32 = read_cstr(buf, &mut pos)?.strip_prefix("TEXB")?.parse().ok()?;
    let image_count = u32::try_from(read_i32_le(buf, pos)?).ok()?;
    pos += 4;
    if texb_ver >= 3 {
        pos = pos.checked_add(4)?;
    }
    let is_video_mp4 = (flags & (FLAG_VIDEO_MP4 as u32)) != 0
        || (texb_ver >= 4 && read_i32_le(buf, pos).is_some_and(|v| v != 0))
        || buf
            .get(pos..buf.len().min(pos + 64))
            .is_some_and(|s| s.windows(4).any(|w| w == b"ftyp"));
    Some(TexFullMeta {
        format,
        flags,
        tex_width: tex_w,
        tex_height: tex_h,
        image_width: if img_w > 0 { img_w } else { tex_w },
        image_height: if img_h > 0 { img_h } else { tex_h },
        unknown,
        image_count,
        is_sprite_sheet: (flags & (FLAG_SPRITE_SHEET as u32)) != 0,
        is_video_mp4,
    })
}

#[allow(dead_code)]
fn wrap_png_in_tex_container(
    png_bytes: Vec<u8>,
    width: u32,
    height: u32,
    flags: u32,
    unknown: u32,
) -> Result<Vec<u8>, String> {
    let png_len =
        u32::try_from(png_bytes.len()).map_err(|_| "贴图 PNG 体积超出 TEX 容器上限。".to_string())?;
    let clean_flags = flags & !(FLAG_SPRITE_SHEET as u32);
    let mut out = Vec::with_capacity(88 + png_bytes.len());
    out.extend_from_slice(b"TEXV0005\0TEXI0001\0");
    out.extend_from_slice(&FORMAT_RGBA8888.to_le_bytes());
    out.extend_from_slice(&clean_flags.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&unknown.to_le_bytes());
    out.extend_from_slice(b"TEXB0003\0");
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&FIF_PNG.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&png_len.to_le_bytes());
    out.extend_from_slice(&png_bytes);
    Ok(out)
}

#[allow(dead_code)]
pub fn encode_rgb_to_tex(
    rgb: &[u8],
    width: u32,
    height: u32,
    flags: u32,
    unknown: u32,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > MAX_EMBEDDED_DIM || height > MAX_EMBEDDED_DIM {
        return Err(format!("贴图尺寸超出安全范围：{width}×{height}"));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| "贴图像素字节数溢出。".to_string())?;
    if rgb.len() != expected {
        return Err("贴图 RGB 像素长度与尺寸不匹配。".to_string());
    }
    let mut png_bytes = Vec::with_capacity((expected / 3).clamp(4096, 8 * 1024 * 1024));
    let encoder = PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, FilterType::Sub);
    encoder
        .write_image(rgb, width, height, ColorType::Rgb8.into())
        .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
    wrap_png_in_tex_container(png_bytes, width, height, flags, unknown)
}

#[allow(dead_code)]
pub fn encode_rgba_to_tex(
    rgba: &[u8],
    width: u32,
    height: u32,
    flags: u32,
    unknown: u32,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > MAX_EMBEDDED_DIM || height > MAX_EMBEDDED_DIM {
        return Err(format!("贴图尺寸超出安全范围：{width}×{height}"));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "贴图像素字节数溢出。".to_string())?;
    if rgba.len() != expected {
        return Err("贴图 RGBA 像素长度与尺寸不匹配。".to_string());
    }
    let (w_usize, h_usize) = (width as usize, height as usize);
    let opaque = is_rgba_fully_opaque(rgba, w_usize, w_usize, h_usize);
    let mut png_bytes = Vec::with_capacity((expected / 4).clamp(4096, 8 * 1024 * 1024));
    let encoder = PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, FilterType::Sub);
    if opaque {
        let rgb = pack_rgba_to_rgb(rgba, w_usize, w_usize, h_usize);
        encoder
            .write_image(&rgb, width, height, ColorType::Rgb8.into())
            .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
    } else {
        encoder
            .write_image(rgba, width, height, ColorType::Rgba8.into())
            .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
    }
    wrap_png_in_tex_container(png_bytes, width, height, flags, unknown)
}

fn compute_tex_alpha_stats(
    rgba: &[u8],
    stride_w: i32,
    width: i32,
    height: i32,
) -> (Option<(i32, i32, i32, i32)>, bool) {
    if width <= 0 || height <= 0 || stride_w < width {
        return (None, false);
    }
    let (sw, w, h) = (stride_w as usize, width as usize, height as usize);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0usize, 0usize);
    let mut any_visible = false;
    let mut all_opaque = true;
    for y in 0..h {
        let Some(row) = rgba.get(y * sw * 4..y * sw * 4 + w * 4) else {
            all_opaque = false;
            continue;
        };
        let mut row_first: Option<usize> = None;
        let mut row_last = 0usize;
        for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
            let a = px[3];
            if a < 250 {
                all_opaque = false;
            }
            if a > 0 {
                if row_first.is_none() {
                    row_first = Some(x);
                }
                row_last = x;
            }
        }
        if let Some(fx) = row_first {
            any_visible = true;
            min_x = min_x.min(fx);
            max_x = max_x.max(row_last);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    let bounds = any_visible.then_some((min_x as i32, min_y as i32, max_x as i32, max_y as i32));
    (bounds, any_visible && all_opaque)
}

pub fn try_decode_to_rgba(tex_bytes: &[u8]) -> Option<DecodedTexRgba> {
    let m = try_parse_first_mipmap(tex_bytes)?;
    if m.width <= 0
        || m.height <= 0
        || m.image_width <= 0
        || m.image_height <= 0
        || m.width > 16384
        || m.height > 16384
    {
        return None;
    }
    let pixel_count = (m.width as usize).checked_mul(m.height as usize)?;
    if pixel_count > MAX_TEX_PIXELS {
        return None;
    }

    let raw_slice = tex_bytes.get(m.data_offset..m.data_offset.checked_add(m.data_length)?)?;
    let raw_pixels: Cow<'_, [u8]> = if m.is_lz4 {
        let dec_len = usize::try_from(m.decompressed_size)
            .ok()
            .filter(|&n| n > 0 && n <= MAX_LZ4_BYTES)?;
        Cow::Owned(decompress_lz4_block(raw_slice, dec_len)?)
    } else {
        Cow::Borrowed(raw_slice)
    };

    if m.is_embedded_image {
        let mut reader = ImageReader::new(Cursor::new(raw_pixels.as_ref()))
            .with_guessed_format()
            .ok()?;
        let mut limits = Limits::default();
        (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (
            Some(MAX_EMBEDDED_DIM),
            Some(MAX_EMBEDDED_DIM),
            Some(MAX_LZ4_BYTES as u64),
        );
        reader.limits(limits);
        let dyn_img = reader.decode().ok()?;
        let is_rgb_only = matches!(dyn_img.color(), ColorType::Rgb8 | ColorType::L8);
        let (w, h) = (i32::try_from(dyn_img.width()).ok()?, i32::try_from(dyn_img.height()).ok()?);
        if w <= 0 || h <= 0 {
            return None;
        }
        let rgba = dyn_img.to_rgba8().into_raw();
        let (opaque_bounds, is_fully_opaque) = if is_rgb_only {
            (Some((0, 0, w - 1, h - 1)), true)
        } else {
            compute_tex_alpha_stats(&rgba, w, w, h)
        };
        return Some(DecodedTexRgba {
            rgba,
            stride_width: w,
            width: w,
            height: h,
            opaque_bounds,
            is_fully_opaque,
        });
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
    let (out_w, out_h) = (m.image_width.min(m.width), m.image_height.min(m.height));
    let (opaque_bounds, is_fully_opaque) = if m.format == FORMAT_R8 {
        (Some((0, 0, out_w - 1, out_h - 1)), true)
    } else {
        compute_tex_alpha_stats(&rgba, m.width, out_w, out_h)
    };
    Some(DecodedTexRgba {
        rgba,
        stride_width: m.width,
        width: out_w,
        height: out_h,
        opaque_bounds,
        is_fully_opaque,
    })
}

pub fn try_decode_to_png(tex_bytes: &[u8], output_png_path: &Path) -> bool {
    try_decode_to_rgba(tex_bytes)
        .is_some_and(|d| write_rgba_to_png(output_png_path, &d.rgba, d.stride_width, d.width, d.height).is_ok())
}

pub fn write_rgba_to_png(
    output_png_path: &Path,
    rgba: &[u8],
    stride_width: i32,
    out_width: i32,
    out_height: i32,
) -> std::io::Result<()> {
    write_rgba_to_png_with_mode(output_png_path, rgba, stride_width, out_width, out_height, false)
}

pub fn encode_rgba_to_png_bytes(
    rgba: &[u8],
    stride_width: i32,
    out_width: i32,
    out_height: i32,
    fast_preview: bool,
) -> std::io::Result<Vec<u8>> {
    let cap = usize::try_from(out_width)
        .ok()
        .and_then(|w| w.checked_mul(usize::try_from(out_height).ok()?))
        .unwrap_or(0)
        .min(4 * 1024 * 1024);
    let mut out = Vec::with_capacity(cap);
    encode_rgba_png_to_writer(
        &mut out,
        rgba,
        stride_width,
        out_width,
        out_height,
        fast_preview,
        if fast_preview { FilterType::NoFilter } else { FilterType::Adaptive },
    )?;
    Ok(out)
}

pub fn write_rgba_to_png_with_mode(
    output_png_path: &Path,
    rgba: &[u8],
    stride_width: i32,
    out_width: i32,
    out_height: i32,
    fast_preview: bool,
) -> std::io::Result<()> {
    if out_width <= 0 || out_height <= 0 || stride_width < out_width {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Invalid PNG dimensions",
        ));
    }
    if let Some(parent) = output_png_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let writer = BufWriter::with_capacity(256 * 1024, File::create(output_png_path)?);
    encode_rgba_png_to_writer(
        writer,
        rgba,
        stride_width,
        out_width,
        out_height,
        fast_preview,
        if fast_preview { FilterType::Sub } else { FilterType::Adaptive },
    )
}

fn encode_rgba_png_to_writer<W: Write>(
    writer: W,
    rgba: &[u8],
    stride_width: i32,
    out_width: i32,
    out_height: i32,
    fast_preview: bool,
    filter: FilterType,
) -> std::io::Result<()> {
    if out_width <= 0 || out_height <= 0 || stride_width < out_width {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Invalid PNG dimensions",
        ));
    }
    let (ow, oh, sw) = (out_width as usize, out_height as usize, stride_width as usize);
    let total_rgba = ow
        .checked_mul(oh)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "PNG dimensions overflow"))?;
    let encoder = PngEncoder::new_with_quality(
        writer,
        if fast_preview { CompressionType::Fast } else { CompressionType::Default },
        filter,
    );

    if !fast_preview && is_rgba_fully_opaque(rgba, sw, ow, oh) {
        let rgb = pack_rgba_to_rgb(rgba, sw, ow, oh);
        return encoder
            .write_image(&rgb, out_width as u32, out_height as u32, ColorType::Rgb8.into())
            .map_err(|e| std::io::Error::other(e.to_string()));
    }
    if sw == ow && rgba.len() >= total_rgba {
        encoder
            .write_image(&rgba[..total_rgba], out_width as u32, out_height as u32, ColorType::Rgba8.into())
            .map_err(|e| std::io::Error::other(e.to_string()))
    } else {
        let (mut tight, row_bytes) = (vec![0u8; total_rgba], ow * 4);
        for y in 0..oh {
            if let Some(src) = rgba.get(y * sw * 4..y * sw * 4 + row_bytes) {
                tight[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src);
            }
        }
        encoder
            .write_image(&tight, out_width as u32, out_height as u32, ColorType::Rgba8.into())
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
}

fn is_rgba_fully_opaque(rgba: &[u8], sw: usize, ow: usize, oh: usize) -> bool {
    (0..oh).all(|y| {
        rgba.get(y * sw * 4..y * sw * 4 + ow * 4)
            .is_some_and(|r| r.as_chunks::<4>().0.iter().all(|px| px[3] == 255))
    })
}

fn pack_rgba_to_rgb(rgba: &[u8], sw: usize, ow: usize, oh: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; ow * oh * 3];
    for y in 0..oh {
        if let Some(row) = rgba.get(y * sw * 4..y * sw * 4 + ow * 4) {
            let dst_row = &mut rgb[y * ow * 3..(y + 1) * ow * 3];
            for (dst, px) in dst_row.as_chunks_mut::<3>().0.iter_mut().zip(row.as_chunks::<4>().0) {
                *dst = [px[0], px[1], px[2]];
            }
        }
    }
    rgb
}

fn try_parse_first_mipmap(buf: &[u8]) -> Option<TexMipmapInfo> {
    if buf.len() < 64 { return None; }
    let mut pos = 0usize;
    if !read_cstr(buf, &mut pos)?.starts_with("TEXV")
        || !read_cstr(buf, &mut pos)?.starts_with("TEXI")
    {
        return None;
    }
    let (format, flags) = (read_i32_le(buf, pos)?, read_i32_le(buf, pos + 4)?);
    if (flags & (FLAG_SPRITE_SHEET | FLAG_VIDEO_MP4)) != 0 {
        return None;
    }
    let (tex_w, tex_h, img_w, img_h) = (
        read_i32_le(buf, pos + 8)?,
        read_i32_le(buf, pos + 12)?,
        read_i32_le(buf, pos + 16)?,
        read_i32_le(buf, pos + 20)?,
    );
    pos = pos.checked_add(28)?;
    let texb_ver: i32 = read_cstr(buf, &mut pos)?.strip_prefix("TEXB")?.parse().unwrap_or(0);
    if read_i32_le(buf, pos)? <= 0 { return None; }
    pos += 4;
    let free_image_format = if texb_ver >= 3 {
        let f = read_i32_le(buf, pos)?;
        pos += 4;
        f
    } else {
        -1
    };
    if texb_ver >= 4 {
        let is_mp4 = read_i32_le(buf, pos)?;
        pos += 4;
        if is_mp4 != 0 { return None; }
    }
    let (mip_cnt, mip_w, mip_h) = (
        read_i32_le(buf, pos)?,
        read_i32_le(buf, pos + 4)?,
        read_i32_le(buf, pos + 8)?,
    );
    pos += 12;
    if mip_cnt <= 0 { return None; }
    let (is_lz4, decompressed_size) = if texb_ver >= 2 {
        let t = (read_i32_le(buf, pos)? == 1, read_i32_le(buf, pos + 4)?);
        pos += 8;
        t
    } else {
        (false, 0)
    };
    let data_length = usize::try_from(read_i32_le(buf, pos)?).ok().filter(|&n| n > 0)?;
    pos += 4;
    if pos.checked_add(data_length)? > buf.len() { return None; }
    if !is_lz4 && buf.get(pos + 4..pos + 8) == Some(b"ftyp") { return None; }
    let w = if mip_w > 0 { mip_w } else { tex_w };
    let h = if mip_h > 0 { mip_h } else { tex_h };
    Some(TexMipmapInfo {
        format,
        width: w,
        height: h,
        image_width: if img_w > 0 { img_w } else { w },
        image_height: if img_h > 0 { img_h } else { h },
        is_lz4,
        is_embedded_image: free_image_format != -1,
        decompressed_size,
        data_offset: pos,
        data_length,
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

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off], buf[off + 1], buf[off + 2], buf[off + 3],
        buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7],
    ])
}

pub fn decompress_lz4_block(input: &[u8], output_len: usize) -> Option<Vec<u8>> {
    if output_len == 0 || output_len > MAX_LZ4_BYTES { return None; }
    if let Ok(out) = lz4_flex::block::decompress(input, output_len) && out.len() == output_len {
        return Some(out);
    }
    let (mut out, mut ip) = (Vec::with_capacity(output_len), 0usize);
    let read_ext = |ip: &mut usize, mut len: usize| -> Option<usize> {
        loop {
            let e = *input.get(*ip)? as usize;
            *ip += 1;
            len = len.checked_add(e)?;
            if e != 255 { return Some(len); }
        }
    };
    while ip < input.len() {
        let token = input[ip];
        ip += 1;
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
        for _ in 0..match_len {
            let b = out[out.len() - off];
            out.push(b);
        }
    }
    (out.len() == output_len).then_some(out)
}

fn decode_rg88(raw: &[u8], pixel_count: usize) -> Option<Vec<u8>> {
    let src = raw.get(..pixel_count.checked_mul(2)?)?;
    let mut rgba = Vec::with_capacity(pixel_count.checked_mul(4)?);
    for px in src.as_chunks::<2>().0 {
        rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
    }
    Some(rgba)
}

fn decode_r8(raw: &[u8], pixel_count: usize) -> Option<Vec<u8>> {
    let src = raw.get(..pixel_count)?;
    let mut rgba = Vec::with_capacity(pixel_count.checked_mul(4)?);
    for &r in src {
        rgba.extend_from_slice(&[r, r, r, 255]);
    }
    Some(rgba)
}

fn dxt_block_bytes(kind: DxtKind) -> usize {
    match kind {
        DxtKind::Dxt1 => 8,
        DxtKind::Dxt3 | DxtKind::Dxt5 => 16,
    }
}

fn dxt_storage_size(kind: DxtKind, width: usize, height: usize) -> Option<usize> {
    width.div_ceil(4).checked_mul(height.div_ceil(4))?.checked_mul(dxt_block_bytes(kind))
}

fn decode_dxt_band(kind: DxtKind, data: &[u8], width: usize, band_h: usize, dst: &mut [u8]) {
    let blocks_x = width.div_ceil(4);
    let blocks_y = band_h.div_ceil(4);
    let blk_sz = dxt_block_bytes(kind);
    let mut offset = 0usize;
    let mut alphas = [0u8; 8];
    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            match kind {
                DxtKind::Dxt1 => {
                    decode_color_block(data, offset, dst, width, band_h, bx * 4, by * 4, true);
                }
                DxtKind::Dxt3 => {
                    decode_color_block(data, offset + 8, dst, width, band_h, bx * 4, by * 4, false);
                    let alpha_bits = read_u64_le(data, offset);
                    for py in 0..4 {
                        let y = by * 4 + py;
                        if y >= band_h { continue; }
                        for px in 0..4 {
                            let x = bx * 4 + px;
                            if x >= width { continue; }
                            let a4 = ((alpha_bits >> ((py * 4 + px) * 4)) & 0xF) as u8;
                            dst[(y * width + x) * 4 + 3] = a4 | (a4 << 4);
                        }
                    }
                }
                DxtKind::Dxt5 => {
                    let a0 = data[offset] as u16;
                    let a1 = data[offset + 1] as u16;
                    alphas[0] = a0 as u8;
                    alphas[1] = a1 as u8;
                    if a0 > a1 {
                        alphas[2] = ((6 * a0 + a1) / 7) as u8;
                        alphas[3] = ((5 * a0 + 2 * a1) / 7) as u8;
                        alphas[4] = ((4 * a0 + 3 * a1) / 7) as u8;
                        alphas[5] = ((3 * a0 + 4 * a1) / 7) as u8;
                        alphas[6] = ((2 * a0 + 5 * a1) / 7) as u8;
                        alphas[7] = ((a0 + 6 * a1) / 7) as u8;
                    } else {
                        alphas[2] = ((4 * a0 + a1) / 5) as u8;
                        alphas[3] = ((3 * a0 + 2 * a1) / 5) as u8;
                        alphas[4] = ((2 * a0 + 3 * a1) / 5) as u8;
                        alphas[5] = ((a0 + 4 * a1) / 5) as u8;
                        alphas[6] = 0;
                        alphas[7] = 255;
                    }
                    let mut alpha_indices = 0u64;
                    for i in 0..6 {
                        alpha_indices |= (data[offset + 2 + i] as u64) << (8 * i);
                    }
                    decode_color_block(data, offset + 8, dst, width, band_h, bx * 4, by * 4, false);
                    for py in 0..4 {
                        let y = by * 4 + py;
                        if y >= band_h { continue; }
                        for px in 0..4 {
                            let x = bx * 4 + px;
                            if x >= width { continue; }
                            let idx = ((alpha_indices >> ((py * 4 + px) * 3)) & 0x7) as usize;
                            dst[(y * width + x) * 4 + 3] = alphas[idx];
                        }
                    }
                }
            }
            offset += blk_sz;
        }
    }
}

/// Multi-core band-striped DXT decode directly into destination slice with strict bounds checking.
fn decode_dxt_parallel(kind: DxtKind, data: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let stored = dxt_storage_size(kind, width, height)?;
    let total_bytes = width.checked_mul(height)?.checked_mul(4)?;
    if total_bytes == 0 || data.len() < stored { return None; }
    let mut out = vec![0u8; total_bytes];
    if width * height < 262_144 {
        decode_dxt_band(kind, &data[..stored], width, height, &mut out);
        return Some(out);
    }
    let band_rows = 64usize;
    let row_bytes = width * 4;
    let band_block_bytes = width.div_ceil(4).checked_mul(band_rows / 4)?.checked_mul(dxt_block_bytes(kind))?;
    out.par_chunks_mut(band_rows * row_bytes).enumerate().for_each(|(band_idx, dst)| {
        let band_h = dst.len() / row_bytes;
        let src_start = band_idx * band_block_bytes;
        if let Some(need) = dxt_storage_size(kind, width, band_h)
            && let Some(src) = data.get(src_start..src_start + need)
        {
            decode_dxt_band(kind, src, width, band_h, dst);
        }
    });
    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn decode_color_block(
    data: &[u8],
    offset: usize,
    rgba: &mut [u8],
    width: usize,
    height: usize,
    start_x: usize,
    start_y: usize,
    dxt1_alpha: bool,
) {
    let c0 = read_u16_le(data, offset);
    let c1 = read_u16_le(data, offset + 2);
    let indices = read_u32_le(data, offset + 4);

    let mut r = [0u8; 4];
    let mut g = [0u8; 4];
    let mut b = [0u8; 4];
    let mut a = [255u8; 4];

    r[0] = (((c0 >> 11) & 0x1F) * 255 / 31) as u8;
    g[0] = (((c0 >> 5) & 0x3F) * 255 / 63) as u8;
    b[0] = ((c0 & 0x1F) * 255 / 31) as u8;

    r[1] = (((c1 >> 11) & 0x1F) * 255 / 31) as u8;
    g[1] = (((c1 >> 5) & 0x3F) * 255 / 63) as u8;
    b[1] = ((c1 & 0x1F) * 255 / 31) as u8;

    if !dxt1_alpha || c0 > c1 {
        r[2] = ((2 * r[0] as u16 + r[1] as u16) / 3) as u8;
        g[2] = ((2 * g[0] as u16 + g[1] as u16) / 3) as u8;
        b[2] = ((2 * b[0] as u16 + b[1] as u16) / 3) as u8;

        r[3] = ((r[0] as u16 + 2 * r[1] as u16) / 3) as u8;
        g[3] = ((g[0] as u16 + 2 * g[1] as u16) / 3) as u8;
        b[3] = ((b[0] as u16 + 2 * b[1] as u16) / 3) as u8;
    } else {
        r[2] = ((r[0] as u16 + r[1] as u16) / 2) as u8;
        g[2] = ((g[0] as u16 + g[1] as u16) / 2) as u8;
        b[2] = ((b[0] as u16 + b[1] as u16) / 2) as u8;
        a[3] = 0;
    }

    for py in 0..4 {
        let y = start_y + py;
        if y >= height { continue; }
        for px in 0..4 {
            let x = start_x + px;
            if x >= width { continue; }
            let idx = ((indices >> ((py * 4 + px) * 2)) & 0x3) as usize;
            let dst = (y * width + x) * 4;
            rgba[dst] = r[idx];
            rgba[dst + 1] = g[idx];
            rgba[dst + 2] = b[idx];
            rgba[dst + 3] = a[idx];
        }
    }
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
    fn zero_img_and_mip_dims_fall_back_to_tex_dims_and_parallel_dxt_matches_serial() {
        let mut tex = b"TEXV0005\0TEXI0001\0".to_vec();
        for v in [FORMAT_RGBA8888, 0, 2, 2, 0, 0, 0] { tex.extend_from_slice(&v.to_le_bytes()); }
        tex.extend_from_slice(b"TEXB0003\0");
        for v in [1i32, -1, 1, 0, 0, 0, 16, 16] { tex.extend_from_slice(&v.to_le_bytes()); }
        tex.extend_from_slice(&[10u8; 16]);
        let dec = try_decode_to_rgba(&tex).expect("fallback dims");
        assert_eq!((dec.width, dec.height), (2, 2));

        let stored = dxt_storage_size(DxtKind::Dxt5, 512, 512).unwrap();
        let dxt_bytes = vec![0x3Cu8; stored];
        let mut serial = vec![0u8; 512 * 512 * 4];
        decode_dxt_band(DxtKind::Dxt5, &dxt_bytes, 512, 512, &mut serial);
        assert_eq!(decode_dxt_parallel(DxtKind::Dxt5, &dxt_bytes, 512, 512).unwrap(), serial);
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

    #[test]
    fn encode_rgba_and_rgb_to_tex_roundtrip() {
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 128,
            0, 0, 255, 64, 255, 255, 0, 0,
        ];
        let encoded = encode_rgba_to_tex(&rgba, 2, 2, 2, 0).unwrap();
        let meta = inspect_tex_full(&encoded).expect("meta");
        assert_eq!((meta.image_width, meta.image_height, meta.flags, meta.image_count), (2, 2, 2, 1));
        assert!(!meta.is_sprite_sheet && !meta.is_video_mp4);
        let dec = try_decode_to_rgba(&encoded).expect("decode rgba");
        assert_eq!((dec.width, dec.height), (2, 2));
        assert_eq!(dec.rgba, rgba);

        let rgb: Vec<u8> = vec![12, 34, 56, 78, 90, 123, 200, 150, 100, 45, 67, 89];
        let enc_rgb = encode_rgb_to_tex(&rgb, 2, 2, 0, 0).expect("encode rgb");
        let dec_rgb = try_decode_to_rgba(&enc_rgb).expect("decode rgb");
        assert!(dec_rgb.is_fully_opaque);
        assert_eq!(&dec_rgb.rgba[0..4], &[12, 34, 56, 255]);
    }

    #[test]
    fn texb0004_flag_0x20_mp4_is_detected_and_not_decoded_as_rgba_noise() {
        let mut tex = b"TEXV0005\0TEXI0001\0".to_vec();
        for v in [FORMAT_RGBA8888, 0x22, 4, 4, 4, 4, 0] { tex.extend_from_slice(&v.to_le_bytes()); }
        tex.extend_from_slice(b"TEXB0004\0");
        let mut mp4_payload = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isomiso2mp41".to_vec();
        mp4_payload.resize(128, 0x9A);
        for v in [1i32, -1, 0, 1, 4, 4, 0, 0, mp4_payload.len() as i32] {
            tex.extend_from_slice(&v.to_le_bytes());
        }
        tex.extend_from_slice(&mp4_payload);

        assert!(inspect_tex_header(&tex).expect("header").is_video_mp4);
        assert!(inspect_tex_full(&tex).expect("full meta").is_video_mp4);
        assert!(try_decode_to_rgba(&tex).is_none());
    }
}
