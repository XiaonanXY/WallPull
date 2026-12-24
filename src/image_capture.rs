use crate::clipboard::copy_png_bytes_direct;
use crate::settings::cache_root;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

pub fn load_oriented_image_with_flag(path: &Path) -> Result<(DynamicImage, bool), String> {
    let pure_res = (|| -> Result<(DynamicImage, bool), String> {
        let reader = ImageReader::open(path)
            .map_err(|e| format!("打开原图文件失败：{e}"))?
            .with_guessed_format()
            .map_err(|e| format!("识别原图格式失败：{e}"))?;
        let mut decoder = reader
            .into_decoder()
            .map_err(|e| format!("解析原图解码器失败：{e}"))?;
        let orientation = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut img =
            DynamicImage::from_decoder(decoder).map_err(|e| format!("解码原图失败：{e}"))?;
        let transformed = orientation != image::metadata::Orientation::NoTransforms;
        if transformed {
            img.apply_orientation(orientation);
        }
        Ok((img, transformed))
    })();
    if pure_res.is_ok() {
        return pure_res;
    }
    if let Some(ffmpeg) = crate::media::find_executable("ffmpeg.exe") {
        static DEC_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let tmp_png = std::env::temp_dir().join(format!(
            "wallpull_ffdec_{}_{}.png",
            std::process::id(),
            DEC_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let args = crate::process_runner::os_args([
            "-y",
            "-v",
            "error",
            "-i",
            &path.to_string_lossy(),
            "-frames:v",
            "1",
            &tmp_png.to_string_lossy(),
        ]);
        let ok = matches!(
            crate::process_runner::run_status(
                &ffmpeg,
                &args,
                None,
                std::time::Duration::from_secs(30),
                None,
            ),
            Ok(true)
        );
        let decoded = if ok && tmp_png.is_file() {
            image::open(&tmp_png).ok()
        } else {
            None
        };
        let _ = fs::remove_file(&tmp_png);
        if let Some(img) = decoded {
            return Ok((img, true));
        }
    }
    pure_res
}

pub fn load_oriented_image(path: &Path) -> Result<DynamicImage, String> {
    load_oriented_image_with_flag(path).map(|(img, _)| img)
}

pub fn prune_dir_keep_newest(dir: &Path, keep_path: Option<&Path>, max_keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<_> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if keep_path.is_some_and(|k| k == p) {
                return None;
            }
            let meta = e.metadata().ok()?;
            meta.is_file()
                .then(|| (meta.modified().unwrap_or(UNIX_EPOCH), p))
        })
        .collect();
    files.sort_by_key(|(mtime, _)| std::cmp::Reverse(*mtime));
    let keep_other = if keep_path.is_some() {
        max_keep.saturating_sub(1)
    } else {
        max_keep
    };
    for (_, p) in files.into_iter().skip(keep_other) {
        let _ = fs::remove_file(p);
    }
}

pub fn decode_base64_png_data_url(input: &str) -> Result<Vec<u8>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("图片数据为空。".into());
    }
    let b64 = if let Some(rest) = trimmed.strip_prefix("data:") {
        let (hdr, data) = rest
            .split_once(',')
            .ok_or_else(|| "无效的 Data URL 格式。".to_string())?;
        if !hdr.to_ascii_lowercase().contains("base64") {
            return Err("仅支持 Base64 编码的 PNG 图片数据。".into());
        }
        data
    } else {
        trimmed
    };
    let bytes = decode_base64_str(b64)?;
    if bytes.len() > MAX_PNG_BYTES {
        return Err("PNG 图像体积超过 64 MB 上限。".into());
    }
    if bytes.get(..8) != Some(&PNG_MAGIC[..]) {
        return Err("数据并非有效的 PNG 图像格式。".into());
    }
    Ok(bytes)
}

/// Streaming Base64 decoder: skips ASCII whitespace in-place with zero intermediate copy.
fn decode_base64_str(raw: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((raw.len() / 4).saturating_mul(3).min(MAX_PNG_BYTES + 4));
    let (mut quad, mut qlen, mut saw_pad) = ([0u8; 4], 0usize, false);
    for &b in raw.as_bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if saw_pad {
            return Err("Base64 填充字符位置不合法。".into());
        }
        quad[qlen] = b;
        qlen += 1;
        if qlen == 4 {
            let (a, bv, c_pad, d_pad) = (
                b64_val(quad[0])?,
                b64_val(quad[1])?,
                quad[2] == b'=',
                quad[3] == b'=',
            );
            if c_pad && !d_pad {
                return Err("Base64 填充字符格式错误。".into());
            }
            let (c, d) = (
                if c_pad { 0 } else { b64_val(quad[2])? },
                if d_pad { 0 } else { b64_val(quad[3])? },
            );
            out.push((a << 2) | (bv >> 4));
            if !c_pad {
                out.push((bv << 4) | (c >> 2));
            }
            if !d_pad {
                out.push((c << 6) | d);
            }
            if out.len() > MAX_PNG_BYTES {
                return Err("PNG 图像体积超过 64 MB 上限。".into());
            }
            if c_pad || d_pad {
                saw_pad = true;
            }
            qlen = 0;
        }
    }
    if qlen != 0 || out.is_empty() {
        return Err("Base64 图片数据长度不合法。".into());
    }
    Ok(out)
}

#[inline]
fn b64_val(b: u8) -> Result<u8, String> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err("Base64 图片数据包含非法字符。".into()),
    }
}

pub fn sanitize_png_stem(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trunc: String = cleaned.trim_matches([' ', '.']).chars().take(64).collect();
    if trunc.is_empty() {
        "wallpull-capture".into()
    } else if crate::actions::is_windows_reserved_name(&trunc) {
        format!("wp_{trunc}")
    } else {
        trunc
    }
}

fn write_unique_png_atomic(dir: &Path, stem: &str, png_bytes: &[u8]) -> Result<PathBuf, String> {
    let safe = sanitize_png_stem(stem);
    for idx in 0..=9999usize {
        let cand = dir.join(if idx == 0 {
            format!("{safe}.png")
        } else {
            format!("{safe}_{idx}.png")
        });
        match OpenOptions::new().write(true).create_new(true).open(&cand) {
            Ok(mut f) => {
                f.write_all(png_bytes)
                    .map_err(|e| format!("写入 PNG 文件失败：{e}"))?;
                return Ok(cand);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("写入 PNG 文件失败：{e}")),
        }
    }
    let dest = dir.join(format!(
        "{safe}_{}.png",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    ));
    fs::write(&dest, png_bytes).map_err(|e| format!("写入 PNG 文件失败：{e}"))?;
    Ok(dest)
}

pub fn save_png_bytes_to_dir(
    png_bytes: &[u8],
    dir: &Path,
    stem: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建导出目录失败：{e}"))?;
    write_unique_png_atomic(dir, stem, png_bytes)
}

pub fn copy_png_bytes_to_clipboard(png_bytes: &[u8], stem: &str) -> Result<PathBuf, String> {
    let staging = cache_root().join("frame-captures");
    fs::create_dir_all(&staging).map_err(|e| format!("创建截帧暂存目录失败：{e}"))?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let file_path =
        write_unique_png_atomic(&staging, &format!("{}_{ts}", sanitize_png_stem(stem)), png_bytes)?;
    copy_png_bytes_direct(png_bytes, &file_path)?;
    prune_dir_keep_newest(&staging, Some(&file_path), 5);
    Ok(file_path)
}

pub fn compute_pixel_crop_rect(
    img_w: u32,
    img_h: u32,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> (u32, u32, u32, u32) {
    let (max_w, max_h) = (img_w.max(1), img_h.max(1));
    let clamp01 = |v: f64, def: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { def };
    let px = (clamp01(x, 0.0) * max_w as f64)
        .round()
        .clamp(0.0, max_w.saturating_sub(1) as f64) as u32;
    let py = (clamp01(y, 0.0) * max_h as f64)
        .round()
        .clamp(0.0, max_h.saturating_sub(1) as f64) as u32;
    let pw = (clamp01(w, 1.0) * max_w as f64)
        .round()
        .max(1.0)
        .min((max_w - px) as f64) as u32;
    let ph = (clamp01(h, 1.0) * max_h as f64)
        .round()
        .max(1.0)
        .min((max_h - py) as f64) as u32;
    (px, py, pw, ph)
}

fn crop_dynamic_image_to_png(
    img: &DynamicImage,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(Vec<u8>, u32, u32), String> {
    if img.width() == 0 || img.height() == 0 {
        return Err("原图尺寸无效，无法裁切。".into());
    }
    let (px, py, pw, ph) = compute_pixel_crop_rect(img.width(), img.height(), x, y, w, h);
    let mut buf = Vec::new();
    img.crop_imm(px, py, pw, ph)
        .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .map_err(|e| format!("编码裁切 PNG 失败：{e}"))?;
    Ok((buf, pw, ph))
}

pub fn crop_image_file_normalized(
    path: &Path,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(Vec<u8>, u32, u32), String> {
    crop_dynamic_image_to_png(&load_oriented_image(path)?, x, y, w, h)
}

pub fn crop_png_bytes_normalized(
    png_bytes: &[u8],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(Vec<u8>, u32, u32), String> {
    if png_bytes.get(..8) == Some(&PNG_MAGIC[..])
        && let Ok((rw, rh)) =
            ImageReader::with_format(Cursor::new(png_bytes), ImageFormat::Png).into_dimensions()
        && rw > 0
        && rh > 0
        && compute_pixel_crop_rect(rw, rh, x, y, w, h) == (0, 0, rw, rh)
    {
        return Ok((png_bytes.to_vec(), rw, rh));
    }
    crop_dynamic_image_to_png(
        &image::load_from_memory(png_bytes)
            .map_err(|e| format!("解析 PNG 字节流失败：{e}"))?,
        x,
        y,
        w,
        h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_b64(bytes: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in bytes.chunks(3) {
            let n = ((c[0] as u32) << 16)
                | (c.get(1).map_or(0, |&b| (b as u32) << 8))
                | (c.get(2).map_or(0, |&b| b as u32));
            out.push(T[((n >> 18) & 63) as usize] as char);
            out.push(T[((n >> 12) & 63) as usize] as char);
            out.push(if c.len() > 1 {
                T[((n >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if c.len() > 2 {
                T[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    #[test]
    fn decodes_valid_png_and_rejects_invalid_magic() {
        let raw = [&PNG_MAGIC[..], &[1, 2, 3, 4, 5]].concat();
        assert_eq!(
            decode_base64_png_data_url(&format!("data:image/png;base64,{}", encode_b64(&raw)))
                .unwrap(),
            raw
        );
        assert!(
            decode_base64_png_data_url(&format!(
                "data:image/png;base64,{}",
                encode_b64(b"NOT_A_PNG_FILE")
            ))
            .is_err()
        );
    }

    #[test]
    fn sanitizes_stem_and_deduplicates_path() {
        assert_eq!(
            (
                sanitize_png_stem("a<b>:c/d\\e|?*.").as_str(),
                sanitize_png_stem("   ... ").as_str()
            ),
            ("a_b__c_d_e___", "wallpull-capture")
        );
        let dir = std::env::temp_dir().join(format!("wallpull_png_unique_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (p1, p2) = (
            save_png_bytes_to_dir(&PNG_MAGIC, &dir, "demo").unwrap(),
            save_png_bytes_to_dir(&PNG_MAGIC, &dir, "demo").unwrap(),
        );
        assert!(p1 != p2 && p2.file_name().unwrap().to_string_lossy().contains("demo_1.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crop_preserves_full_native_resolution_and_subrect() {
        assert_eq!(
            compute_pixel_crop_rect(3840, 2160, 0.0, 0.0, 1.0, 1.0),
            (0, 0, 3840, 2160)
        );
        assert_eq!(
            compute_pixel_crop_rect(3840, 2160, 0.25, 0.5, 0.5, 0.25),
            (960, 1080, 1920, 540)
        );
        assert_eq!(
            compute_pixel_crop_rect(3840, 2160, f64::NAN, f64::INFINITY, f64::NAN, -1.0),
            (0, 0, 3840, 1)
        );
        let mut src_png = Vec::new();
        DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            120,
            80,
            image::Rgba([40, 120, 220, 255]),
        ))
        .write_to(&mut Cursor::new(&mut src_png), ImageFormat::Png)
        .unwrap();
        let (full, fw, fh) = crop_png_bytes_normalized(&src_png, 0.0, 0.0, 1.0, 1.0).unwrap();
        assert_eq!((fw, fh, full == src_png), (120, 80, true));
        let tmp =
            std::env::temp_dir().join(format!("wallpull_crop_src_{}.png", std::process::id()));
        fs::write(&tmp, &src_png).unwrap();
        let (sub, sw, sh) = crop_image_file_normalized(&tmp, 0.25, 0.25, 0.5, 0.5).unwrap();
        let dec = image::load_from_memory(&sub).unwrap();
        assert_eq!((sw, sh, dec.width(), dec.height()), (60, 40, 60, 40));
        let _ = fs::remove_file(&tmp);
    }
}
