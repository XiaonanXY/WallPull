use crate::image_capture::load_oriented_image_with_flag;
use crate::models::clean_path_str;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder, ImageFormat, RgbaImage};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, POINT};
use windows::Win32::Graphics::Gdi::{BI_BITFIELDS, BITMAPV5HEADER, LCS_GM_IMAGES};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::DROPFILES;
use windows::core::w;

const CF_HDROP_ID: u32 = 15;
const CF_DIBV5_ID: u32 = 17;
const CF_UNICODETEXT_ID: u32 = 13;
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

struct ClipboardGuard;
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: guard is only constructed after a successful `OpenClipboard`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn open_clipboard_with_retry() -> Result<ClipboardGuard, String> {
    for attempt in 0..6 {
        // SAFETY: `OpenClipboard(None)` acquires system clipboard for the current thread.
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Ok(ClipboardGuard);
        }
        if attempt < 5 {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    Err("无法打开 Windows 剪贴板，可能被其他程序占用。".into())
}

fn set_clipboard_bytes(format: u32, data: &[u8]) -> Result<(), String> {
    let mem = alloc_hglobal_bytes(data)?;
    // SAFETY: clipboard is open via `ClipboardGuard`; ownership transfers to OS on success.
    if unsafe { SetClipboardData(format, Some(HANDLE(mem.0))) }.is_err() {
        unsafe {
            let _ = GlobalFree(Some(mem));
        }
        return Err("写入系统剪贴板数据失败。".into());
    }
    Ok(())
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("复制内容为空。".into());
    }
    let wide: Vec<u16> = OsStr::new(text).encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a contiguous `u16` slice; viewing as bytes respects alignment (align 1).
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    let _clip = open_clipboard_with_retry()?;
    unsafe {
        let _ = EmptyClipboard();
    }
    set_clipboard_bytes(CF_UNICODETEXT_ID, bytes)
}

fn write_clipboard_payload(
    hdrop_path: &Path,
    image_payload: Option<(&[u8], &[u8])>,
) -> Result<(), String> {
    let hdrop_bytes = build_cf_hdrop_bytes(hdrop_path);
    let _clip = open_clipboard_with_retry()?;
    if unsafe { EmptyClipboard() }.is_err() {
        return Err("清空 Windows 剪贴板失败。".into());
    }
    if let Some((png_bytes, dibv5_bytes)) = image_payload {
        let png_fmt = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        if png_fmt != 0 {
            let _ = set_clipboard_bytes(png_fmt, png_bytes);
        }
        let _ = set_clipboard_bytes(CF_DIBV5_ID, dibv5_bytes);
    }
    set_clipboard_bytes(CF_HDROP_ID, &hdrop_bytes)
}

pub fn copy_media_to_clipboard(target_path: &Path, is_image: bool) -> Result<(), String> {
    if !target_path.is_file() {
        return Err(format!("原始壁纸文件已不存在：{}", target_path.display()));
    }
    let full_path =
        std::path::absolute(target_path).unwrap_or_else(|_| target_path.to_path_buf());
    let image_payload = if is_image {
        match prepare_image_clipboard_buffers(&full_path) {
            Ok(bufs) => Some(bufs),
            Err(_) if crate::media::detect_media_type(&full_path) == Some("image") => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    write_clipboard_payload(
        &full_path,
        image_payload
            .as_ref()
            .map(|(p, d)| (p.as_slice(), d.as_slice())),
    )
}

/// Writes already-encoded PNG bytes directly to clipboard (PNG + DIBV5 + CF_HDROP) without re-reading disk.
pub fn copy_png_bytes_direct(png_bytes: &[u8], hdrop_path: &Path) -> Result<(), String> {
    let rgba = image::load_from_memory_with_format(png_bytes, ImageFormat::Png)
        .or_else(|_| image::load_from_memory(png_bytes))
        .map_err(|e| format!("解析 PNG 图像失败：{e}"))?
        .to_rgba8();
    let dib = build_dibv5_from_rgba(&rgba)?;
    write_clipboard_payload(hdrop_path, Some((png_bytes, &dib)))
}

fn build_cf_hdrop_bytes(path: &Path) -> Vec<u8> {
    let clean = clean_path_str(path);
    let wide: Vec<u16> = OsStr::new(&clean)
        .encode_wide()
        .chain([0u16, 0u16])
        .collect();
    let hdr = size_of::<DROPFILES>();
    let mut buf = vec![0u8; hdr + wide.len() * 2];
    let df = DROPFILES {
        pFiles: hdr as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: false.into(),
        fWide: true.into(),
    };
    // SAFETY: `buf` is at least `size_of::<DROPFILES>() + wide.len() * 2` bytes.
    unsafe {
        std::ptr::write_unaligned(buf.as_mut_ptr().cast::<DROPFILES>(), df);
        std::ptr::copy_nonoverlapping(
            wide.as_ptr().cast::<u8>(),
            buf.as_mut_ptr().add(hdr),
            wide.len() * 2,
        );
    }
    buf
}

fn alloc_hglobal_bytes(data: &[u8]) -> Result<HGLOBAL, String> {
    // SAFETY: allocates `data.len()` bytes of moveable global memory, copies `data`, and unlocks.
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, data.len())
            .map_err(|e| format!("分配剪贴板内存失败：{e}"))?;
        let ptr = GlobalLock(hglobal).cast::<u8>();
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return Err("锁定剪贴板内存失败。".into());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        let _ = GlobalUnlock(hglobal);
        Ok(hglobal)
    }
}

fn build_dibv5_from_rgba(rgba_img: &RgbaImage) -> Result<Vec<u8>, String> {
    let (w, h) = (rgba_img.width(), rgba_img.height());
    if w == 0 || h == 0 {
        return Err("图像尺寸无效，无法写入剪贴板。".into());
    }
    let bi_w = i32::try_from(w).map_err(|_| "图像宽度超出剪贴板上限。")?;
    let bi_h = i32::try_from(h).map_err(|_| "图像高度超出剪贴板上限。")?;
    let row_bytes = (w as usize).checked_mul(4).ok_or("图像行字节溢出。")?;
    let pixel_bytes = row_bytes
        .checked_mul(h as usize)
        .ok_or("图像像素体积溢出。")?;
    let bi_size_img =
        u32::try_from(pixel_bytes).map_err(|_| "图像体积超过 Windows DIB 4GB 上限。")?;
    let hdr_size = size_of::<BITMAPV5HEADER>();
    let total_bytes = hdr_size
        .checked_add(pixel_bytes)
        .ok_or("剪贴板缓冲区大小溢出。")?;
    let mut dib = vec![0u8; total_bytes];
    let header = BITMAPV5HEADER {
        bV5Size: hdr_size as u32,
        bV5Width: bi_w,
        bV5Height: bi_h,
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: BI_BITFIELDS,
        bV5SizeImage: bi_size_img,
        bV5RedMask: 0x00FF_0000,
        bV5GreenMask: 0x0000_FF00,
        bV5BlueMask: 0x0000_00FF,
        bV5AlphaMask: 0xFF00_0000,
        bV5CSType: 0x7352_4742,
        bV5Intent: LCS_GM_IMAGES as u32,
        ..Default::default()
    };
    // SAFETY: `dib` has length `hdr_size + pixel_bytes >= size_of::<BITMAPV5HEADER>()`.
    unsafe {
        std::ptr::write_unaligned(dib.as_mut_ptr().cast::<BITMAPV5HEADER>(), header);
    }
    let raw = rgba_img.as_raw();
    for (y, dst_row) in dib[hdr_size..].chunks_exact_mut(row_bytes).enumerate() {
        let src_row = &raw[(h as usize - 1 - y) * row_bytes..(h as usize - y) * row_bytes];
        for (s, d) in src_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
        {
            *d = [s[2], s[1], s[0], s[3]];
        }
    }
    Ok(dib)
}

fn prepare_image_clipboard_buffers(path: &Path) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (img, transformed) = load_oriented_image_with_flag(path)?;
    let rgba_img = img.to_rgba8();
    let (w, h) = (rgba_img.width(), rgba_img.height());
    let dib = build_dibv5_from_rgba(&rgba_img)?;
    // Fast path: reuse raw PNG bytes ONLY when no EXIF orientation transform was applied.
    let png_bytes = match (!transformed)
        .then(|| std::fs::read(path))
        .and_then(Result::ok)
    {
        Some(raw) if raw.get(..8) == Some(&PNG_MAGIC[..]) => raw,
        _ => {
            let mut buf =
                Vec::with_capacity((w as usize).saturating_mul(h as usize).min(4 * 1024 * 1024));
            PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Sub)
                .write_image(rgba_img.as_raw(), w, h, ColorType::Rgba8.into())
                .map_err(|e| e.to_string())?;
            buf
        }
    };
    Ok((png_bytes, dib))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dibv5_rejects_zero_dimensions_and_swizzles_bgra() {
        assert!(build_dibv5_from_rgba(&RgbaImage::new(0, 10)).is_err());
        assert!(build_dibv5_from_rgba(&RgbaImage::new(10, 0)).is_err());
        let dib =
            build_dibv5_from_rgba(&RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 255])))
                .unwrap();
        assert_eq!(
            &dib[size_of::<BITMAPV5HEADER>()..size_of::<BITMAPV5HEADER>() + 4],
            &[30, 20, 10, 255]
        );
    }

    #[test]
    fn hdrop_strips_windows_verbatim_prefix() {
        let bytes = build_cf_hdrop_bytes(Path::new(r"\\?\C:\Temp\demo.png"));
        let wide: Vec<u16> = bytes[size_of::<DROPFILES>()..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let s = String::from_utf16_lossy(&wide);
        assert!(
            s.starts_with(r"C:\Temp\demo.png") && !s.contains(r"\\?\"),
            "unexpected hdrop path: {s:?}"
        );
    }
}
