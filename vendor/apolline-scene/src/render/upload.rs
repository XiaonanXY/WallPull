//! Textures onto the GPU: every mipmap checked against what it claims and against the
//! driver's limits, and all of them together kept within the scene's budget.

use glow::HasContext;
use rayon::prelude::*;

use crate::Error;
use crate::tex::{self, Channels, Texture};

/// A GPU texture uploaded under resolution limits, keeping its exact normalized `uv_max`.
#[derive(Clone, Copy)]
pub(super) struct Uploaded {
    pub id: glow::Texture,
    pub uv_max: [f32; 2],
}

/// One of the texture's images with its mipmaps, downscaled when `max_side > 0` to keep VRAM bounded.
pub(super) unsafe fn upload_image_capped(
    gl: &glow::Context,
    texture: &Texture,
    image: usize,
    max_side: u32,
) -> Result<Uploaded, Error> {
    unsafe {
        let id = gl
            .create_texture()
            .map_err(|err| Error::Format(format!("a texture: {err}")))?;
        match fill_image_capped(gl, id, texture, image, max_side) {
            Ok(uv_max) => Ok(Uploaded { id, uv_max }),
            Err(error) => {
                gl.delete_texture(id);
                Err(error)
            }
        }
    }
}

/// Puts the texture's first image and its mipmaps in `id`, whatever was there before.
pub(super) unsafe fn fill(
    gl: &glow::Context,
    id: glow::Texture,
    texture: &Texture,
) -> Result<[f32; 2], Error> {
    unsafe { fill_image_capped(gl, id, texture, 0, 0) }
}

/// Estimates the actual GPU bytes consumed by uploading `texture.images[image]` under `max_side`
/// (including `+1/3` mipmap pyramid overhead when `glGenerateMipmap` runs on a single mip).
pub(super) fn capped_upload_bytes(texture: &Texture, image: usize, max_side: u32) -> Option<usize> {
    let mips = texture.images.get(image).filter(|m| !m.is_empty())?;
    let first = &mips[0];
    let nearest = texture.flags & tex::NO_INTERPOLATION != 0;
    let is_sprite_atlas = texture.frames.len() > 1;
    let cap = if is_sprite_atlas { 0 } else { max_side };
    if cap > 0 && first.width.max(first.height) > cap {
        if mips.len() > 1
            && let Some(start) = mips.iter().position(|m| m.width.max(m.height) <= cap)
        {
            let slice = &mips[start..];
            let raw = slice
                .iter()
                .try_fold(0usize, |acc, m| acc.checked_add(m.pixels.len()))?;
            let can_mipmap = !nearest && slice.len() == 1 && (slice[0].width > 1 || slice[0].height > 1);
            return if can_mipmap { raw.checked_add(raw / 3) } else { Some(raw) };
        }
        let base_mip = mips.last().unwrap_or(first);
        let (dw, dh) = scaled_dims(base_mip.width, base_mip.height, cap);
        let base = (dw as usize).checked_mul(dh as usize)?.checked_mul(base_mip.channels.count())?;
        let can_mipmap = !nearest && (dw > 1 || dh > 1);
        return if can_mipmap { base.checked_add(base / 3) } else { Some(base) };
    }
    let raw = mips
        .iter()
        .try_fold(0usize, |acc, m| acc.checked_add(m.pixels.len()))?;
    let can_mipmap = !nearest && mips.len() == 1 && (first.width > 1 || first.height > 1);
    if can_mipmap { raw.checked_add(raw / 3) } else { Some(raw) }
}

fn scaled_dims(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let max_dim = w.max(h);
    if max_side == 0 || max_dim <= max_side {
        return (w.max(1), h.max(1));
    }
    let scale = max_side as f64 / max_dim as f64;
    (
        ((w as f64 * scale).round() as u32).clamp(1, max_side),
        ((h as f64 * scale).round() as u32).clamp(1, max_side),
    )
}

fn validate_single_mip_shape(mip: &tex::Mip) -> Result<(), Error> {
    let bytes = (mip.width as usize)
        .checked_mul(mip.height as usize)
        .and_then(|n| n.checked_mul(mip.channels.count()));
    if mip.width == 0 || mip.height == 0 || bytes != Some(mip.pixels.len()) {
        return Err(Error::Format(format!(
            "invalid mipmap dimensions/length: {}×{} ({} bytes)",
            mip.width,
            mip.height,
            mip.pixels.len()
        )));
    }
    Ok(())
}

/// Downscales a validated mip to fit within `max_side`:
/// - `nearest == true`: exact nearest-neighbor sampling (preserves pixel art, masks, and LUTs).
/// - `nearest == false`: exact fractional-area box filter with premultiplied-alpha RGB weighting
///   for RGBA textures (prevents non-integer phase jitter and transparent-edge dark fringes).
fn downsample_mip(mip: &tex::Mip, max_side: u32, nearest: bool) -> Result<Option<tex::Mip>, Error> {
    validate_single_mip_shape(mip)?;
    let (dst_w, dst_h) = scaled_dims(mip.width, mip.height, max_side);
    if dst_w == mip.width && dst_h == mip.height {
        return Ok(None);
    }
    let ch = mip.channels.count();
    let (sw, sh) = (mip.width as usize, mip.height as usize);
    let (dw, dh) = (dst_w as usize, dst_h as usize);
    let mut out = vec![0u8; dw * dh * ch];
    let row_stride = dw * ch;
    let use_parallel = dw.saturating_mul(dh) >= 65_536;
    if nearest {
        let fill_row = |(dy, dst_row): (usize, &mut [u8])| {
            let sy = ((((dy as f64) + 0.5) * (sh as f64) / (dh as f64)).floor() as usize).min(sh - 1);
            let src_row = sy * sw * ch;
            for dx in 0..dw {
                let sx = ((((dx as f64) + 0.5) * (sw as f64) / (dw as f64)).floor() as usize).min(sw - 1);
                let src_off = src_row + sx * ch;
                let dst_off = dx * ch;
                dst_row[dst_off..dst_off + ch].copy_from_slice(&mip.pixels[src_off..src_off + ch]);
            }
        };
        if use_parallel {
            out.par_chunks_mut(row_stride).enumerate().for_each(fill_row);
        } else {
            out.chunks_mut(row_stride).enumerate().for_each(fill_row);
        }
    } else {
        let scale_x = sw as f64 / dw as f64;
        let scale_y = sh as f64 / dh as f64;
        let mut x_spans: Vec<(usize, usize, f64, f64)> = Vec::with_capacity(dw);
        for dx in 0..dw {
            let fx0 = dx as f64 * scale_x;
            let fx1 = ((dx + 1) as f64 * scale_x).min(sw as f64);
            let ix0 = (fx0.floor() as usize).min(sw - 1);
            let ix1 = ((fx1.ceil() as usize).max(ix0 + 1)).min(sw);
            x_spans.push((ix0, ix1, fx0, fx1));
        }
        let fill_row = |(dy, dst_row): (usize, &mut [u8])| {
            let fy0 = dy as f64 * scale_y;
            let fy1 = ((dy + 1) as f64 * scale_y).min(sh as f64);
            let iy0 = (fy0.floor() as usize).min(sh - 1);
            let iy1 = ((fy1.ceil() as usize).max(iy0 + 1)).min(sh);
            for (dx, &(ix0, ix1, fx0, fx1)) in x_spans.iter().enumerate() {
                let dst_off = dx * ch;
                if ch == 4 {
                    let (mut r_sum, mut g_sum, mut b_sum, mut a_sum, mut w_sum) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
                    for sy in iy0..iy1 {
                        let wy = ((sy + 1) as f64).min(fy1) - (sy as f64).max(fy0);
                        if wy <= 0.0 { continue; }
                        let row = sy * sw * 4;
                        for sx in ix0..ix1 {
                            let wx = ((sx + 1) as f64).min(fx1) - (sx as f64).max(fx0);
                            let w = wx * wy;
                            if w <= 0.0 { continue; }
                            let off = row + sx * 4;
                            let a = f64::from(mip.pixels[off + 3]);
                            let aw = w * a;
                            r_sum += f64::from(mip.pixels[off]) * aw;
                            g_sum += f64::from(mip.pixels[off + 1]) * aw;
                            b_sum += f64::from(mip.pixels[off + 2]) * aw;
                            a_sum += aw;
                            w_sum += w;
                        }
                    }
                    if w_sum > 0.0 {
                        dst_row[dst_off + 3] = (a_sum / w_sum).round().clamp(0.0, 255.0) as u8;
                        if a_sum > 1e-6 {
                            dst_row[dst_off] = (r_sum / a_sum).round().clamp(0.0, 255.0) as u8;
                            dst_row[dst_off + 1] = (g_sum / a_sum).round().clamp(0.0, 255.0) as u8;
                            dst_row[dst_off + 2] = (b_sum / a_sum).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                } else {
                    let (mut sums, mut w_sum) = ([0.0f64; 2], 0.0f64);
                    for sy in iy0..iy1 {
                        let wy = ((sy + 1) as f64).min(fy1) - (sy as f64).max(fy0);
                        if wy <= 0.0 { continue; }
                        let row = sy * sw * ch;
                        for sx in ix0..ix1 {
                            let wx = ((sx + 1) as f64).min(fx1) - (sx as f64).max(fx0);
                            let w = wx * wy;
                            if w <= 0.0 { continue; }
                            let off = row + sx * ch;
                            for (c, sum) in sums.iter_mut().enumerate().take(ch) {
                                *sum += f64::from(mip.pixels[off + c]) * w;
                            }
                            w_sum += w;
                        }
                    }
                    if w_sum > 0.0 {
                        for (c, sum) in sums.iter().enumerate().take(ch) {
                            dst_row[dst_off + c] = (*sum / w_sum).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
        };
        if use_parallel {
            out.par_chunks_mut(row_stride).enumerate().for_each(fill_row);
        } else {
            out.chunks_mut(row_stride).enumerate().for_each(fill_row);
        }
    }
    Ok(Some(tex::Mip {
        width: dst_w,
        height: dst_h,
        channels: mip.channels,
        pixels: out,
    }))
}

unsafe fn fill_image_capped(
    gl: &glow::Context,
    id: glow::Texture,
    texture: &Texture,
    image: usize,
    max_side: u32,
) -> Result<[f32; 2], Error> {
    let mips = texture
        .images
        .get(image)
        .filter(|mips| !mips.is_empty())
        .ok_or_else(|| Error::Format("a texture without images".into()))?;
    let orig_first = &mips[0];
    let max = unsafe { gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) }.max(0) as u32;
    let nearest = texture.flags & tex::NO_INTERPOLATION != 0;
    // Never shrink multi-frame sprite-sheet atlases below their packed resolution unless they
    // exceed the hardware driver's MAX_TEXTURE_SIZE, preventing adjacent-frame cell bleed.
    let is_sprite_atlas = texture.frames.len() > 1;
    let effective_cap = if !is_sprite_atlas && max_side > 0 { max_side.min(max) } else { max };
    let owned_downscaled;
    let upload_mips: &[tex::Mip] = if effective_cap > 0 && orig_first.width.max(orig_first.height) > effective_cap {
        if mips.len() > 1
            && let Some(start) = mips.iter().position(|m| m.width.max(m.height) <= effective_cap)
        {
            &mips[start..]
        } else {
            let source_mip = mips.last().unwrap_or(orig_first);
            if let Some(ds) = downsample_mip(source_mip, effective_cap, nearest)? {
                owned_downscaled = [ds];
                &owned_downscaled
            } else {
                mips
            }
        }
    } else {
        mips
    };
    let first = &upload_mips[0];
    validate_mips(upload_mips, max)?;
    let share = |picture: u32, stored: u32| {
        if picture == 0 || stored == 0 {
            1.0
        } else {
            (picture as f32 / stored as f32).min(1.0)
        }
    };
    let uv_max = [
        share(texture.image_width, orig_first.width),
        share(texture.image_height, orig_first.height),
    ];
    // A texture repeats unless it says to clamp; one padded up to a larger size clamps anyway,
    // since what it would repeat is the padding.
    let wrap = if texture.flags & tex::CLAMP_UVS != 0 || uv_max != [1.0; 2] {
        glow::CLAMP_TO_EDGE
    } else {
        glow::REPEAT
    };
    unsafe {
        // The host shares this context with libmpv and its own drawing; an error flag they
        // left behind isn't this upload's.
        for _ in 0..16 {
            if gl.get_error() == glow::NO_ERROR {
                break;
            }
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(id));
        gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
        gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
        gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, 0);
        gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, 0);
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        for (level, mip) in upload_mips.iter().enumerate() {
            let (internal, format) = match mip.channels {
                Channels::Rgba => (glow::RGBA8, glow::RGBA),
                Channels::Rg => (glow::RG8, glow::RG),
                Channels::R => (glow::R8, glow::RED),
            };
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                level as i32,
                internal as i32,
                mip.width as i32,
                mip.height as i32,
                0,
                format,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&mip.pixels)),
            );
        }
        // Keep raw channels so the same upload can serve image layers and custom shaders.
        let can_mipmap = !nearest && (upload_mips.len() > 1 || first.width > 1 || first.height > 1);
        let (min, mag) = match (nearest, can_mipmap) {
            (true, _) => (glow::NEAREST, glow::NEAREST),
            (false, true) => (glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR),
            (false, false) => (glow::LINEAR, glow::LINEAR),
        };
        for (name, value) in [
            (glow::TEXTURE_MIN_FILTER, min),
            (glow::TEXTURE_MAG_FILTER, mag),
            (glow::TEXTURE_WRAP_S, wrap),
            (glow::TEXTURE_WRAP_T, wrap),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
        }
        if upload_mips.len() > 1 {
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAX_LEVEL,
                upload_mips.len() as i32 - 1,
            );
        } else if can_mipmap {
            gl.generate_mipmap(glow::TEXTURE_2D);
        }
        if can_mipmap && !gl.version().is_embedded {
            gl.tex_parameter_f32(glow::TEXTURE_2D, glow::TEXTURE_LOD_BIAS, 0.0);
        }
        let error = gl.get_error();
        if error != glow::NO_ERROR {
            return Err(Error::Format(format!(
                "uploading a texture failed (GL {error:#x})"
            )));
        }
        Ok(uv_max)
    }
}

/// How much a scene's distinct textures and render targets may take on the GPU by default.
pub(super) const BUDGET: usize = 3 * 1024 * 1024 * 1024;

pub(super) fn reserve_within(allocated: &mut usize, bytes: usize, budget: usize) -> Result<(), Error> {
    let limit = budget.min(BUDGET);
    *allocated = allocated
        .checked_add(bytes)
        .filter(|total| *total <= limit)
        .ok_or_else(|| Error::Format(format!("scene GPU texture allocations exceed {} MiB", limit / (1024 * 1024))))?;
    Ok(())
}

pub(super) fn reserve(allocated: &mut usize, bytes: usize) -> Result<(), Error> {
    reserve_within(allocated, bytes, BUDGET)
}

fn validate_mips(mips: &[tex::Mip], max: u32) -> Result<(), Error> {
    let first = mips
        .first()
        .ok_or_else(|| Error::Format("a texture without mipmaps".into()))?;
    let mut expected = (first.width, first.height);
    for (level, mip) in mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        let bytes = (mip.width as usize)
            .checked_mul(mip.height as usize)
            .and_then(|n| n.checked_mul(mip.channels.count()));
        if size != expected
            || mip.width == 0
            || mip.height == 0
            || mip.width > max
            || mip.height > max
            || mip.channels != first.channels
            || bytes != Some(mip.pixels.len())
        {
            return Err(Error::Format(format!(
                "invalid mipmap {level}: {}×{} (GPU limit {max})",
                mip.width, mip.height
            )));
        }
        if size == (1, 1) && level + 1 != mips.len() {
            return Err(Error::Format("mipmaps continue past 1×1".into()));
        }
        expected = ((mip.width / 2).max(1), (mip.height / 2).max(1));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_budget_bounds_unique_texture_allocations() {
        let mut allocated = 0;
        let half = BUDGET / 2;
        assert!(reserve(&mut allocated, half).is_ok());
        assert!(reserve(&mut allocated, BUDGET - half).is_ok());
        assert!(reserve(&mut allocated, 4).is_err());
        assert_eq!(allocated, BUDGET);
        assert!(reserve(&mut allocated, usize::MAX).is_err());
    }

    fn mip(w: u32, h: u32) -> tex::Mip {
        tex::Mip {
            width: w,
            height: h,
            channels: Channels::Rgba,
            pixels: vec![0; (w * h * 4) as usize],
        }
    }

    #[test]
    fn uploads_require_a_complete_and_consistent_mipmap_chain() {
        assert!(validate_mips(&[mip(8, 4), mip(4, 2), mip(2, 1), mip(1, 1)], 4096).is_ok());
        assert!(validate_mips(&[mip(8, 4)], 4).is_err());
        assert!(validate_mips(&[mip(8, 4), mip(3, 2)], 4096).is_err());
        assert!(validate_mips(&[mip(1, 1), mip(1, 1)], 4096).is_err());
        assert!(validate_mips(&[mip(0, 1)], 4096).is_err());
        let mut short = mip(4, 4);
        short.pixels.pop();
        assert!(validate_mips(&[short], 4096).is_err());
        let mut different = mip(2, 2);
        different.channels = Channels::R;
        different.pixels.truncate(4);
        assert!(validate_mips(&[mip(4, 4), different], 4096).is_err());
    }

    #[test]
    fn downsample_handles_alpha_nearest_and_malformed_mips_safely() {
        let mut big = mip(8, 4);
        for px in big.pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[100, 150, 200, 255]);
        }
        let ds = downsample_mip(&big, 4, false).unwrap().expect("should downscale 8x4 to 4x2");
        assert_eq!((ds.width, ds.height), (4, 2));
        assert_eq!(ds.pixels.len(), 4 * 2 * 4);
        assert_eq!(&ds.pixels[..4], &[100, 150, 200, 255]);
        assert!(downsample_mip(&big, 8, false).unwrap().is_none());

        // Premultiplied-alpha weighting: opaque bright pixel next to transparent black must not darken RGB.
        let mut edge = mip(2, 2);
        edge.pixels[0..4].copy_from_slice(&[240, 200, 160, 255]);
        // Remaining 3 pixels stay [0, 0, 0, 0]
        let ds_edge = downsample_mip(&edge, 1, false).unwrap().unwrap();
        assert_eq!(&ds_edge.pixels[0..3], &[240, 200, 160]);
        assert_eq!(ds_edge.pixels[3], 64);

        // Nearest-neighbor mode must preserve discrete colors without averaging.
        let mut mask = mip(4, 2);
        for (i, px) in mask.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px.copy_from_slice(if i % 2 == 0 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
        }
        let ds_near = downsample_mip(&mask, 2, true).unwrap().unwrap();
        for px in ds_near.pixels.as_chunks::<4>().0 {
            assert!(px == &[255, 0, 0, 255] || px == &[0, 0, 255, 255]);
        }

        // Malformed/truncated and zero-height mips must return Err instead of panicking.
        let mut truncated = mip(8, 4);
        truncated.pixels.truncate(16);
        assert!(downsample_mip(&truncated, 4, false).is_err());
        let zero_h = tex::Mip { width: 8, height: 0, channels: Channels::Rgba, pixels: Vec::new() };
        assert!(downsample_mip(&zero_h, 4, false).is_err());
    }
}
