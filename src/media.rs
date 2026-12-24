use crate::image_capture::load_oriented_image;
use crate::models::{MediaInfo, clean_path_str};
use crate::process_runner::{os_args, run_output, run_status};
use crate::settings::{cache_root, replace_file_with_retry};
use image::codecs::{
    ico::{IcoEncoder, IcoFrame},
    jpeg::JpegEncoder,
    png::PngEncoder,
};
use image::metadata::Orientation;
use image::{
    ColorType, DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader,
    imageops::FilterType,
};
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_THUMB_EDGE: u32 = 800;
const THUMB_FFMPEG_ARGS: &[&str] = &[
    "-frames:v",
    "1",
    "-vf",
    "scale='min(800,iw)':'min(800,ih)':force_original_aspect_ratio=decrease:flags=bicubic",
    "-q:v",
    "4",
];
const CLIP_FFMPEG_ARGS: &[&str] = &[
    "-t",
    "8",
    "-an",
    "-vf",
    "scale='max(2,trunc(iw*min(1,min(640/iw,640/ih))/2)*2)':'max(2,trunc(ih*min(1,min(640/iw,640/ih))/2)*2)':flags=fast_bilinear,fps=24",
    "-c:v",
    "libx264",
    "-preset",
    "superfast",
    "-crf",
    "25",
    "-threads",
    "2",
    "-pix_fmt",
    "yuv420p",
    "-movflags",
    "+faststart",
];
const FTYP_IMAGE_BRANDS: &[&[u8; 4]] = &[
    b"avif", b"avis", b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"mif1", b"msf1",
    b"miaf", b"jp2 ",
];
const FTYP_AUDIO_BRANDS: &[&[u8; 4]] = &[b"M4A ", b"M4B ", b"M4P ", b"M4R ", b"f4a ", b"3ga "];

static TMP_MEDIA_SEQ: AtomicU64 = AtomicU64::new(1);
static CUSTOM_FFMPEG_OVERRIDE: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();
static EXE_CACHE: OnceLock<RwLock<HashMap<String, Option<PathBuf>>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegStatus {
    pub available: bool,
    pub ffmpeg_path: Option<String>,
    pub ffprobe_available: bool,
    pub ffprobe_path: Option<String>,
    pub source: String,
    pub tools_dir: String,
    pub custom_path: Option<String>,
}

#[derive(Debug, Default)]
struct Mp4Meta {
    width: i32,
    height: i32,
    duration: Option<f64>,
    saw_video: bool,
    saw_audio: bool,
}

fn custom_override_lock() -> &'static RwLock<Option<PathBuf>> {
    CUSTOM_FFMPEG_OVERRIDE.get_or_init(|| RwLock::new(None))
}

fn exe_cache() -> &'static RwLock<HashMap<String, Option<PathBuf>>> {
    EXE_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn set_custom_ffmpeg_override(path: Option<&str>) {
    let next = path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    if let Ok(mut guard) = custom_override_lock().write() {
        *guard = next;
    }
    if let Ok(mut cache) = exe_cache().write() {
        cache.clear();
    }
}

fn resolve_custom_executable(exe_name: &str, custom: &Path) -> Option<PathBuf> {
    if !custom.is_file() {
        return None;
    }
    if exe_name.eq_ignore_ascii_case("ffmpeg.exe") {
        let ok = custom
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("ffmpeg.exe"));
        return ok.then(|| custom.to_path_buf());
    }
    if exe_name.eq_ignore_ascii_case("ffprobe.exe") {
        let sibling = custom.parent()?.join("ffprobe.exe");
        return sibling.is_file().then_some(sibling);
    }
    None
}

fn locate_executable_with_source(
    exe_name: &str,
    custom_override: Option<&Path>,
) -> Option<(PathBuf, &'static str)> {
    if let Some(found) = custom_override.and_then(|c| resolve_custom_executable(exe_name, c)) {
        return Some((found, "custom"));
    }
    if let Ok(cur) = std::env::current_exe()
        && let Some(dir) = cur.parent()
    {
        for p in [dir.join("Tools").join(exe_name), dir.join(exe_name)] {
            if p.is_file() {
                return Some((p, "bundled"));
            }
        }
    }
    let tools_root = crate::settings::local_app_data_root().join("Tools");
    for p in [
        tools_root.join(exe_name),
        tools_root.join("builtin-ffmpeg").join(exe_name),
    ] {
        if p.is_file() {
            return Some((p, "local"));
        }
    }
    std::env::var_os("PATH")
        .and_then(|v| {
            std::env::split_paths(&v)
                .map(|d| d.join(exe_name))
                .find(|p| p.is_file())
        })
        .map(|p| (p, "path"))
}

pub fn find_executable(exe_name: &str) -> Option<PathBuf> {
    let key = exe_name.to_ascii_lowercase();
    if let Ok(g) = exe_cache().read()
        && let Some(Some(p)) = g.get(&key)
        && p.is_file()
    {
        return Some(p.clone());
    }
    let custom = custom_override_lock()
        .read()
        .ok()
        .and_then(|g| g.clone());
    let found = locate_executable_with_source(exe_name, custom.as_deref()).map(|(p, _)| p);
    if let Some(ref path) = found
        && let Ok(mut g) = exe_cache().write()
    {
        g.insert(key, Some(path.clone()));
    }
    found
}

pub fn detect_ffmpeg_status(custom_path: Option<&str>) -> FfmpegStatus {
    let clean_custom = custom_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let custom_buf = clean_custom.as_deref().map(PathBuf::from);
    let ff = locate_executable_with_source("ffmpeg.exe", custom_buf.as_deref());
    let fp = locate_executable_with_source("ffprobe.exe", custom_buf.as_deref());
    if let Ok(mut g) = exe_cache().write() {
        match &ff {
            Some((p, _)) => {
                g.insert("ffmpeg.exe".into(), Some(p.clone()));
            }
            None => {
                g.remove("ffmpeg.exe");
            }
        }
        match &fp {
            Some((p, _)) => {
                g.insert("ffprobe.exe".into(), Some(p.clone()));
            }
            None => {
                g.remove("ffprobe.exe");
            }
        }
    }
    let (available, ffmpeg_path, source) = match ff {
        Some((p, src)) => (true, Some(clean_path_str(&p)), src.to_string()),
        None => (false, None, "missing".to_string()),
    };
    FfmpegStatus {
        available,
        ffmpeg_path,
        ffprobe_available: fp.is_some(),
        ffprobe_path: fp.map(|(p, _)| clean_path_str(&p)),
        source,
        tools_dir: clean_path_str(&crate::settings::preferred_tools_dir()),
        custom_path: clean_custom,
    }
}

pub fn detect_media_type(path: &Path) -> Option<&'static str> {
    if !path.is_file() {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "mp3" | "wav" | "ogg" | "flac" | "m4a" | "m4b" | "m4r" | "mka" | "aac" | "opus" | "wma"
    ) {
        return None;
    }
    if matches!(ext.as_str(), "heic" | "heif" | "avif") {
        return Some("image");
    }
    let mut hdr = [0u8; 16];
    let n = File::open(path).ok()?.read(&mut hdr).ok()?;
    let b = &hdr[..n];
    if is_image_signature(b) {
        Some("image")
    } else if is_video_signature(b) {
        Some("video")
    } else {
        detect_by_extension(path)
    }
}

pub fn is_recognized_media_path(path: &Path) -> bool {
    detect_by_extension(path).is_some()
}

fn detect_by_extension(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "heic" | "heif"
        | "avif" => Some("image"),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "wmv" | "flv" | "mpeg" | "mpg" => {
            Some("video")
        }
        _ => None,
    }
}

fn ftyp_brand(b: &[u8]) -> Option<&[u8; 4]> {
    (b.len() >= 12 && &b[4..8] == b"ftyp")
        .then(|| b[8..12].try_into().ok())
        .flatten()
}

fn is_image_signature(b: &[u8]) -> bool {
    if b.starts_with(&[0xFF, 0xD8, 0xFF])
        || b.starts_with(b"\x89PNG\r\n\x1A\n")
        || b.starts_with(b"GIF87a")
        || b.starts_with(b"GIF89a")
        || (b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP")
        || ftyp_brand(b).is_some_and(|br| FTYP_IMAGE_BRANDS.contains(&br))
    {
        return true;
    }
    b.len() >= 14
        && &b[..2] == b"BM"
        && u32::from_le_bytes([b[6], b[7], b[8], b[9]]) == 0
        && (14..=4096).contains(&u32::from_le_bytes([b[10], b[11], b[12], b[13]]))
}

fn is_video_signature(b: &[u8]) -> bool {
    if let Some(br) = ftyp_brand(b) {
        return !FTYP_IMAGE_BRANDS.contains(&br) && !FTYP_AUDIO_BRANDS.contains(&br);
    }
    b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
        || (b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"AVI ")
}

/// Header-only EXIF-orientation-aware image dimension reader (swaps W/H on 90°/270° rotations without decoding pixels).
pub fn read_image_dimensions(path: &Path) -> (i32, i32) {
    if let Ok(reader) = ImageReader::open(path).and_then(|r| r.with_guessed_format())
        && let Ok(mut dec) = reader.into_decoder()
    {
        let (mut w, mut h) = dec.dimensions();
        if matches!(
            dec.orientation().unwrap_or(Orientation::NoTransforms),
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        ) {
            std::mem::swap(&mut w, &mut h);
        }
        if w > 0 && h > 0 {
            return (w as i32, h as i32);
        }
    }
    match image::image_dimensions(path) {
        Ok((w, h)) if w > 0 && h > 0 => (w as i32, h as i32),
        _ => (0, 0),
    }
}

pub fn probe_or_fallback(path: &Path, ffprobe_path: Option<&Path>) -> MediaInfo {
    probe_or_fallback_cancellable(path, ffprobe_path, None)
}

pub fn probe_or_fallback_cancellable(
    path: &Path,
    ffprobe_path: Option<&Path>,
    cancel: Option<&AtomicBool>,
) -> MediaInfo {
    probe_media_full_cancellable(path, ffprobe_path, cancel).0
}

/// Single-pass media probe returning `(MediaInfo, Option<has_audio>)`.
/// `has_audio` is `None` when unknown (e.g. non-MP4 video without `ffprobe`), preventing cache poisoning.
pub fn probe_media_full_cancellable(
    path: &Path,
    ffprobe_path: Option<&Path>,
    cancel: Option<&AtomicBool>,
) -> (MediaInfo, Option<bool>) {
    let file_size = fs::metadata(path).map_or(0, |m| m.len() as i64);
    if detect_media_type(path) == Some("image") {
        let (mut width, mut height) = read_image_dimensions(path);
        if (width <= 0 || height <= 0)
            && let Some(ffprobe) = ffprobe_path
            && let Some((info, _)) = probe_with_ffprobe(ffprobe, path, file_size, cancel)
        {
            width = info.width;
            height = info.height;
        }
        return (
            MediaInfo {
                width,
                height,
                duration_seconds: None,
                file_size,
            },
            None,
        );
    }
    let mp4_fallback = probe_mp4_metadata(path).map(|mp4| {
        let audio = if mp4.saw_audio {
            Some(true)
        } else if mp4.saw_video {
            Some(false)
        } else {
            None
        };
        (
            MediaInfo {
                width: mp4.width,
                height: mp4.height,
                duration_seconds: mp4.duration,
                file_size,
            },
            audio,
        )
    });
    if let Some((ref info, audio)) = mp4_fallback
        && info.width > 0
        && info.height > 0
        && (info.duration_seconds.is_some() || ffprobe_path.is_none())
    {
        return (info.clone(), audio);
    }
    if let Some(ffprobe) = ffprobe_path
        && let Some((info, ff_audio)) = probe_with_ffprobe(ffprobe, path, file_size, cancel)
    {
        return (info, ff_audio.or_else(|| mp4_fallback.and_then(|(_, a)| a)));
    }
    if let Some((info, audio)) = mp4_fallback
        && info.width > 0
        && info.height > 0
    {
        return (info, audio);
    }
    (
        MediaInfo {
            width: 0,
            height: 0,
            duration_seconds: None,
            file_size,
        },
        None,
    )
}

fn probe_with_ffprobe(
    ffprobe: &Path,
    path: &Path,
    file_size: i64,
    cancel: Option<&AtomicBool>,
) -> Option<(MediaInfo, Option<bool>)> {
    let mut args = os_args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_streams",
        "-show_format",
    ]);
    args.push(path.as_os_str().to_os_string());
    let output = run_output(ffprobe, &args, None, Duration::from_secs(10), cancel).ok()?;
    if !output.status.success() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let (mut width, mut height, mut duration, mut has_audio) = (0i32, 0i32, None::<f64>, false);
    if let Some(streams) = v.get("streams").and_then(|s| s.as_array()) {
        for s in streams {
            match s.get("codec_type").and_then(|t| t.as_str()) {
                Some("video") if width == 0 => {
                    width = s.get("width").and_then(|n| n.as_i64()).unwrap_or(0) as i32;
                    height = s.get("height").and_then(|n| n.as_i64()).unwrap_or(0) as i32;
                    duration = s
                        .get("duration")
                        .and_then(|d| d.as_str())
                        .and_then(|d| d.parse().ok());
                }
                Some("audio") => has_audio = true,
                _ => {}
            }
        }
    }
    if duration.is_none() {
        duration = v
            .get("format")
            .and_then(|f| f.get("duration"))
            .and_then(|d| d.as_str())
            .and_then(|d| d.parse().ok());
    }
    Some((
        MediaInfo {
            width,
            height,
            duration_seconds: duration.filter(|&d| d > 0.0),
            file_size,
        },
        Some(has_audio),
    ))
}

#[inline]
fn be_u32(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

const MAX_MOOV_BYTES: u64 = 32 * 1024 * 1024;

fn probe_mp4_metadata(path: &Path) -> Option<Mp4Meta> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut out = Mp4Meta::default();
    parse_mp4_top_level(&mut file, 0, file_len, &mut out)?;
    (out.width > 0 || out.duration.is_some() || out.saw_video || out.saw_audio).then_some(out)
}

/// Scans top-level ISO BMFF atoms, reads the entire `moov` atom (<= 32 MB) once into memory,
/// and parses `mvhd` + `trak` (verifying `mdia/hdlr == "vide"`) with zero extra seeks.
fn parse_mp4_top_level(file: &mut File, start: u64, end: u64, out: &mut Mp4Meta) -> Option<()> {
    let (mut pos, mut box_count) = (start, 0usize);
    while pos + 8 <= end && box_count < 4096 {
        box_count += 1;
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut hdr = [0u8; 8];
        if file.read_exact(&mut hdr).is_err() {
            break;
        }
        let (box_size, header_len) = match be_u32(&hdr, 0) {
            1 => {
                if pos + 16 > end {
                    break;
                }
                let mut ext = [0u8; 8];
                file.read_exact(&mut ext).ok()?;
                (u64::from_be_bytes(ext), 16u64)
            }
            0 => (end - pos, 8u64),
            n => (n as u64, 8u64),
        };
        let Some(body_end) = pos.checked_add(box_size) else {
            break;
        };
        if box_size < header_len || body_end <= pos || body_end > end {
            break;
        }
        let body_len = body_end - (pos + header_len);
        if &hdr[4..8] == b"moov" && body_len <= MAX_MOOV_BYTES {
            let mut moov = vec![0u8; body_len as usize];
            if file.read_exact(&mut moov).is_ok() {
                parse_moov_slice(&moov, out);
            }
            break;
        }
        pos = body_end;
    }
    Some(())
}

fn iter_mp4_children(data: &[u8], mut visit: impl FnMut(&[u8; 4], &[u8])) {
    let (mut pos, mut count) = (0usize, 0usize);
    while pos + 8 <= data.len() && count < 4096 {
        count += 1;
        let tag = [data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]];
        let (size, hdr_len) = match be_u32(data, pos) {
            1 => {
                if pos + 16 > data.len() {
                    break;
                }
                let Ok(ext) = usize::try_from(u64::from_be_bytes(
                    data[pos + 8..pos + 16].try_into().unwrap_or([0; 8]),
                )) else {
                    break;
                };
                (ext, 16)
            }
            0 => (data.len() - pos, 8),
            n => (n as usize, 8),
        };
        let Some(end) = pos.checked_add(size) else {
            break;
        };
        if size < hdr_len || end <= pos || end > data.len() {
            break;
        }
        visit(&tag, &data[pos + hdr_len..end]);
        pos = end;
    }
}

fn parse_moov_slice(moov: &[u8], out: &mut Mp4Meta) {
    iter_mp4_children(moov, |tag, body| match tag {
        b"mvhd" if body.len() >= 20 && out.duration.is_none() => {
            out.duration = match body[0] {
                0 if body.len() >= 20 => {
                    let (ts, d) = (be_u32(body, 12), be_u32(body, 16));
                    (ts > 0 && d > 0 && d != u32::MAX).then(|| d as f64 / ts as f64)
                }
                1 if body.len() >= 32 => {
                    let ts = be_u32(body, 20);
                    let d = u64::from_be_bytes(body[24..32].try_into().unwrap_or([0; 8]));
                    (ts > 0 && d > 0 && d != u64::MAX).then(|| d as f64 / ts as f64)
                }
                _ => None,
            };
        }
        b"trak" => {
            let (mut dims, mut is_vide, mut is_soun) = ((0i32, 0i32), false, false);
            iter_mp4_children(body, |ctag, cbody| match ctag {
                b"tkhd" if cbody.len() >= 84 => {
                    let (mat_off, dim_off) = if cbody[0] == 1 { (52, 88) } else { (40, 76) };
                    if cbody.len() >= dim_off + 8 {
                        let (mut w, mut h) = (
                            (be_u32(cbody, dim_off) >> 16) as i32,
                            (be_u32(cbody, dim_off + 4) >> 16) as i32,
                        );
                        if cbody.len() >= mat_off + 20
                            && be_u32(cbody, mat_off) == 0
                            && be_u32(cbody, mat_off + 16) == 0
                            && be_u32(cbody, mat_off + 4) != 0
                            && be_u32(cbody, mat_off + 12) != 0
                        {
                            std::mem::swap(&mut w, &mut h);
                        }
                        if w > 0 && h > 0 {
                            dims = (w, h);
                        }
                    }
                }
                b"mdia" => iter_mp4_children(cbody, |mt, mb| {
                    if mt == b"hdlr" && mb.len() >= 12 {
                        match &mb[8..12] {
                            b"vide" => is_vide = true,
                            b"soun" => is_soun = true,
                            _ => {}
                        }
                    }
                }),
                _ => {}
            });
            if is_soun {
                out.saw_audio = true;
            }
            if is_vide {
                out.saw_video = true;
                if dims.0 > 0 && dims.1 > 0 && (dims.0 > out.width || out.width == 0) {
                    (out.width, out.height) = dims;
                }
            }
        }
        _ => {}
    });
}

pub fn video_has_audio_stream_opt_cancellable(
    path: &Path,
    ffprobe_path: Option<&Path>,
    cancel: Option<&AtomicBool>,
) -> Option<bool> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if matches!(ext.as_str(), "mp4" | "m4v" | "mov")
        && let Some(mp4) = probe_mp4_metadata(path)
    {
        if mp4.saw_audio {
            return Some(true);
        }
        if mp4.saw_video {
            return Some(false);
        }
    }
    if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
        return None;
    }
    let owned_probe = ffprobe_path
        .map(PathBuf::from)
        .or_else(|| find_executable("ffprobe.exe"))?;
    let mut args = os_args([
        "-v",
        "quiet",
        "-select_streams",
        "a:0",
        "-show_entries",
        "stream=codec_type",
        "-of",
        "csv=p=0",
    ]);
    args.push(path.as_os_str().to_os_string());
    let out = run_output(&owned_probe, &args, None, Duration::from_secs(6), cancel).ok()?;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l.trim().eq_ignore_ascii_case("audio"))
    })
}

pub fn video_has_audio_stream_cancellable(
    path: &Path,
    ffprobe_path: Option<&Path>,
    cancel: Option<&AtomicBool>,
) -> bool {
    video_has_audio_stream_opt_cancellable(path, ffprobe_path, cancel).unwrap_or(false)
}

#[cfg(test)]
pub fn video_has_audio_stream(path: &Path, ffprobe_path: Option<&Path>) -> bool {
    video_has_audio_stream_opt_cancellable(path, ffprobe_path, None).unwrap_or(false)
}

pub fn sanitize_cache_key(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn make_unique_temp_path(dir: &Path, ext: &str) -> PathBuf {
    let seq = TMP_MEDIA_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    dir.join(format!(".tmp-{}-{nanos}-{seq}.{ext}", std::process::id()))
}

fn is_cache_fresh(src_meta: &fs::Metadata, dest: &Path) -> bool {
    let Ok(dst_meta) = fs::metadata(dest) else {
        return false;
    };
    if dst_meta.len() == 0 {
        return false;
    }
    match (
        src_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok()),
        dst_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok()),
    ) {
        (Some(sm), Some(dm)) => sm.as_secs().abs_diff(dm.as_secs()) <= 2,
        _ => true,
    }
}

fn finalize_temp_cache_file(
    tmp: &Path,
    dest: &Path,
    src_mtime: Option<SystemTime>,
) -> Option<String> {
    if !fs::metadata(tmp).is_ok_and(|m| m.len() > 0) {
        let _ = fs::remove_file(tmp);
        return None;
    }
    if replace_file_with_retry(tmp, dest).is_ok() || fs::rename(tmp, dest).is_ok() {
        if let Some(mt) = src_mtime
            && let Ok(sf) = fs::OpenOptions::new().write(true).open(dest)
        {
            let _ = sf.set_modified(mt);
        }
    } else {
        let _ = fs::remove_file(tmp);
    }
    dest.is_file().then(|| clean_path_str(dest))
}

fn encode_rust_cover_thumbnail(source_path: &Path, tmp: &Path) -> Option<DynamicImage> {
    let img = load_oriented_image(source_path).ok()?;
    let (ow, oh) = (img.width(), img.height());
    if ow == 0 || oh == 0 {
        return None;
    }
    let resized = if ow > MAX_THUMB_EDGE * 2 || oh > MAX_THUMB_EDGE * 2 {
        let mid = img.resize(MAX_THUMB_EDGE * 2, MAX_THUMB_EDGE * 2, FilterType::Triangle);
        mid.resize(MAX_THUMB_EDGE, MAX_THUMB_EDGE, FilterType::CatmullRom)
    } else if ow > MAX_THUMB_EDGE || oh > MAX_THUMB_EDGE {
        img.resize(MAX_THUMB_EDGE, MAX_THUMB_EDGE, FilterType::CatmullRom)
    } else {
        img
    };
    let (w, h) = (resized.width().max(1), resized.height().max(1));
    let mut enc = JpegEncoder::new_with_quality(BufWriter::new(File::create(tmp).ok()?), 86);
    if let DynamicImage::ImageRgb8(ref rgb) = resized {
        enc.encode(rgb.as_raw(), w, h, ExtendedColorType::Rgb8).ok()?;
    } else {
        let rgba = resized.to_rgba8();
        let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
        for px in rgba.pixels() {
            let [r, g, b, a] = px.0;
            if a == 255 {
                rgb.extend_from_slice(&[r, g, b]);
            } else {
                let (a16, inv) = (a as u16, 255 - a as u16);
                rgb.extend_from_slice(&[
                    ((r as u16 * a16 + 24 * inv + 127) / 255) as u8,
                    ((g as u16 * a16 + 24 * inv + 127) / 255) as u8,
                    ((b as u16 * a16 + 27 * inv + 127) / 255) as u8,
                ]);
            }
        }
        enc.encode(&rgb, w, h, ExtendedColorType::Rgb8).ok()?;
    }
    Some(resized)
}

fn clip_encode_sema() -> &'static (Mutex<usize>, Condvar) {
    static SEMA: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
    SEMA.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

fn existing_cache_file(
    source_path: &Path,
    sub: &str,
    cache_key: &str,
    suffix: &str,
) -> Option<String> {
    let dest = cache_root()
        .join(sub)
        .join(format!("{}{suffix}", sanitize_cache_key(cache_key)));
    is_cache_fresh(&fs::metadata(source_path).ok()?, &dest).then(|| clean_path_str(&dest))
}

pub fn existing_image_thumbnail_path(source_path: &Path, cache_key: &str) -> Option<String> {
    existing_cache_file(source_path, "video-previews", cache_key, "-img-thumb-v3.jpg")
}

pub fn existing_video_preview_path(source_path: &Path, cache_key: &str) -> Option<String> {
    existing_cache_file(source_path, "video-previews", cache_key, "-aspect-v4.jpg")
}

pub fn existing_video_preview_clip_path(source_path: &Path, cache_key: &str) -> Option<String> {
    existing_cache_file(source_path, "video-clips", cache_key, "-aspect-v2.mp4")
}

struct FfmpegJob<'a> {
    ffmpeg: &'a Path,
    source_path: &'a Path,
    seek: Option<&'a str>,
    extra_args: &'a [&'a str],
    tmp: &'a Path,
    timeout: Duration,
    cancel: Option<&'a AtomicBool>,
}

fn run_ffmpeg_media_job(job: &FfmpegJob<'_>, use_hw_decode: bool) -> bool {
    let mut args = vec![OsString::from("-y")];
    if use_hw_decode {
        args.extend(os_args(["-hwaccel", "auto"]));
    }
    if let Some(s) = job.seek {
        args.extend([OsString::from("-ss"), OsString::from(s)]);
    }
    args.extend([
        OsString::from("-i"),
        job.source_path.as_os_str().to_os_string(),
    ]);
    args.extend(os_args(job.extra_args.iter().copied()));
    args.push(job.tmp.as_os_str().to_os_string());
    let ok = run_status(job.ffmpeg, &args, None, job.timeout, job.cancel).unwrap_or(false)
        && fs::metadata(job.tmp).is_ok_and(|m| m.len() > 0);
    if !ok {
        let _ = fs::remove_file(job.tmp);
    }
    ok
}

fn run_ffmpeg_with_fallback(job: &FfmpegJob<'_>, use_hw_decode: bool) -> bool {
    !job.cancel.is_some_and(|c| c.load(Ordering::SeqCst))
        && ((use_hw_decode && run_ffmpeg_media_job(job, true))
            || (!job.cancel.is_some_and(|c| c.load(Ordering::SeqCst))
                && run_ffmpeg_media_job(job, false)))
}

#[allow(dead_code)]
pub fn create_image_thumbnail_with_image_cancellable(
    source_path: &Path,
    cache_key: &str,
    ffmpeg_path: Option<&Path>,
    cancel: Option<&AtomicBool>,
) -> Option<(String, Option<DynamicImage>)> {
    let thumb_dir = cache_root().join("video-previews");
    fs::create_dir_all(&thumb_dir).ok()?;
    let dest = thumb_dir.join(format!("{}-img-thumb-v3.jpg", sanitize_cache_key(cache_key)));
    let src_meta = fs::metadata(source_path).ok()?;
    if is_cache_fresh(&src_meta, &dest) {
        return Some((clean_path_str(&dest), None));
    }
    let src_mtime = src_meta.modified().ok();
    let tmp = make_unique_temp_path(&thumb_dir, "jpg");
    if let Some(resized) = encode_rust_cover_thumbnail(source_path, &tmp)
        && let Some(done) = finalize_temp_cache_file(&tmp, &dest, src_mtime)
    {
        return Some((done, Some(resized)));
    }
    let _ = fs::remove_file(&tmp);
    let ffmpeg = ffmpeg_path?;
    let tmp_ff = make_unique_temp_path(&thumb_dir, "jpg");
    let job = FfmpegJob {
        ffmpeg,
        source_path,
        seek: None,
        extra_args: THUMB_FFMPEG_ARGS,
        tmp: &tmp_ff,
        timeout: Duration::from_secs(20),
        cancel,
    };
    if run_ffmpeg_media_job(&job, false)
        && let Some(done) = finalize_temp_cache_file(&tmp_ff, &dest, src_mtime)
    {
        return Some((done, None));
    }
    let _ = fs::remove_file(&tmp_ff);
    None
}

pub fn create_image_thumbnail_cancellable(
    source_path: &Path,
    cache_key: &str,
    ffmpeg_path: Option<&Path>,
    cancel: Option<&AtomicBool>,
) -> Option<String> {
    create_image_thumbnail_with_image_cancellable(source_path, cache_key, ffmpeg_path, cancel)
        .map(|(p, _)| p)
}

pub fn try_create_video_preview_cancellable(
    source_path: &Path,
    cache_key: &str,
    ffmpeg_path: Option<&Path>,
    use_hw_decode: bool,
    cancel: Option<&AtomicBool>,
) -> Option<String> {
    let preview_dir = cache_root().join("video-previews");
    let dest = preview_dir.join(format!("{}-aspect-v4.jpg", sanitize_cache_key(cache_key)));
    let src_meta = fs::metadata(source_path).ok()?;
    if is_cache_fresh(&src_meta, &dest) {
        return Some(clean_path_str(&dest));
    }
    let ffmpeg = ffmpeg_path?;
    fs::create_dir_all(&preview_dir).ok()?;
    let tmp = make_unique_temp_path(&preview_dir, "jpg");
    let ok = ["0", "1"].iter().any(|&seek| {
        let job = FfmpegJob {
            ffmpeg,
            source_path,
            seek: Some(seek),
            extra_args: THUMB_FFMPEG_ARGS,
            tmp: &tmp,
            timeout: Duration::from_secs(25),
            cancel,
        };
        run_ffmpeg_with_fallback(&job, use_hw_decode)
    });
    if ok {
        finalize_temp_cache_file(&tmp, &dest, src_meta.modified().ok())
    } else {
        let _ = fs::remove_file(&tmp);
        None
    }
}

pub fn try_create_video_preview_clip_cancellable(
    source_path: &Path,
    cache_key: &str,
    ffmpeg_path: Option<&Path>,
    use_hw_decode: bool,
    cancel: Option<&AtomicBool>,
) -> Option<String> {
    let clip_dir = cache_root().join("video-clips");
    let dest = clip_dir.join(format!("{}-aspect-v2.mp4", sanitize_cache_key(cache_key)));
    let src_meta = fs::metadata(source_path).ok()?;
    if is_cache_fresh(&src_meta, &dest) {
        return Some(clean_path_str(&dest));
    }
    let ffmpeg = ffmpeg_path?;
    fs::create_dir_all(&clip_dir).ok()?;

    let (mtx, cv) = clip_encode_sema();
    {
        let mut active = mtx.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= 2 {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                return None;
            }
            active = cv
                .wait_timeout(active, Duration::from_millis(200))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
        *active += 1;
    }
    struct ClipSlotGuard;
    impl Drop for ClipSlotGuard {
        fn drop(&mut self) {
            let (mtx, cv) = clip_encode_sema();
            let mut active = mtx.lock().unwrap_or_else(|e| e.into_inner());
            *active = active.saturating_sub(1);
            cv.notify_one();
        }
    }
    let _slot = ClipSlotGuard;

    let tmp = make_unique_temp_path(&clip_dir, "mp4");
    let job = FfmpegJob {
        ffmpeg,
        source_path,
        seek: None,
        extra_args: CLIP_FFMPEG_ARGS,
        tmp: &tmp,
        timeout: Duration::from_secs(45),
        cancel,
    };
    if run_ffmpeg_with_fallback(&job, use_hw_decode) {
        finalize_temp_cache_file(&tmp, &dest, src_meta.modified().ok())
    } else {
        let _ = fs::remove_file(&tmp);
        None
    }
}

pub fn pack_multi_size_ico_pure_rust(source_path: &Path, dest_ico: &Path) -> Result<(), String> {
    let img = load_oriented_image(source_path).map_err(|e| format!("无法打开图标源图片：{e}"))?;
    let mut frames = Vec::with_capacity(6);
    for size in [256u32, 128, 64, 48, 32, 16] {
        let thumb = img.resize(size, size, FilterType::Lanczos3).to_rgba8();
        let mut canvas = image::RgbaImage::new(size, size);
        image::imageops::overlay(
            &mut canvas,
            &thumb,
            ((size - thumb.width()) / 2) as i64,
            ((size - thumb.height()) / 2) as i64,
        );
        let mut png_bytes = Vec::new();
        PngEncoder::new(&mut png_bytes)
            .write_image(canvas.as_raw(), size, size, ColorType::Rgba8.into())
            .map_err(|e| format!("编码 ICO 帧失败：{e}"))?;
        frames.push(
            IcoFrame::with_encoded(png_bytes, size, size, ExtendedColorType::Rgba8)
                .map_err(|e| format!("打包 ICO 帧失败：{e}"))?,
        );
    }
    if let Some(parent) = dest_ico.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建导出目录：{e}"))?;
    }
    IcoEncoder::new(BufWriter::new(
        File::create(dest_ico).map_err(|e| format!("无法写入 .ico 文件：{e}"))?,
    ))
    .encode_images(&frames)
    .map_err(|e| format!("写出 .ico 失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wallpull_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn pure_rust_multi_size_ico_writes_valid_header() {
        let dir = temp_dir("ico");
        let (src, dst) = (dir.join("in.png"), dir.join("out.ico"));
        image::RgbaImage::from_pixel(32, 32, image::Rgba([124, 58, 237, 255]))
            .save(&src)
            .unwrap();
        pack_multi_size_ico_pure_rust(&src, &dst).unwrap();
        assert_eq!(&fs::read(&dst).unwrap()[0..6], &[0, 0, 1, 0, 6, 0]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_image_thumbnail_preserves_original_aspect_and_top_edge() {
        let dir = temp_dir("thumb_aspect");
        let mut wide = image::RgbImage::from_pixel(1600, 900, image::Rgb([0, 80, 200]));
        for y in 0..40 {
            for x in 0..1600 {
                wide.put_pixel(x, y, image::Rgb([255, 0, 0]));
            }
        }
        let (ws, wo) = (dir.join("wide.png"), dir.join("wide_thumb.jpg"));
        wide.save(&ws).unwrap();
        assert!(encode_rust_cover_thumbnail(&ws, &wo).is_some());
        let dec = image::open(&wo).unwrap().to_rgb8();
        assert_eq!(dec.dimensions(), (800, 450));
        assert!(dec.get_pixel(400, 10)[0] > 200 && dec.get_pixel(400, 10)[2] < 50);

        for (name, w, h, ew, eh) in [
            ("tall", 900, 1600, 450, 800),
            ("small", 640, 360, 640, 360),
            ("uhd_cap", 2560, 1440, 800, 450),
        ] {
            let (s, o) = (
                dir.join(format!("{name}.png")),
                dir.join(format!("{name}_thumb.jpg")),
            );
            image::RgbImage::from_pixel(w, h, image::Rgb([40, 160, 80]))
                .save(&s)
                .unwrap();
            assert!(encode_rust_cover_thumbnail(&s, &o).is_some());
            assert_eq!(image::image_dimensions(&o).unwrap(), (ew, eh));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_mp4_boxes_handles_wrapping_64bit_largesize_without_looping() {
        let dir = temp_dir("mp4_wrap");
        let bad_mp4 = dir.join("bad.mp4");
        let mut buf = vec![0u8; 100];
        buf.extend_from_slice(&1u32.to_be_bytes());
        buf.extend_from_slice(b"free");
        buf.extend_from_slice(&(u64::MAX - 99).to_be_bytes());
        fs::write(&bad_mp4, &buf).unwrap();
        let mut f = File::open(&bad_mp4).unwrap();
        let len = f.metadata().unwrap().len();
        let mut out = Mp4Meta::default();
        parse_mp4_top_level(&mut f, 100, len, &mut out);
        assert_eq!((out.width, out.height), (0, 0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mp4_hdlr_soun_box_detects_embedded_audio_stream() {
        fn wrap_box(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
            [((8 + body.len()) as u32).to_be_bytes().as_slice(), tag, body].concat()
        }
        let dir = temp_dir("mp4_soun");
        let mut hv = [0u8; 12];
        hv[8..12].copy_from_slice(b"vide");
        let mut ha = [0u8; 12];
        ha[8..12].copy_from_slice(b"soun");
        let tv = wrap_box(b"trak", &wrap_box(b"mdia", &wrap_box(b"hdlr", &hv)));
        let ta = wrap_box(b"trak", &wrap_box(b"mdia", &wrap_box(b"hdlr", &ha)));
        let silent = dir.join("silent.mp4");
        fs::write(&silent, wrap_box(b"moov", &tv)).unwrap();
        assert!(!video_has_audio_stream(&silent, None));
        let bgm = dir.join("with_bgm.mp4");
        fs::write(&bgm, wrap_box(b"moov", &[tv, ta].concat())).unwrap();
        assert!(video_has_audio_stream(&bgm, None));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ftyp_audio_and_heic_brands_are_not_classified_as_video() {
        let dir = temp_dir("ftyp_sniff");
        let mut m4a = [0u8; 20];
        m4a[4..12].copy_from_slice(b"ftypM4A ");
        let mut heic = [0u8; 20];
        heic[4..12].copy_from_slice(b"ftypheic");
        for (name, bytes, expect) in [
            ("bgm.m4a", &m4a[..], None),
            ("photo.heic", &heic[..], Some("image")),
            ("upload.part", &heic[..], Some("image")),
            ("script.txt", b"BM_CONSTANT = 42;\n".as_slice(), None),
        ] {
            let p = dir.join(name);
            fs::write(&p, bytes).unwrap();
            assert_eq!(detect_media_type(&p), expect);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_ffmpeg_override_finds_ffmpeg_and_rejects_other_exe() {
        let dir = temp_dir("ffmpeg_override");
        let (ff, fp, other) = (
            dir.join("ffmpeg.exe"),
            dir.join("ffprobe.exe"),
            dir.join("not_ffmpeg.exe"),
        );
        for p in [&ff, &fp, &other] {
            fs::write(p, b"MZ").unwrap();
        }
        let st = detect_ffmpeg_status(ff.to_str());
        assert!(st.available && st.ffprobe_available && st.source == "custom");
        assert_eq!(
            resolve_custom_executable("ffmpeg.exe", &ff).as_deref(),
            Some(ff.as_path())
        );
        assert_eq!(
            resolve_custom_executable("ffprobe.exe", &ff).as_deref(),
            Some(fp.as_path())
        );
        assert!(resolve_custom_executable("ffmpeg.exe", &other).is_none());
        assert_ne!(detect_ffmpeg_status(other.to_str()).source, "custom");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mp4_ignores_non_video_tkhd_dimensions() {
        fn wrap(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
            [((8 + body.len()) as u32).to_be_bytes().as_slice(), tag, body].concat()
        }
        fn mk_tkhd(w: u32, h: u32) -> Vec<u8> {
            let mut b = vec![0u8; 84];
            b[76..80].copy_from_slice(&(w << 16).to_be_bytes());
            b[80..84].copy_from_slice(&(h << 16).to_be_bytes());
            wrap(b"tkhd", &b)
        }
        fn mk_hdlr(kind: &[u8; 4]) -> Vec<u8> {
            let mut b = [0u8; 12];
            b[8..12].copy_from_slice(kind);
            wrap(b"mdia", &wrap(b"hdlr", &b))
        }
        let dir = temp_dir("mp4_nonvide");
        let t_sub = wrap(b"trak", &[mk_tkhd(4096, 2160), mk_hdlr(b"sbtl")].concat());
        let t_vid = wrap(b"trak", &[mk_tkhd(1920, 1080), mk_hdlr(b"vide")].concat());
        let p = dir.join("sub.mp4");
        fs::write(&p, wrap(b"moov", &[t_sub, t_vid].concat())).unwrap();
        let meta = probe_mp4_metadata(&p).expect("mp4 meta");
        assert_eq!((meta.width, meta.height, meta.saw_video), (1920, 1080, true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mp4_mvhd_all_ones_unknown_duration_sentinel_is_ignored() {
        fn wrap(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
            [((8 + body.len()) as u32).to_be_bytes().as_slice(), tag, body].concat()
        }
        let dir = temp_dir("mp4_mvhd_sentinel");
        let mut mvhd_v0 = vec![0u8; 20];
        mvhd_v0[0] = 0;
        mvhd_v0[12..16].copy_from_slice(&90_000u32.to_be_bytes());
        mvhd_v0[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        let mut hdlr = [0u8; 12];
        hdlr[8..12].copy_from_slice(b"vide");
        let trak = wrap(b"trak", &wrap(b"mdia", &wrap(b"hdlr", &hdlr)));
        let p = dir.join("sentinel.mp4");
        fs::write(&p, wrap(b"moov", &[wrap(b"mvhd", &mvhd_v0), trak].concat())).unwrap();
        let meta = probe_mp4_metadata(&p).expect("mp4 meta");
        assert_eq!(meta.duration, None);
        let _ = fs::remove_dir_all(&dir);
    }
}
