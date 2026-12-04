use crate::image_capture::load_oriented_image;
use crate::media::{
    detect_media_type, find_executable, pack_multi_size_ico_pure_rust, probe_or_fallback_cancellable,
};
use crate::models::{
    AppSettings, ToolboxProgressPayload, WallpaperItem, canonical_path_key,
    default_export_directory, is_metadata_reparse, strip_verbatim_prefix,
};
use crate::pkg::{decode_tex_file_to_png, unpack_pkg_file};
use crate::process_runner::{
    CANCELLED_ERR, FfmpegProgressTick, assign_child_to_job, os_args, remove_file_with_retry,
    run_ffmpeg_progress, run_output, run_status,
};
use crate::scanner::rewrite_as_offline_project_json;
use crate::settings::{
    cache_root, calculate_directory_bytes, imported_wallpapers_root, local_app_data_root,
    resolve_configured_workshop_roots,
};
use sha2::{Digest, Sha256};
use crate::we_bridge::{
    is_wallpaper_engine_running, send_control_command, try_find_install_directory,
};
use image::ImageFormat;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
    GetVolumeInformationW, OPEN_EXISTING,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
    SHFileOperationW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationStatus {
    pub workshop_root: Option<String>,
    pub is_junction: bool,
    pub link_target: Option<String>,
    pub total_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedToolboxFile {
    pub path: String,
    pub name: String,
    pub size: i64,
    pub ext: String,
    pub kind: String,
}

struct ComApartmentGuard(bool);
impl ComApartmentGuard {
    fn enter() -> Self {
        // SAFETY: Initializing COM STA for the calling thread; paired with CoUninitialize on S_OK/S_FALSE.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}
impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Matches successful CoInitializeEx above on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn to_wide_null(s: impl AsRef<OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain(Some(0)).collect() }
fn abs_path(p: &Path) -> PathBuf { std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()) }
fn path_key(p: &Path) -> String { canonical_path_key(&p.to_string_lossy()) }
fn is_cancelled(cancel: Option<&AtomicBool>) -> bool { cancel.is_some_and(|c| c.load(Ordering::Relaxed)) }

fn split_stem_ext(file_name: &str) -> (&str, String) {
    let p = Path::new(file_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty()).map(|e| format!(".{e}")).unwrap_or_default();
    (stem, ext)
}

fn reserve_unique_dest(dir: &Path, file_name: &str, reserved: &Mutex<HashSet<String>>) -> PathBuf {
    let mut guard = reserved.lock().unwrap_or_else(|e| e.into_inner());
    let (stem, ext) = split_stem_ext(file_name);
    let mut cand = dir.join(file_name);
    let mut suffix = 2usize;
    loop {
        let key = cand.to_string_lossy().to_ascii_lowercase();
        if !cand.exists() && !guard.contains(&key) {
            guard.insert(key);
            return cand;
        }
        cand = dir.join(format!("{stem} ({suffix}){ext}"));
        suffix += 1;
    }
}

pub fn format_byte_size(bytes: i64) -> String {
    if bytes <= 0 { return "0 B".to_string(); }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 { val /= 1024.0; idx += 1; }
    if idx == 0 {
        format!("{bytes} B")
    } else if val >= 10.0 {
        let s = format!("{val:.1}");
        format!("{} {}", s.strip_suffix(".0").unwrap_or(&s), UNITS[idx])
    } else {
        let s = format!("{val:.2}");
        format!("{} {}", s.trim_end_matches('0').trim_end_matches('.'), UNITS[idx])
    }
}

pub(crate) fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.trim().split('.').next().unwrap_or("").trim();
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

pub fn get_safe_file_name(value: &str, fallback: &str) -> String {
    let safe: String = value
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_string();
    let base = if safe.is_empty() { fallback } else { &safe };
    let mut out = base.chars().take(90).collect::<String>().trim().to_string();
    if out.is_empty() { out = fallback.to_string(); }
    if is_windows_reserved_name(&out) { out = format!("wp_{out}"); }
    out
}

pub fn get_unique_destination_path(directory: &Path, file_name: &str) -> PathBuf {
    let (stem, ext) = split_stem_ext(file_name);
    let mut cand = directory.join(file_name);
    let mut suffix = 2usize;
    while cand.exists() {
        cand = directory.join(format!("{stem} ({suffix}){ext}"));
        suffix += 1;
    }
    cand
}

pub fn clean_track_title(audio_path: &str) -> String {
    let stem = Path::new(audio_path).file_stem().and_then(|s| s.to_str()).unwrap_or("").trim();
    let b = stem.as_bytes();
    if b.len() > 3 && b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[2] == b'-' {
        let trimmed = stem[3..].trim();
        if !trimmed.is_empty() { return trimmed.to_string(); }
    }
    stem.to_string()
}

fn spawn_explorer(select: bool, path: &Path, err_label: &str) -> Result<(), String> {
    let mut cmd = Command::new("explorer.exe");
    if select { cmd.arg("/select,"); }
    cmd.arg(path).spawn().map(|_| ()).map_err(|e| format!("{err_label}：{e}"))
}

pub fn open_wallpaper_folder(source_path: &Path) -> Result<(), String> {
    if !source_path.is_file() {
        return Err(format!("原始壁纸文件已不存在，请重新扫描：{}", source_path.display()));
    }
    spawn_explorer(true, &abs_path(source_path), "打开资源管理器失败")
}

pub fn open_explorer_path(raw_path: &str) -> Result<(), String> {
    if raw_path.trim().is_empty() { return Err("路径无效。".to_string()); }
    let p = abs_path(Path::new(raw_path));
    if p.is_dir() {
        spawn_explorer(false, &p, "打开文件夹失败")
    } else if p.is_file() {
        spawn_explorer(true, &p, "定位文件失败")
    } else {
        Err("目标路径不存在。".to_string())
    }
}

pub fn open_steam_workshop_page(workshop_id: &str) -> Result<(), String> {
    if workshop_id.is_empty() || !workshop_id.chars().all(|c| c.is_ascii_digit()) {
        return Err("当前壁纸缺少有效的创意工坊 ID。".to_string());
    }
    if !shell_open_url(&format!("steam://url/CommunityFilePage/{workshop_id}"))
        && !shell_open_url(&format!("https://steamcommunity.com/sharedfiles/filedetails/?id={workshop_id}"))
    {
        return Err("无法启动 Steam 或浏览器打开创意工坊页面。".to_string());
    }
    Ok(())
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    let t = url.trim();
    if !t.starts_with("https://") && !t.starts_with("http://") {
        return Err("仅支持打开 http/https 链接。".to_string());
    }
    if shell_open_url(t) { Ok(()) } else { Err("无法唤起系统默认浏览器。".to_string()) }
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let mut parts = raw.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next()?.split('.');
    Some((parts.next()?.parse().ok()?, parts.next().unwrap_or("0").parse().ok()?, parts.next().unwrap_or("0").parse().ok()?))
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    matches!((parse_semver_tuple(latest), parse_semver_tuple(current)), (Some(l), Some(c)) if l > c)
}

pub fn extract_release_tag_from_location(location: &str) -> Option<(String, String)> {
    let trimmed = location.trim().split(['?', '#']).next().unwrap_or(location.trim()).trim_end_matches('/');
    const MARKER: &str = "/releases/tag/";
    let tag = trimmed[trimmed.find(MARKER)? + MARKER.len()..].trim();
    if tag.is_empty() || tag.contains('/') { return None; }
    let html_url = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else if trimmed.starts_with('/') {
        format!("https://github.com{trimmed}")
    } else {
        "https://github.com/XiaonanXY/WallPull/releases".to_string()
    };
    Some((tag.to_string(), html_url))
}

#[cfg(test)]
pub fn check_latest_release(current_version: &str) -> Result<(bool, String, String), String> {
    let info = crate::updater::fetch_latest_release(current_version)?;
    Ok((info.has_update, info.latest_tag, info.html_url))
}

fn shell_open_url(url: &str) -> bool {
    let (op, target) = (to_wide_null("open"), to_wide_null(url));
    // SAFETY: Null-terminated UTF-16 buffers stay alive across ShellExecuteW.
    let h = unsafe { ShellExecuteW(None, PCWSTR(op.as_ptr()), PCWSTR(target.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    (h.0 as isize) > 32
}

fn run_with_progress_channel<M: Send, R: Send>(
    work: impl FnOnce(mpsc::Sender<M>) -> Result<R, String> + Send,
    mut on_progress: impl FnMut(M),
) -> Result<R, String> {
    let (tx, rx) = mpsc::channel::<M>();
    std::thread::scope(|s| {
        let handle = s.spawn(move || work(tx));
        for msg in rx { on_progress(msg); }
        handle.join().map_err(|_| "后台批处理线程异常中断。".to_string())?
    })
}

pub fn export_wallpapers<FProgress: FnMut(&str)>(
    items: &[WallpaperItem],
    destination_root: &Path,
    format: Option<&str>,
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<(usize, String), String> {
    if items.is_empty() { return Err("请先选择要导出的壁纸。".to_string()); }
    let norm_fmt = format.map(|f| f.trim().trim_start_matches('.').to_ascii_lowercase()).filter(|f| !f.is_empty() && f != "original");
    let export_root = abs_path(destination_root);
    fs::create_dir_all(&export_root).map_err(|e| format!("无法创建导出目录：{e}"))?;

    items.par_iter().try_for_each(|w| {
        if is_cancelled(cancel) { return Err("导出任务已被新任务取消。".to_string()); }
        crate::pkg::ensure_wallpaper_materialized(w);
        Ok(())
    })?;

    let reserved = Mutex::new(HashSet::new());
    let mut jobs = Vec::new();
    for w in items {
        if is_cancelled(cancel) { return Err("导出任务已被新任务取消。".to_string()); }
        let type_dir = export_root.join(if w.item_type == "video" { "视频" } else { "图片" });
        fs::create_dir_all(&type_dir).map_err(|e| e.to_string())?;
        let fallback = [w.source_path.clone()];
        let assets: &[String] = w.asset_paths.as_deref().filter(|a| !a.is_empty()).unwrap_or(&fallback);
        let dest_dir = if assets.len() > 1 {
            let sub = type_dir.join(format!("{} [{}]", get_safe_file_name(&w.title, &w.workshop_id), w.workshop_id));
            fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
            sub
        } else {
            type_dir
        };
        for src_str in assets {
            let src = Path::new(src_str);
            if !src.is_file() { continue; }
            let src_ext = src.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
            let target_ext = norm_fmt.as_deref().unwrap_or(&src_ext).to_string();
            let needs_convert = norm_fmt.is_some() && !target_ext.eq_ignore_ascii_case(&src_ext) && !(target_ext == "jpg" && src_ext == "jpeg");
            let base = if assets.len() == 1 {
                get_safe_file_name(&w.title, &w.workshop_id)
            } else {
                get_safe_file_name(src.file_stem().and_then(|s| s.to_str()).unwrap_or("asset"), "asset")
            };
            let fname = if target_ext.is_empty() { base } else { format!("{base}.{target_ext}") };
            jobs.push((src.to_path_buf(), reserve_unique_dest(&dest_dir, &fname, &reserved), target_ext, needs_convert));
        }
    }

    let exported = AtomicUsize::new(0);
    // Bound concurrent FFmpeg/disk export workers to 3 so bulk video exports never thrash RAM/CPU or starve global Rayon.
    let worker_pool = rayon::ThreadPoolBuilder::new().num_threads(3).thread_name(|i| format!("wallpull-export-{i}")).build().ok();
    run_with_progress_channel(
        |tx| {
            let run = || {
                jobs.par_iter().try_for_each(|(src, dest, ext, convert)| -> Result<(), String> {
                    if is_cancelled(cancel) { return Err("导出任务已被新任务取消。".to_string()); }
                    if *convert {
                        let _ = tx.send(format!("正在转换为 {} 并导出…", ext.to_ascii_uppercase()));
                        convert_export_file(src, dest, ext, cancel)?;
                    } else {
                        fs::copy(src, dest).map_err(|e| format!("复制文件失败：{e}"))?;
                    }
                    exported.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                })
            };
            match worker_pool.as_ref() { Some(p) => p.install(run), None => run() }
        },
        |msg| on_progress(&msg),
    )?;
    Ok((exported.load(Ordering::Relaxed), export_root.to_string_lossy().into_owned()))
}

fn flatten_to_rgb8(img: &image::DynamicImage) -> image::DynamicImage {
    let rgba = img.to_rgba8();
    let (src_chunks, _) = rgba.as_raw().as_chunks::<4>();
    if !src_chunks.iter().any(|p| p[3] < 255) {
        return image::DynamicImage::ImageRgb8(img.to_rgb8());
    }
    let mut rgb = vec![0u8; (rgba.width() as usize) * (rgba.height() as usize) * 3];
    let (dst_chunks, _) = rgb.as_chunks_mut::<3>();
    for (src, dst) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let a = src[3] as u16;
        if a == 255 {
            dst.copy_from_slice(&src[..3]);
        } else {
            let inv = 255 - a;
            dst[0] = ((src[0] as u16 * a + 255 * inv + 127) / 255) as u8;
            dst[1] = ((src[1] as u16 * a + 255 * inv + 127) / 255) as u8;
            dst[2] = ((src[2] as u16 * a + 255 * inv + 127) / 255) as u8;
        }
    }
    image::RgbImage::from_raw(rgba.width(), rgba.height(), rgb)
        .map(image::DynamicImage::ImageRgb8)
        .unwrap_or_else(|| image::DynamicImage::ImageRgb8(img.to_rgb8()))
}

fn save_raster_image(img: image::DynamicImage, dest: &Path, target_fmt: &str) -> Result<(), String> {
    let fmt = match target_fmt {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::WebP,
        "bmp" => ImageFormat::Bmp,
        _ => ImageFormat::Png,
    };
    let out = if matches!(fmt, ImageFormat::Jpeg | ImageFormat::Bmp) { flatten_to_rgb8(&img) } else { img };
    out.save_with_format(dest, fmt).map_err(|e| format!("保存转换图片失败：{e}"))
}

fn convert_export_file(src: &Path, dest: &Path, target_fmt: &str, cancel: Option<&AtomicBool>) -> Result<(), String> {
    if matches!(target_fmt, "png" | "jpg" | "jpeg" | "webp" | "bmp") {
        return save_raster_image(load_oriented_image(src)?, dest, target_fmt);
    }
    let ffmpeg = find_executable("ffmpeg.exe").ok_or_else(|| {
        format!("转换为 {} 格式需要 ffmpeg.exe，请将 ffmpeg.exe 放在软件同级 Tools 目录或系统 PATH 中。", target_fmt.to_ascii_uppercase())
    })?;
    let mut args = vec!["-y".into(), "-i".into(), src.to_string_lossy().into_owned()];
    let extra: &[&str] = match target_fmt {
        "mp4" => &["-c:v", "libx264", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart"],
        "webm" => &["-c:v", "libvpx-vp9", "-crf", "28", "-b:v", "0"],
        "gif" => &["-vf", "fps=20,scale=720:-1:flags=lanczos"],
        _ => &[],
    };
    args.extend(extra.iter().map(|s| (*s).to_string()));
    args.push(dest.to_string_lossy().into_owned());
    let ok = run_output(&ffmpeg, &os_args(&args), None, Duration::from_secs(600), cancel)
        .inspect_err(|_| { let _ = fs::remove_file(dest); })?
        .status.success();
    if !ok || !dest.is_file() {
        let _ = fs::remove_file(dest);
        return Err("格式转换失败：未生成目标文件。".to_string());
    }
    Ok(())
}

pub fn export_wallpaper_audio(wallpaper: &WallpaperItem, track_index: Option<usize>, export_directory: &str) -> Result<(usize, Option<String>), String> {
    crate::pkg::ensure_wallpaper_materialized(wallpaper);
    let mut tracks: Vec<String> = wallpaper.audio_paths.as_ref()
        .map(|l| l.iter().filter(|p| Path::new(p).is_file()).cloned().collect())
        .unwrap_or_default();
    if tracks.is_empty() && wallpaper.item_type == "video" && Path::new(&wallpaper.source_path).is_file() {
        tracks.push(wallpaper.source_path.clone());
    }
    if tracks.is_empty() { return Err("当前壁纸包内未检测到可导出的音频文件。".to_string()); }
    let selected: Vec<String> = match track_index { Some(i) if i < tracks.len() => vec![tracks[i].clone()], _ => tracks };

    let audio_dir = abs_path(Path::new(export_directory)).join("音频");
    fs::create_dir_all(&audio_dir).map_err(|e| format!("无法创建音频目录：{e}"))?;
    let safe_title = get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id);
    let (mut last_name, mut exported) = (None, 0usize);

    for track_path in &selected {
        let src = Path::new(track_path);
        if detect_media_type(src) == Some("video") {
            let ffmpeg = find_executable("ffmpeg.exe").ok_or_else(|| "未找到 ffmpeg，无法从视频提取音频。".to_string())?;
            let src_s = src.to_string_lossy();
            let try_extract = |ext: &str, codec: &[&str]| -> Option<PathBuf> {
                let dest = get_unique_destination_path(&audio_dir, &format!("{safe_title} - BGM.{ext}"));
                let dest_s = dest.to_string_lossy().into_owned();
                let mut a = vec!["-y", "-i", &src_s, "-vn"];
                a.extend_from_slice(codec);
                a.push(&dest_s);
                let ok = run_output(&ffmpeg, &os_args(&a), None, Duration::from_secs(180), None).map(|o| o.status.success()).unwrap_or(false)
                    && fs::metadata(&dest).map(|m| m.is_file() && m.len() > 256).unwrap_or(false);
                if ok { Some(dest) } else { let _ = fs::remove_file(&dest); None }
            };
            let dest = try_extract("mp3", &["-c:a", "libmp3lame", "-q:a", "2"])
                .or_else(|| try_extract("m4a", &["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]))
                .ok_or_else(|| "该视频不包含可提取的背景音乐音轨。".to_string())?;
            last_name = dest.file_name().and_then(|n| n.to_str()).map(String::from);
        } else {
            let ext = src.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
            let clean = get_safe_file_name(&clean_track_title(track_path), "bgm");
            let base = if selected.len() == 1 && clean.eq_ignore_ascii_case(&safe_title) { safe_title.clone() } else { format!("{safe_title} - {clean}") };
            let dest = get_unique_destination_path(&audio_dir, &format!("{base}{ext}"));
            fs::copy(src, &dest).map_err(|e| format!("导出音频失败：{e}"))?;
            last_name = dest.file_name().and_then(|n| n.to_str()).map(String::from);
        }
        exported += 1;
    }
    Ok((exported, last_name))
}

const OFFLINE_VAULT_DIR_NAME: &str = "离线永久保险箱";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyArchiveMigrationReport {
    pub migrated: usize,
    pub deduplicated: usize,
    pub skipped_locked: usize,
    pub vault_dir: String,
}

impl LegacyArchiveMigrationReport {
    pub fn moved_total(&self) -> usize { self.migrated + self.deduplicated }
    pub fn had_activity(&self) -> bool { self.migrated > 0 || self.deduplicated > 0 || self.skipped_locked > 0 }
}

fn parse_legacy_we_archive_folder(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("WallPull_")?;
    let (id, title) = rest.split_once('_')?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some((id, title))
}

fn extract_bracket_id(name: &str) -> Option<&str> {
    let s = name.rfind('[')?;
    let end = name[s + 1..].find(']')?;
    let id = name[s + 1..s + 1 + end].trim();
    (!id.is_empty()).then_some(id)
}

fn is_path_inside_dir(candidate: &Path, parent: &Path) -> bool {
    let c = path_key(&abs_path(candidate));
    let p = path_key(&abs_path(parent));
    !p.is_empty() && (c == p || c.starts_with(&format!("{p}\\")))
}

fn looks_like_we_scan_path(candidate: &Path) -> bool {
    let norm = path_key(&abs_path(candidate));
    norm.contains(r"\wallpaper_engine\projects")
        || norm.contains(r"\projects\myprojects")
        || norm.contains(r"\projects\defaultprojects")
        || norm.contains(r"\projects\backup")
        || norm.contains(r"\workshop\content\431960")
}

/// Resolves the isolated offline vault directory, strictly outside Wallpaper Engine's auto-scan paths
/// so archived backups never show up as duplicate wallpapers inside Wallpaper Engine.
pub fn resolve_vault_directory(export_directory: &str, we_install_dir: Option<&Path>) -> PathBuf {
    let base_raw = if export_directory.trim().is_empty() { default_export_directory() } else { export_directory.trim().to_string() };
    let candidate = abs_path(Path::new(&base_raw)).join(OFFLINE_VAULT_DIR_NAME);
    let inside_we_projects = we_install_dir.is_some_and(|we| is_path_inside_dir(&candidate, &we.join("projects")));
    if inside_we_projects || looks_like_we_scan_path(&candidate) {
        return local_app_data_root().join("OfflineVault");
    }
    candidate
}

fn collect_vault_ids_in_dir(vault_dir: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    if let Ok(rd) = fs::read_dir(vault_dir) {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && let Some(id) = e.file_name().to_str().and_then(extract_bracket_id)
            {
                ids.insert(id.to_string());
            }
        }
    }
    ids
}

#[allow(clippy::permissions_set_readonly_false)] // Windows-only binary: clears FILE_ATTRIBUTE_READONLY, not POSIX world-write bits.
fn clear_readonly_recursive(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if let Ok(meta) = fs::symlink_metadata(&p) {
            if is_metadata_reparse(&meta) { continue; }
            let mut perms = meta.permissions();
            if perms.readonly() {
                perms.set_readonly(false);
                let _ = fs::set_permissions(&p, perms);
            }
            if meta.is_dir() { clear_readonly_recursive(&p); }
        }
    }
}

/// Atomically verifies no file handle is open inside `dir` (via same-parent rename) before deleting it,
/// preventing half-deleted folders when Wallpaper Engine is actively playing a legacy duplicate.
fn try_remove_dir_atomically(dir: &Path) -> Result<(), String> {
    let Some(parent) = dir.parent() else { return Err("无效目录路径".into()); };
    let staged = parent.join(format!(".wallpull_rm_{}_{}", std::process::id(), TEMP_SEQ.fetch_add(1, Ordering::Relaxed)));
    fs::rename(dir, &staged).map_err(|e| format!("目录正被占用：{e}"))?;
    if fs::remove_dir_all(&staged).is_err() {
        clear_readonly_recursive(&staged);
        if let Err(e) = fs::remove_dir_all(&staged) && !try_send_to_recycle_bin(&staged) {
            let _ = fs::rename(&staged, dir);
            return Err(format!("清理旧目录失败：{e}"));
        }
    }
    Ok(())
}

fn migrate_legacy_we_archives_between(legacy_mp: &Path, vault_dir: &Path) -> LegacyArchiveMigrationReport {
    let mut report = LegacyArchiveMigrationReport { vault_dir: vault_dir.to_string_lossy().into_owned(), ..Default::default() };
    let Ok(rd) = fs::read_dir(legacy_mp) else { return report };
    let mut legacy_entries = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if is_metadata_reparse(&meta) || !meta.is_dir() { continue; }
        let Some(name) = e.file_name().to_str().map(ToString::to_string) else { continue };
        if let Some((ws_id, title)) = parse_legacy_we_archive_folder(&name) {
            legacy_entries.push((path, ws_id.to_string(), title.to_string()));
        }
    }
    if legacy_entries.is_empty() { return report; }
    if fs::create_dir_all(vault_dir).is_err() {
        report.skipped_locked = legacy_entries.len();
        return report;
    }

    let mut existing_vault_ids = collect_vault_ids_in_dir(vault_dir);
    for (legacy_path, ws_id, raw_title) in legacy_entries {
        if existing_vault_ids.contains(&ws_id) {
            if try_remove_dir_atomically(&legacy_path).is_ok() { report.deduplicated += 1; }
            else { report.skipped_locked += 1; }
            continue;
        }
        let safe_title = get_safe_file_name(&raw_title, &ws_id);
        let mut folder = format!("{safe_title} [{ws_id}]");
        let mut dest_dir = vault_dir.join(&folder);
        if dest_dir.exists() {
            folder = format!("{safe_title}_{} [{ws_id}]", TEMP_SEQ.fetch_add(1, Ordering::Relaxed));
            dest_dir = vault_dir.join(&folder);
        }
        if fs::rename(&legacy_path, &dest_dir).is_ok() {
            existing_vault_ids.insert(ws_id);
            report.migrated += 1;
            continue;
        }
        let src_bytes = calculate_directory_bytes(&legacy_path);
        let partial = vault_dir.join(format!(".{folder}.partial_{}_{}", std::process::id(), TEMP_SEQ.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&partial);
        let copied = copy_dir_recursive_strict(&legacy_path, &partial).and_then(|(files, bytes)| {
            if bytes < src_bytes || (src_bytes > 0 && files == 0) {
                return Err("迁移字节数校验未通过".into());
            }
            fs::rename(&partial, &dest_dir).map_err(|e| format!("提交迁移目录失败：{e}"))
        });
        if copied.is_err() {
            let _ = fs::remove_dir_all(&partial);
            report.skipped_locked += 1;
            continue;
        }
        existing_vault_ids.insert(ws_id);
        if try_remove_dir_atomically(&legacy_path).is_ok() { report.migrated += 1; }
        else { report.skipped_locked += 1; }
    }
    report
}

/// Safely migrates legacy `WallPull_<digits>_*` backup folders out of Wallpaper Engine's
/// `projects/myprojects` into the isolated offline vault, leaving user-created WE projects untouched.
pub fn migrate_legacy_we_archives(hint_workshop_dir: Option<&str>, export_directory: &str) -> LegacyArchiveMigrationReport {
    let we_install = try_find_install_directory(hint_workshop_dir);
    let vault_dir = resolve_vault_directory(export_directory, we_install.as_deref());
    let Some(mp) = we_install.as_deref().map(|d| d.join("projects").join("myprojects")).filter(|p| p.is_dir()) else {
        return LegacyArchiveMigrationReport { vault_dir: vault_dir.to_string_lossy().into_owned(), ..Default::default() };
    };
    migrate_legacy_we_archives_between(&mp, &vault_dir)
}

pub fn collect_archived_workshop_ids(hint_workshop_dir: Option<&str>, export_directory: &str) -> HashSet<String> {
    let we_install = try_find_install_directory(hint_workshop_dir);
    let mut ids = collect_vault_ids_in_dir(&resolve_vault_directory(export_directory, we_install.as_deref()));
    // Still recognize any locked legacy WallPull_<digits>_* entries until Wallpaper Engine releases them.
    if let Some(mp) = we_install.as_deref().map(|d| d.join("projects").join("myprojects"))
        && let Ok(rd) = fs::read_dir(&mp)
    {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && let Some((id, _)) = e.file_name().to_str().and_then(parse_legacy_we_archive_folder)
            {
                ids.insert(id.to_string());
            }
        }
    }
    ids
}

pub fn is_archived_offline(item: &WallpaperItem, export_directory: &str) -> bool {
    collect_vault_ids_in_dir(&resolve_vault_directory(export_directory, None)).contains(&item.workshop_id)
}

pub fn resolve_archive_directory(settings: &AppSettings) -> PathBuf {
    resolve_vault_directory(&settings.export_directory, None)
}

pub fn archive_wallpapers_offline<FProgress: FnMut(ToolboxProgressPayload)>(
    items: &[WallpaperItem],
    export_directory: &str,
    cancel: Option<&AtomicBool>,
    on_progress: FProgress,
) -> Result<(Vec<String>, String), String> {
    if items.is_empty() { return Err("请先选择或收藏至少一张要加入离线保险箱的壁纸。".to_string()); }
    let we_install = try_find_install_directory(items.first().map(|w| w.workshop_directory.as_str()));
    let archive_base = resolve_vault_directory(export_directory, we_install.as_deref());
    fs::create_dir_all(&archive_base).map_err(|e| e.to_string())?;

    // Deduplicate by workshop_id so multi-asset items from the same Workshop project never race on disk.
    let mut unique_projects: Vec<&WallpaperItem> = Vec::new();
    let mut seen_ws = HashSet::new();
    for item in items {
        let src_dir = Path::new(&item.workshop_directory);
        if item.workshop_directory.trim().is_empty() || !src_dir.is_dir() { continue; }
        if seen_ws.insert(item.workshop_id.as_str()) { unique_projects.push(item); }
    }
    if unique_projects.is_empty() { return Err("所选壁纸缺少有效的工坊原始目录，无法离线归档。".to_string()); }

    let existing_vault_ids = collect_vault_ids_in_dir(&archive_base);
    let total = unique_projects.len();
    let done = AtomicUsize::new(0);
    let archived_ws = Mutex::new(HashSet::<String>::new());

    run_with_progress_channel(
        |tx| {
            unique_projects.par_iter().try_for_each(|item| -> Result<(), String> {
                if is_cancelled(cancel) { return Err(CANCELLED_ERR.to_string()); }
                let src_dir = Path::new(&item.workshop_directory);
                let cur = done.fetch_add(1, Ordering::Relaxed) + 1;
                let _ = tx.send(ToolboxProgressPayload {
                    task_kind: "archive".into(), message: format!("正在离线典藏 ({cur}/{total}): {}", item.title),
                    current_index: cur, total_count: total, file_percent: None,
                    overall_percent: Some((((cur - 1) as f64 / total.max(1) as f64) * 100.0).clamp(0.0, 99.5)),
                    saved_bytes: None, eta_seconds: None, cancellable: true,
                });
                if !existing_vault_ids.contains(&item.workshop_id) {
                    let safe_title = get_safe_file_name(&item.title, &item.workshop_id);
                    let folder = format!("{safe_title} [{}]", item.workshop_id);
                    let dest_dir = archive_base.join(&folder);
                    if !dest_dir.exists() {
                        let partial = archive_base.join(format!(".{folder}.partial_{}_{}", std::process::id(), TEMP_SEQ.fetch_add(1, Ordering::Relaxed)));
                        let _ = fs::remove_dir_all(&partial);
                        let res = copy_dir_recursive(src_dir, &partial).and_then(|_| {
                            let src_pj = src_dir.join("project.json");
                            if src_pj.is_file() { rewrite_as_offline_project_json(&src_pj, &partial.join("project.json"), Some("[离线典藏] "))?; }
                            fs::rename(&partial, &dest_dir).map_err(|e| format!("写入离线典藏目录失败：{e}"))
                        });
                        if let Err(e) = res { let _ = fs::remove_dir_all(&partial); return Err(e); }
                    }
                }
                archived_ws.lock().unwrap_or_else(|e| e.into_inner()).insert(item.workshop_id.clone());
                Ok(())
            })
        },
        on_progress,
    )?;
    let ok_ws = archived_ws.into_inner().unwrap_or_else(|e| e.into_inner());
    let archived_ids: Vec<String> = items.iter().filter(|w| ok_ws.contains(&w.workshop_id)).map(|w| w.id.clone()).collect();
    if archived_ids.is_empty() { return Err("所选壁纸缺少有效的工坊原始目录，无法离线归档。".to_string()); }
    Ok((archived_ids, archive_base.to_string_lossy().into_owned()))
}

pub fn recycle_workshop_wallpapers(
    targets: &[WallpaperItem],
    allowed_roots: &[String],
    export_directory: &str,
    also_delete_vault: bool,
) -> Result<(HashSet<String>, usize, usize, i64), String> {
    if targets.is_empty() { return Err("找不到可清理的创意工坊壁纸文件夹。".to_string()); }
    let mut allowed_keys = HashSet::with_capacity(allowed_roots.len() * 2);
    for root in allowed_roots {
        allowed_keys.insert(path_key(&abs_path(Path::new(root))));
        if let Ok(canon) = fs::canonicalize(root) { allowed_keys.insert(path_key(&canon)); }
    }

    let (mut seen_dirs, mut validated, mut rejected) = (HashSet::new(), Vec::new(), 0usize);
    for item in targets {
        if item.workshop_directory.trim().is_empty() { continue; }
        let abs = abs_path(Path::new(&item.workshop_directory));
        if !abs.is_dir() || !seen_dirs.insert(path_key(&abs)) { continue; }
        if !abs.parent().is_some_and(|p| allowed_keys.contains(&path_key(p))) { rejected += 1; continue; }
        validated.push((abs, item.workshop_id.clone(), if item.folder_size > 0 { item.folder_size } else { item.file_size }));
    }
    if validated.is_empty() {
        return Err(if rejected > 0 { "拒绝删除非创意工坊根目录下的路径。" } else { "找不到可清理的创意工坊壁纸文件夹。" }.to_string());
    }

    let _com = ComApartmentGuard::enter();
    let we_install = try_find_install_directory(validated[0].0.to_str());
    let (mut deleted_dirs, mut deleted_ws_ids, mut freed, mut closed_we) = (HashSet::new(), HashSet::new(), 0i64, false);
    for (dir, ws_id, size) in &validated {
        let mut ok = try_send_to_recycle_bin(dir);
        if !ok && !closed_we && is_wallpaper_engine_running() {
            closed_we = true;
            send_control_command("closeWallpaper", &[]);
            std::thread::sleep(Duration::from_millis(350));
            ok = try_send_to_recycle_bin(dir);
        }
        if ok {
            deleted_dirs.insert(path_key(dir));
            if !ws_id.is_empty() { deleted_ws_ids.insert(ws_id.clone()); }
            freed += *size;
        }
    }
    if deleted_dirs.is_empty() {
        return Err("未能将所选壁纸移入回收站，请确认文件未被 Wallpaper Engine 或其他程序占用后重试。".to_string());
    }
    cleanup_deleted_artifacts(&deleted_ws_ids, we_install.as_deref(), export_directory, also_delete_vault);
    let recycled_count = deleted_dirs.len();
    Ok((deleted_dirs, recycled_count, validated.len() + rejected, freed))
}

fn cleanup_deleted_artifacts(deleted_ws_ids: &HashSet<String>, we_install: Option<&Path>, export_directory: &str, also_delete_vault: bool) {
    if deleted_ws_ids.is_empty() { return; }
    if also_delete_vault {
        if let Some(we_dir) = we_install && let Ok(rd) = fs::read_dir(we_dir.join("projects").join("myprojects")) {
            for e in rd.flatten() {
                if let Some((id, _)) = e.file_name().to_str().and_then(parse_legacy_we_archive_folder)
                    && deleted_ws_ids.contains(id)
                {
                    let _ = try_send_to_recycle_bin(&e.path());
                }
            }
        }
        if let Ok(rd) = fs::read_dir(resolve_vault_directory(export_directory, we_install)) {
            for e in rd.flatten() {
                if let Some(id) = e.file_name().to_str().and_then(extract_bracket_id) && deleted_ws_ids.contains(id) {
                    let _ = try_send_to_recycle_bin(&e.path());
                }
            }
        }
    }
    let cache = cache_root();
    let scenes = cache.join("scenes");
    for id in deleted_ws_ids {
        let s = scenes.join(id);
        if s.is_dir() { let _ = fs::remove_dir_all(s); }
    }
    for sub in ["video-previews", "video-clips"] {
        if let Ok(rd) = fs::read_dir(cache.join(sub)) {
            for e in rd.flatten() {
                if let Some(id) = e.file_name().to_str().and_then(|n| n.split_once('-')).map(|(i, _)| i) && deleted_ws_ids.contains(id) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
    }
}

pub fn try_send_to_recycle_bin(path: &Path) -> bool {
    if !path.exists() { return false; }
    let _com = ComApartmentGuard::enter();
    let clean = strip_verbatim_prefix(&abs_path(path).to_string_lossy());
    let from_wide: Vec<u16> = OsStr::new(&clean).encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: Default::default(), wFunc: FO_DELETE, pFrom: PCWSTR(from_wide.as_ptr()), pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        fAnyOperationsAborted: false.into(), hNameMappings: std::ptr::null_mut(), lpszProgressTitle: PCWSTR::null(),
    };
    // SAFETY: `from_wide` is double-null-terminated and stays valid across SHFileOperationW.
    let res = unsafe { SHFileOperationW(&mut op) };
    let _ = from_wide.len();
    res == 0 && !op.fAnyOperationsAborted.as_bool()
}

pub fn recycle_zombie_directories(dirs: &[String]) -> Result<(usize, i64), String> {
    let mut recycled = 0usize;
    let mut freed_bytes = 0i64;
    let mut seen = HashSet::new();
    for raw in dirs {
        let p = PathBuf::from(raw);
        if !p.is_dir() { continue; }
        // Safety guard: only allow recycling numeric folders directly inside a `431960` Steam workshop directory.
        let is_numeric_name = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let parent_is_431960 = p.parent().and_then(|par| par.file_name()).and_then(|n| n.to_str()) == Some("431960");
        if !is_numeric_name || !parent_is_431960 { continue; }
        let key = canonical_path_key(&p.to_string_lossy());
        if key.is_empty() || !seen.insert(key) { continue; }
        let bytes = calculate_directory_bytes(&p) as i64;
        if try_send_to_recycle_bin(&p) {
            recycled += 1;
            freed_bytes += bytes;
        }
    }
    if recycled == 0 {
        return Err("未能将选中的残留目录移入回收站，请检查目录是否被占用。".to_string());
    }
    Ok((recycled, freed_bytes))
}

pub fn resolve_primary_workshop_root(settings: &AppSettings, detected_roots: &[String]) -> Option<String> {
    resolve_configured_workshop_roots(settings.workshop_root.as_deref()).into_iter().next().or_else(|| detected_roots.first().cloned())
}

pub fn get_migration_status(settings: &AppSettings, detected_roots: &[String], wallpapers: &[WallpaperItem]) -> MigrationStatus {
    let primary = resolve_primary_workshop_root(settings, detected_roots);
    let Some(root_str) = primary.as_deref() else {
        return MigrationStatus { workshop_root: None, is_junction: false, link_target: None, total_bytes: 0 };
    };
    let p = Path::new(root_str);
    if !p.is_dir() {
        return MigrationStatus { workshop_root: Some(root_str.to_string()), is_junction: false, link_target: None, total_bytes: 0 };
    }
    let is_junction = fs::symlink_metadata(p).map(|m| is_metadata_reparse(&m)).unwrap_or(false);
    let link_target = is_junction.then(|| fs::canonicalize(p).ok().map(|c| strip_verbatim_prefix(&c.to_string_lossy()))).flatten();
    let mut seen = HashSet::new();
    let total_bytes = wallpapers.iter()
        .filter(|w| !w.workshop_directory.trim().is_empty() && is_path_inside_dir(Path::new(&w.workshop_directory), p))
        .filter(|w| seen.insert(w.workshop_id.as_str()))
        .map(|w| if w.folder_size > 0 { w.folder_size } else { w.file_size }).sum();
    MigrationStatus { workshop_root: Some(root_str.to_string()), is_junction, link_target, total_bytes }
}

fn volume_root_wide(p: &Path, err_msg: &str) -> Result<Vec<u16>, String> {
    let anc = p.ancestors().last().ok_or_else(|| err_msg.to_string())?;
    let mut s = strip_verbatim_prefix(&anc.to_string_lossy());
    if !s.ends_with('\\') { s.push('\\'); }
    Ok(to_wide_null(&s))
}

pub fn migrate_workshop_with_junction<FProgress: FnMut(&str)>(
    primary_root: &str,
    picked_dest_base: &Path,
    mut on_progress: FProgress,
) -> Result<(String, u64, bool, Option<String>), String> {
    let src = abs_path(Path::new(primary_root));
    if !src.is_dir() { return Err("未检测到可迁移的 Steam 创意工坊 431960 目录。".to_string()); }
    if fs::symlink_metadata(&src).map(|m| is_metadata_reparse(&m)).unwrap_or(false) {
        return Err("当前工坊目录已经是跨盘联接，无需重复迁移。".to_string());
    }
    let dst_base = abs_path(picked_dest_base);
    let (src_lower, dst_lower) = (path_key(&src), path_key(&dst_base));
    if src_lower == dst_lower || dst_lower.starts_with(&format!("{src_lower}\\")) {
        return Err("目标文件夹不能位于原 431960 目录内部。".to_string());
    }

    let src_drive = volume_root_wide(&src, "无法识别原工坊所在磁盘驱动器。")?;
    let mut fs_buf = [0u16; 32];
    // SAFETY: Null-terminated UTF-16 root + valid writable buffer.
    unsafe { GetVolumeInformationW(PCWSTR(src_drive.as_ptr()), None, None, None, None, Some(&mut fs_buf)) }
        .map_err(|e| format!("读取原工坊磁盘分区信息失败：{e}"))?;
    let fs_name = String::from_utf16_lossy(&fs_buf[..fs_buf.iter().position(|&c| c == 0).unwrap_or(fs_buf.len())]);
    if !fs_name.eq_ignore_ascii_case("NTFS") {
        return Err(format!("原工坊所在磁盘为 {fs_name} 格式，NTFS 目录联接需要原盘为 NTFS 分区。"));
    }

    let dst_drive = volume_root_wide(&dst_base, "无法识别目标磁盘驱动器。")?;
    let mut avail = 0u64;
    // SAFETY: Null-terminated UTF-16 root + valid u64 out-pointer.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(dst_drive.as_ptr()), Some(&mut avail), None, None) }
        .map_err(|e| format!("检查目标磁盘可用空间失败：{e}"))?;
    let needed = calculate_directory_bytes(&src);
    if avail < needed.saturating_add(512 * 1024 * 1024) {
        return Err(format!("目标磁盘可用空间不足（需要至少 {}）。", format_byte_size(needed as i64)));
    }

    let target_ws_dir = dst_base.join("WallpaperEngine_431960");
    if target_ws_dir.exists() && fs::read_dir(&target_ws_dir).map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(format!("目标目录 {} 已存在且非空（或无法访问），请换一个空文件夹。", target_ws_dir.display()));
    }

    on_progress(&format!("正在复制工坊文件到 {}…", target_ws_dir.display()));
    let (copied_files, copied_bytes) = copy_dir_recursive_strict(&src, &target_ws_dir).inspect_err(|_| { let _ = fs::remove_dir_all(&target_ws_dir); })?;
    if copied_bytes < needed || (needed > 0 && copied_files == 0) {
        let _ = fs::remove_dir_all(&target_ws_dir);
        return Err(format!("复制校验未通过（期望至少 {needed} 字节，实际仅复制 {copied_bytes} 字节），已中止迁移并保护原目录。"));
    }

    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let backup = PathBuf::from(format!("{}.wallpull_bak_{nanos}", strip_verbatim_prefix(&src.to_string_lossy()).trim_end_matches(['\\', '/'])));
    if let Err(e) = fs::rename(&src, &backup) {
        let _ = fs::remove_dir_all(&target_ws_dir);
        return Err(format!("原目录被 Steam 或 Wallpaper Engine 占用，请先完全退出 Steam 与 Wallpaper Engine 后再执行搬家：{e}"));
    }
    if let Err(err) = create_ntfs_junction(&src, &target_ws_dir) {
        let _ = fs::remove_dir(&src);
        if !src.exists() && backup.exists() && let Err(rb_err) = fs::rename(&backup, &src) {
            return Err(format!("{err}；且自动回滚原目录失败（{rb_err}）。原备份已保留于 {}，目标副本保留于 {}，请手动恢复。", backup.display(), target_ws_dir.display()));
        }
        let _ = fs::remove_dir_all(&target_ws_dir);
        return Err(err);
    }
    let recycled = try_send_to_recycle_bin(&backup);
    Ok((target_ws_dir.to_string_lossy().into_owned(), copied_bytes, recycled, (!recycled).then(|| backup.to_string_lossy().into_owned())))
}

pub fn create_ntfs_junction(junction_path: &Path, target_dir: &Path) -> Result<(), String> {
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    let clean = strip_verbatim_prefix(&abs_path(target_dir).to_string_lossy());
    let print_target = if clean.len() > 3 { clean.trim_end_matches(['\\', '/']).to_string() } else { clean };
    let sub_units: Vec<u16> = OsStr::new(&format!(r"\??\{print_target}")).encode_wide().collect();
    let print_units: Vec<u16> = OsStr::new(&print_target).encode_wide().collect();
    let to_u16_bytes = |n: usize| n.checked_mul(2).and_then(|v| u16::try_from(v).ok()).ok_or_else(|| "目标路径过长，无法创建目录联接。".to_string());
    let (sub_len, print_len) = (to_u16_bytes(sub_units.len())?, to_u16_bytes(print_units.len())?);
    let print_off = sub_len.checked_add(2).ok_or_else(|| "目标路径过长。".to_string())?;
    let reparse_len = u16::try_from(8 + (sub_units.len() + 1 + print_units.len() + 1) * 2).map_err(|_| "目录联接重解析缓冲区超限。".to_string())?;

    let mut buffer = Vec::with_capacity(8 + reparse_len as usize);
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    for v in [reparse_len, 0u16, 0u16, sub_len, print_off, print_len] { buffer.extend_from_slice(&v.to_le_bytes()); }
    for u in sub_units.iter().chain(Some(&0)).chain(print_units.iter()).chain(Some(&0)) { buffer.extend_from_slice(&u.to_le_bytes()); }

    fs::create_dir(junction_path).map_err(|e| format!("创建目录联接挂载点失败：{e}"))?;
    let jw = to_wide_null(junction_path);
    // SAFETY: Valid UTF-16 path; handle is closed immediately after DeviceIoControl.
    let handle = unsafe {
        CreateFileW(PCWSTR(jw.as_ptr()), FILE_GENERIC_WRITE.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, None)
    }.map_err(|e| { let _ = fs::remove_dir(junction_path); format!("打开目录联接句柄失败：{e}") })?;
    let mut returned = 0u32;
    // SAFETY: `buffer` holds a valid mount-point REPARSE_DATA_BUFFER.
    let io_res = unsafe { DeviceIoControl(handle, FSCTL_SET_REPARSE_POINT, Some(buffer.as_ptr().cast()), buffer.len() as u32, None, 0, Some(&mut returned), None) };
    unsafe { let _ = CloseHandle(handle); }
    io_res.map_err(|e| { let _ = fs::remove_dir(junction_path); format!("创建 NTFS 目录联接失败：{e}") })
}

fn compute_ffmpeg_metrics(tick: &FfmpegProgressTick, dur: Option<f64>, idx: usize, total: usize, base: f64, started: Instant) -> (Option<f64>, f64, Option<u64>) {
    let fp = dur.map(|d| ((tick.out_time_secs / d) * 100.0).clamp(0.0, 99.5));
    let op = fp.map(|f| (((idx as f64) + f / 100.0) / (total.max(1) as f64) * 100.0).clamp(0.0, 99.8)).unwrap_or(base);
    let eta = dur.and_then(|d| {
        let rem = (d - tick.out_time_secs).max(0.0);
        if let Some(sp) = tick.speed_factor.filter(|&s| s > 0.01) { return Some((rem / sp).ceil() as u64); }
        let frac = (tick.out_time_secs / d).clamp(0.0, 1.0);
        (frac >= 0.03).then(|| ((started.elapsed().as_secs_f64() / frac) * (1.0 - frac)).ceil() as u64)
    });
    (fp, op, eta)
}

pub fn slim_workshop_videos<FProgress: FnMut(ToolboxProgressPayload)>(
    targets: &[WallpaperItem],
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<(usize, i64), String> {
    if targets.is_empty() { return Err("当前没有找到需要瘦身压制的大体积 MP4 视频壁纸。".to_string()); }
    let ffmpeg = find_executable("ffmpeg.exe").ok_or_else(|| "未找到 ffmpeg.exe，无法进行 H.265 无损感瘦身压制。".to_string())?;
    let ffprobe = find_executable("ffprobe.exe");
    let (mut slimmed, mut saved, total) = (0usize, 0i64, targets.len());

    for (i, item) in targets.iter().enumerate() {
        if is_cancelled(cancel) { return Err(CANCELLED_ERR.to_string()); }
        let src = Path::new(&item.source_path);
        if !src.is_file() { continue; }
        let old_bytes = fs::metadata(src).map(|m| m.len() as i64).unwrap_or(0);
        let dur = probe_or_fallback_cancellable(src, ffprobe.as_deref(), cancel).duration_seconds.filter(|&d| d > 0.05);
        if is_cancelled(cancel) { return Err(CANCELLED_ERR.to_string()); }
        let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let parent = src.parent().unwrap_or(Path::new("."));
        let tmp = parent.join(format!(".{stem}.h265_tmp_{}_{seq}.mp4", std::process::id()));
        let base_overall = ((i as f64 / total as f64) * 100.0).clamp(0.0, 99.5);
        let msg = format!("正在压制 ({}/{total})：{}", i + 1, item.title);

        on_progress(ToolboxProgressPayload {
            task_kind: "slim-videos".into(), message: msg.clone(), current_index: i + 1, total_count: total,
            file_percent: dur.map(|_| 0.0), overall_percent: Some(base_overall),
            saved_bytes: (saved > 0).then_some(saved), eta_seconds: None, cancellable: true,
        });
        let mut args = os_args(["-y", "-i"]);
        args.push(src.as_os_str().to_os_string());
        args.extend(os_args(["-c:v", "libx265", "-crf", "23", "-preset", "medium", "-tag:v", "hvc1", "-c:a", "copy", "-movflags", "+faststart"]));
        args.push(tmp.as_os_str().to_os_string());

        let started = Instant::now();
        let ok = run_ffmpeg_progress(&ffmpeg, &args, None, Duration::from_secs(900), cancel, |tick| {
            let (fp, op, eta) = compute_ffmpeg_metrics(&tick, dur, i, total, base_overall, started);
            on_progress(ToolboxProgressPayload {
                task_kind: "slim-videos".into(), message: msg.clone(), current_index: i + 1, total_count: total,
                file_percent: fp, overall_percent: Some(op), saved_bytes: (saved > 0).then_some(saved), eta_seconds: eta, cancellable: true,
            });
        }).inspect_err(|_| remove_file_with_retry(&tmp))?;

        let new_bytes = fs::metadata(&tmp).map(|m| m.len() as i64).unwrap_or(0);
        if !ok || new_bytes <= 1024 || new_bytes >= (old_bytes as f64 * 0.92) as i64 {
            remove_file_with_retry(&tmp);
            continue;
        }
        let bak = parent.join(format!(".{stem}.orig_bak_{}_{seq}.mp4", std::process::id()));
        if fs::rename(src, &bak).is_err() { remove_file_with_retry(&tmp); continue; }
        if fs::rename(&tmp, src).is_err() { let _ = fs::rename(&bak, src); remove_file_with_retry(&tmp); continue; }
        if !try_send_to_recycle_bin(&bak) { remove_file_with_retry(&bak); }
        if !bak.exists() { saved += old_bytes - new_bytes; }
        slimmed += 1;
    }
    Ok((slimmed, saved))
}

static LOCAL_IMPORT_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn pick_local_wallpaper_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("壁纸图片与视频", &["png", "jpg", "jpeg", "webp", "bmp", "gif", "avif", "mp4", "webm", "mkv", "mov", "avi", "m4v"])
        .pick_files()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.is_file())
        .collect()
}

pub fn decode_base64_bytes(input: &str) -> Result<Vec<u8>, String> {
    let raw = input.trim();
    let payload = raw.split_once(',').map_or(raw, |(_, after)| after);
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for &b in payload.as_bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return Err("拖入文件内容编码无效。".to_string()),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn find_imported_by_sha(managed_root: &Path, sha_hex: &str) -> Option<(PathBuf, String)> {
    let rd = fs::read_dir(managed_root).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() { continue; }
        let Ok(bytes) = fs::read(p.join("project.json")) else { continue };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
        if val.get("wallpullSha256").and_then(|v| v.as_str()).is_some_and(|s| s.eq_ignore_ascii_case(sha_hex)) {
            let title = val.get("title").and_then(|v| v.as_str()).unwrap_or("本机壁纸").to_string();
            return Some((p, title));
        }
    }
    None
}

fn stream_file_sha256(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = fs::File::open(path).map_err(|e| format!("无法读取文件：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn persist_local_wallpaper_in_root(
    managed_root: &Path,
    file_name: &str,
    sha_hex: &str,
    write_payload: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(PathBuf, String), String> {
    fs::create_dir_all(managed_root).map_err(|e| format!("无法创建本机导入目录：{e}"))?;
    if let Some(existing) = find_imported_by_sha(managed_root, sha_hex) {
        return Ok(existing);
    }
    let ext = Path::new(file_name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "avif" | "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v") {
        return Err(format!("暂不支持将 .{ext} 导入壁纸库，请选择图片或视频文件。"));
    }
    let clean_name = get_safe_file_name(file_name, &format!("wallpaper.{ext}"));
    let title = Path::new(&clean_name).file_stem().and_then(|s| s.to_str()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("本机壁纸").to_string();
    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let seq = LOCAL_IMPORT_SEQ.fetch_add(1, Ordering::Relaxed) % 1000;
    let folder_id = format!("99{:013}{:03}", now_ms % 10_000_000_000_000, seq);
    let project_dir = managed_root.join(folder_id);
    let res: Result<(), String> = (|| {
        fs::create_dir_all(&project_dir).map_err(|e| format!("创建导入目录失败：{e}"))?;
        let final_path = get_unique_destination_path(&project_dir, &clean_name);
        write_payload(&final_path)?;
        let stored_rel = final_path.file_name().and_then(|n| n.to_str()).unwrap_or(&clean_name);
        let media_type = if detect_media_type(&final_path) == Some("video") { "video" } else { "image" };
        let pj = serde_json::to_vec_pretty(&serde_json::json!({
            "title": title, "file": stored_rel, "type": media_type,
            "contentrating": "Everyone", "wallpullSource": "本机导入", "wallpullSha256": sha_hex,
        })).map_err(|e| e.to_string())?;
        fs::write(project_dir.join("project.json"), pj).map_err(|e| format!("写入壁纸元数据失败：{e}"))
    })();
    if let Err(err) = res {
        let _ = fs::remove_dir_all(&project_dir);
        return Err(err);
    }
    Ok((project_dir, title))
}

pub fn import_local_wallpaper_file(src_path: &Path) -> Result<(PathBuf, String), String> {
    let name = src_path.file_name().and_then(|n| n.to_str()).unwrap_or("wallpaper.png");
    let sha_hex = stream_file_sha256(src_path)?;
    persist_local_wallpaper_in_root(&imported_wallpapers_root(), name, &sha_hex, |dest| {
        fs::copy(src_path, dest).map(|_| ()).map_err(|e| format!("拷贝壁纸文件失败：{e}"))
    })
}

pub fn import_local_wallpaper_bytes(file_name: &str, bytes: &[u8]) -> Result<(PathBuf, String), String> {
    if bytes.is_empty() { return Err("拖入的文件内容为空。".to_string()); }
    let sha_hex = hex::encode(Sha256::digest(bytes));
    persist_local_wallpaper_in_root(&imported_wallpapers_root(), file_name, &sha_hex, |dest| {
        fs::write(dest, bytes).map_err(|e| format!("写入壁纸文件失败：{e}"))
    })
}

#[derive(Debug, Clone)]
pub struct SceneRecordOptions {
    pub duration_secs: u32,
    pub fps: u32,
    pub resolution: String,
    pub include_audio: bool,
}

pub fn pick_save_mp4_path(suggested_stem: &str, default_dir: &str) -> Option<PathBuf> {
    let base = get_safe_file_name(suggested_stem, "scene-wallpaper");
    let mut dlg = rfd::FileDialog::new()
        .add_filter("MP4 高清视频", &["mp4"])
        .set_file_name(format!("{base}.mp4"));
    let dir = Path::new(default_dir);
    if dir.is_dir() { dlg = dlg.set_directory(dir); }
    dlg.save_file().map(|p| if p.extension().is_some() { p } else { p.with_extension("mp4") })
}

pub fn capture_scene_snapshot_png(
    item: &WallpaperItem,
    max_w: u32,
    max_h: u32,
    dest_png: &Path,
    cancel: &AtomicBool,
) -> Result<(u32, u32), String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let exe = std::env::current_exe().map_err(|e| format!("无法定位场景渲染器：{e}"))?;
    let dir = Path::new(&item.workshop_directory);
    if !dir.is_dir() { return Err("找不到该 2D 场景壁纸的项目目录。".to_string()); }

    let assets = try_find_install_directory(dir.to_str()).map(|d| d.join("assets")).filter(|d| d.is_dir());
    let props_file = crate::live_scene::scene_properties_path(&item.workshop_id).filter(|p| p.is_file());

    let mut worker_cmd = Command::new(&exe);
    worker_cmd
        .creation_flags(CREATE_NO_WINDOW)
        .arg("--record-live-scene")
        .arg(dir)
        .arg("--width").arg(max_w.clamp(320, 3840).to_string())
        .arg("--height").arg(max_h.clamp(240, 2160).to_string())
        .arg("--fps").arg("30")
        .arg("--frames").arg("1")
        .arg("--warmup").arg("18");
    if let Some(a) = &assets { worker_cmd.arg("--assets").arg(a); }
    if let Some(p) = &props_file { worker_cmd.arg("--props-file").arg(p); }
    let mut worker = worker_cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动 2D 场景快照渲染失败：{e}"))?;
    assign_child_to_job(&worker);

    let mut w_out = worker.stdout.take().ok_or("无法读取场景快照流。")?;
    let mut hdr = [0u8; 8];
    if let Err(e) = w_out.read_exact(&mut hdr) {
        let _ = worker.kill();
        let _ = worker.wait();
        return Err(format!("读取 2D 场景快照头失败：{e}"));
    }
    let width = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let height = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if width < 2 || height < 2 || width > 7680 || height > 4320 {
        let _ = worker.kill();
        let _ = worker.wait();
        return Err("2D 场景快照尺寸异常。".to_string());
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = worker.kill();
        let _ = worker.wait();
        return Err(CANCELLED_ERR.to_string());
    }
    let byte_len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    let mut rgba = vec![0u8; byte_len];
    if let Err(e) = w_out.read_exact(&mut rgba) {
        let _ = worker.kill();
        let _ = worker.wait();
        return Err(format!("读取 2D 场景帧数据失败：{e}"));
    }
    let _ = worker.wait();

    // Strip alpha channel to opaque RGB so upscalers never turn transparent edges black
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for px in rgba.as_chunks::<4>().0 {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let img = image::RgbImage::from_raw(width, height, rgb).ok_or("构建 2D 场景帧图像失败。")?;
    if let Some(parent) = dest_png.parent() {
        let _ = fs::create_dir_all(parent);
    }
    img.save(dest_png).map_err(|e| format!("保存 2D 场景快照失败：{e}"))?;
    Ok((width, height))
}

pub fn record_scene_to_video<FProgress: FnMut(ToolboxProgressPayload)>(
    item: &WallpaperItem,
    opts: &SceneRecordOptions,
    output_mp4: &Path,
    cancel: &AtomicBool,
    mut on_progress: FProgress,
) -> Result<(u32, u32, u64), String> {
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ffmpeg = find_executable("ffmpeg.exe")
        .ok_or_else(|| "未检测到 FFmpeg，请先在「设置 → 工具目录」配置 ffmpeg.exe 后再录制动态场景视频。".to_string())?;
    let exe = std::env::current_exe().map_err(|e| format!("无法定位场景录制器：{e}"))?;
    let dir = Path::new(&item.workshop_directory);
    if !dir.is_dir() { return Err("找不到该 2D 场景壁纸的项目目录。".to_string()); }

    let duration_secs = opts.duration_secs.clamp(3, 30);
    let fps = if opts.fps <= 30 { 30 } else { 60 };
    let total_frames = duration_secs * fps;
    let warmup_frames = fps;
    let (max_w, max_h) = match opts.resolution.trim().to_ascii_lowercase().as_str() {
        "1080p" => (1920u32, 1080u32),
        "2k" => (2560u32, 1440u32),
        "4k" | "original" => (3840u32, 2160u32),
        _ => (1920u32, 1080u32),
    };

    on_progress(ToolboxProgressPayload {
        task_kind: "scene-record".into(),
        message: format!("正在初始化 2D 场景渲染器：{}…", item.title),
        current_index: 0,
        total_count: total_frames as usize,
        file_percent: Some(0.0),
        overall_percent: Some(2.0),
        saved_bytes: None,
        eta_seconds: None,
        cancellable: true,
    });

    let assets = try_find_install_directory(dir.to_str()).map(|d| d.join("assets")).filter(|d| d.is_dir());
    let props_file = crate::live_scene::scene_properties_path(&item.workshop_id).filter(|p| p.is_file());

    let mut worker_cmd = Command::new(&exe);
    worker_cmd
        .creation_flags(CREATE_NO_WINDOW)
        .arg("--record-live-scene")
        .arg(dir)
        .arg("--width").arg(max_w.to_string())
        .arg("--height").arg(max_h.to_string())
        .arg("--fps").arg(fps.to_string())
        .arg("--frames").arg(total_frames.to_string())
        .arg("--warmup").arg(warmup_frames.to_string());
    if let Some(a) = &assets { worker_cmd.arg("--assets").arg(a); }
    if let Some(p) = &props_file { worker_cmd.arg("--props-file").arg(p); }
    let mut worker = worker_cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动 2D 场景录制器失败：{e}"))?;
    assign_child_to_job(&worker);

    let worker_err_buf = std::sync::Arc::new(Mutex::new(String::new()));
    let worker_err_handle = worker.stderr.take().and_then(|stderr| {
        let buf = worker_err_buf.clone();
        std::thread::Builder::new().name("wallpull-rec-werr".into()).spawn(move || {
            let mut s = String::new();
            let _ = stderr.take(4096).read_to_string(&mut s);
            if let Ok(mut g) = buf.lock() { *g = s.trim().to_string(); }
        }).ok()
    });

    let mut w_out = worker.stdout.take().ok_or("无法读取场景录制帧流。")?;
    let mut hdr = [0u8; 8];
    if let Err(e) = w_out.read_exact(&mut hdr) {
        let _ = worker.kill();
        let _ = worker.wait();
        if let Some(h) = worker_err_handle { let _ = h.join(); }
        let detail = worker_err_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
        return Err(if !detail.is_empty() { detail } else { format!("场景录制初始化失败：{e}") });
    }
    let width = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let height = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if width < 2 || height < 2 || width > 7680 || height > 4320 {
        let _ = worker.kill();
        let _ = worker.wait();
        return Err("场景输出尺寸异常，无法录制。".to_string());
    }

    if let Some(parent) = output_mp4.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建导出目录：{e}"))?;
    }
    let tmp_mp4 = output_mp4.with_file_name(format!(
        ".wallpull_rec_{}_{}.mp4",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));

    let audio_path = if opts.include_audio {
        item.audio_paths.as_ref().and_then(|v| v.first()).map(PathBuf::from).filter(|p| p.is_file())
    } else {
        None
    };

    let mut ff_cmd = Command::new(&ffmpeg);
    ff_cmd.creation_flags(CREATE_NO_WINDOW)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .arg("-s").arg(format!("{width}x{height}"))
        .arg("-r").arg(fps.to_string())
        .args(["-i", "pipe:0"]);

    if let Some(ref audio) = audio_path {
        let fade_start = (duration_secs as f64 - 0.75).max(0.2);
        ff_cmd
            .args(["-stream_loop", "-1", "-i"])
            .arg(audio)
            .args(["-map", "0:v:0", "-map", "1:a:0", "-t"])
            .arg(duration_secs.to_string())
            .args(["-af", &format!("afade=t=in:st=0:d=0.35,afade=t=out:st={fade_start:.2}:d=0.75")])
            .args(["-c:a", "aac", "-b:a", "192k"]);
    }

    ff_cmd
        .args(["-c:v", "libx264", "-preset", "medium", "-crf", "17", "-pix_fmt", "yuv420p", "-movflags", "+faststart"])
        .arg(&tmp_mp4);

    let mut ff = ff_cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = worker.kill();
            let _ = worker.wait();
            format!("启动 FFmpeg 编码器失败：{e}")
        })?;
    assign_child_to_job(&ff);

    let ff_err_buf = std::sync::Arc::new(Mutex::new(String::new()));
    let ff_err_handle = ff.stderr.take().and_then(|stderr| {
        let buf = ff_err_buf.clone();
        std::thread::Builder::new().name("wallpull-rec-fferr".into()).spawn(move || {
            let mut s = String::new();
            let _ = stderr.take(4096).read_to_string(&mut s);
            if let Ok(mut g) = buf.lock() { *g = s.trim().to_string(); }
        }).ok()
    });

    let frame_bytes = (width as usize) * (height as usize) * 4;
    let mut frame_buf = vec![0u8; frame_bytes];
    let started = Instant::now();
    let mut last_report = Instant::now() - Duration::from_secs(1);

    let stream_res: Result<(), String> = (|| {
        let mut ff_in = ff.stdin.take().ok_or("无法连接 FFmpeg 输入流。")?;
        for idx in 0..total_frames {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERR.to_string());
            }
            w_out.read_exact(&mut frame_buf).map_err(|e| format!("读取第 {} 帧渲染画面失败：{e}", idx + 1))?;
            ff_in.write_all(&frame_buf).map_err(|e| format!("写入 FFmpeg 编码流失败：{e}"))?;
            let done = idx + 1;
            if done == total_frames || last_report.elapsed() >= Duration::from_millis(120) {
                last_report = Instant::now();
                let pct = ((done as f64 / total_frames as f64) * 96.0).clamp(2.0, 96.0);
                let elapsed = started.elapsed().as_secs_f64();
                let eta = if done >= 8 && elapsed > 0.3 {
                    Some(((total_frames - done) as f64 / (done as f64 / elapsed)).ceil() as u64)
                } else {
                    None
                };
                on_progress(ToolboxProgressPayload {
                    task_kind: "scene-record".into(),
                    message: format!("正在渲染 {width}×{height} {fps}fps ({done}/{total_frames} 帧)"),
                    current_index: done as usize,
                    total_count: total_frames as usize,
                    file_percent: Some(pct),
                    overall_percent: Some(pct),
                    saved_bytes: None,
                    eta_seconds: eta,
                    cancellable: true,
                });
            }
        }
        let _ = ff_in.flush();
        Ok(())
    })();

    if let Err(err) = stream_res {
        let _ = worker.kill();
        let _ = ff.kill();
        let _ = worker.wait();
        let _ = ff.wait();
        if let Some(h) = worker_err_handle { let _ = h.join(); }
        if let Some(h) = ff_err_handle { let _ = h.join(); }
        remove_file_with_retry(&tmp_mp4);
        if err == CANCELLED_ERR { return Err(CANCELLED_ERR.to_string()); }
        let detail = ff_err_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
        let w_detail = worker_err_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
        return Err(if !w_detail.is_empty() { w_detail } else if !detail.is_empty() { detail } else { err });
    }

    on_progress(ToolboxProgressPayload {
        task_kind: "scene-record".into(),
        message: "正在封装 MP4 视频文件…".into(),
        current_index: total_frames as usize,
        total_count: total_frames as usize,
        file_percent: Some(98.0),
        overall_percent: Some(98.0),
        saved_bytes: None,
        eta_seconds: Some(1),
        cancellable: false,
    });

    let _ = worker.wait();
    let ff_status = ff.wait().map_err(|e| format!("等待 FFmpeg 完成失败：{e}"))?;
    if let Some(h) = worker_err_handle { let _ = h.join(); }
    if let Some(h) = ff_err_handle { let _ = h.join(); }

    if !ff_status.success() {
        remove_file_with_retry(&tmp_mp4);
        let detail = ff_err_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
        return Err(if !detail.is_empty() { format!("视频编码失败：{detail}") } else { "FFmpeg 视频编码失败。".to_string() });
    }

    let size = fs::metadata(&tmp_mp4).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        remove_file_with_retry(&tmp_mp4);
        return Err("生成的视频文件为空。".to_string());
    }
    if output_mp4.exists() { remove_file_with_retry(output_mp4); }
    fs::rename(&tmp_mp4, output_mp4).or_else(|_| {
        fs::copy(&tmp_mp4, output_mp4).map(|_| ()).inspect(|_| remove_file_with_retry(&tmp_mp4))
    }).map_err(|e| {
        remove_file_with_retry(&tmp_mp4);
        format!("保存视频文件失败：{e}")
    })?;

    Ok((width, height, size))
}

pub fn pick_toolbox_media_files() -> Vec<PickedToolboxFile> {
    let Some(paths) = rfd::FileDialog::new()
        .add_filter("媒体文件", &["png", "jpg", "jpeg", "webp", "avif", "bmp", "gif", "ico", "mp4", "webm", "mkv", "mov", "avi", "mp3", "flac", "wav", "ogg", "m4a"])
        .pick_files()
    else {
        return Vec::new();
    };
    paths.into_iter().filter(|p| p.is_file()).map(|p| {
        let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        let kind = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "avif" | "bmp" | "gif" | "ico" => "image",
            "mp4" | "webm" | "mkv" | "mov" | "avi" => "video",
            _ => "audio",
        }.to_string();
        PickedToolboxFile {
            path: p.to_string_lossy().into_owned(),
            name: p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string(),
            size: fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0),
            ext, kind,
        }
    }).collect()
}

fn convert_single_pure_rust(src: &Path, dest: &Path, fmt: &str, trim_alpha: bool) -> Result<(), String> {
    if fmt == "ico" { return pack_multi_size_ico_pure_rust(src, dest); }
    let decoded = load_oriented_image(src)?;
    let img = if trim_alpha { trim_transparent_edges(decoded) } else { decoded };
    save_raster_image(img, dest, fmt)
}

pub fn convert_toolbox_media<FProgress: FnMut(ToolboxProgressPayload)>(
    paths: &[String],
    target_format: &str,
    strip_metadata: bool,
    trim_transparency: bool,
    export_directory: &str,
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<(usize, String), String> {
    let valid_paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).filter(|p| p.is_file()).collect();
    if valid_paths.is_empty() { return Err("没有找到有效的待转换文件。".to_string()); }
    let out_folder = abs_path(Path::new(export_directory)).join("格式工坊");
    fs::create_dir_all(&out_folder).map_err(|e| format!("无法创建格式工坊目录：{e}"))?;

    let fmt = target_format.trim().to_ascii_lowercase();
    let total = valid_paths.len();
    let is_pure_rust = fmt == "ico" || (matches!(fmt.as_str(), "png" | "jpg" | "webp" | "bmp") && valid_paths.iter().all(|p| detect_media_type(p) == Some("image")));
    if is_pure_rust && total > 1 {
        let (done, ok_count, reserved) = (AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(HashSet::new()));
        run_with_progress_channel(
            |tx| {
                valid_paths.par_iter().enumerate().try_for_each(|(i, src)| -> Result<(), String> {
                    if is_cancelled(cancel) { return Err(CANCELLED_ERR.to_string()); }
                    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                    let base = get_safe_file_name(src.file_stem().and_then(|s| s.to_str()).unwrap_or("item"), &format!("item-{}", i + 1));
                    let cur = done.fetch_add(1, Ordering::Relaxed) + 1;
                    let _ = tx.send(ToolboxProgressPayload {
                        task_kind: "convert".into(), message: format!("格式工坊处理中 ({cur}/{total}): {name}"),
                        current_index: cur, total_count: total, file_percent: None,
                        overall_percent: Some((((cur - 1) as f64 / total as f64) * 100.0).clamp(0.0, 99.5)),
                        saved_bytes: None, eta_seconds: None, cancellable: true,
                    });
                    let dest = reserve_unique_dest(&out_folder, &format!("{base}.{fmt}"), &reserved);
                    convert_single_pure_rust(src, &dest, &fmt, trim_transparency)?;
                    ok_count.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                })
            },
            &mut on_progress,
        )?;
        return Ok((ok_count.load(Ordering::Relaxed), out_folder.to_string_lossy().into_owned()));
    }

    let ffprobe = find_executable("ffprobe.exe");
    let mut success = 0usize;
    for (i, src) in valid_paths.iter().enumerate() {
        if is_cancelled(cancel) { return Err(CANCELLED_ERR.to_string()); }
        let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let base = get_safe_file_name(src.file_stem().and_then(|s| s.to_str()).unwrap_or("item"), &format!("item-{}", i + 1));
        let base_overall = ((i as f64 / total as f64) * 100.0).clamp(0.0, 99.5);
        let msg = format!("格式工坊处理中 ({}/{total}): {name}", i + 1);
        on_progress(ToolboxProgressPayload {
            task_kind: "convert".into(), message: msg.clone(), current_index: i + 1, total_count: total,
            file_percent: None, overall_percent: Some(base_overall), saved_bytes: None, eta_seconds: None, cancellable: true,
        });
        if fmt == "ico" {
            convert_single_pure_rust(src, &get_unique_destination_path(&out_folder, &format!("{base}.ico")), "ico", false)?;
            success += 1;
            continue;
        }
        if matches!(fmt.as_str(), "png" | "jpg" | "webp" | "bmp") {
            let dest = get_unique_destination_path(&out_folder, &format!("{base}.{fmt}"));
            if convert_single_pure_rust(src, &dest, &fmt, trim_transparency).is_ok() { success += 1; continue; }
        }
        let ffmpeg = find_executable("ffmpeg.exe").ok_or_else(|| "该高级音视频/特效格式转换需要 ffmpeg.exe，请放入同级 Tools 目录或配置系统 PATH。".to_string())?;
        let mut temp_trimmed = None;
        let ffmpeg_src = if trim_transparency && matches!(fmt.as_str(), "avif" | "png" | "jpg" | "webp") {
            if let Ok(dec) = load_oriented_image(src) {
                let tmp_png = std::env::temp_dir().join(format!("wallpull_trim_{}_{}.png", std::process::id(), TEMP_SEQ.fetch_add(1, Ordering::Relaxed)));
                if trim_transparent_edges(dec).save_with_format(&tmp_png, ImageFormat::Png).is_ok() { temp_trimmed = Some(tmp_png); }
            }
            temp_trimmed.as_deref().unwrap_or(src.as_path())
        } else {
            src.as_path()
        };
        let dur = probe_or_fallback_cancellable(src, ffprobe.as_deref(), cancel).duration_seconds.filter(|&d| d > 0.05);
        if is_cancelled(cancel) { return Err(CANCELLED_ERR.to_string()); }
        let (out_ext, mut full_args) = build_ffmpeg_args(ffmpeg_src, &fmt, strip_metadata);
        let dest = get_unique_destination_path(&out_folder, &format!("{base}.{out_ext}"));
        full_args.push(dest.to_string_lossy().into_owned());
        let started = Instant::now();
        let res = run_ffmpeg_progress(&ffmpeg, &os_args(&full_args), None, Duration::from_secs(600), cancel, |tick| {
            let (fp, op, eta) = compute_ffmpeg_metrics(&tick, dur, i, total, base_overall, started);
            on_progress(ToolboxProgressPayload {
                task_kind: "convert".into(), message: msg.clone(), current_index: i + 1, total_count: total,
                file_percent: fp, overall_percent: Some(op), saved_bytes: None, eta_seconds: eta, cancellable: true,
            });
        });
        if let Some(t) = temp_trimmed { let _ = fs::remove_file(t); }
        let ok = res.inspect_err(|_| remove_file_with_retry(&dest))?;
        if !ok || !dest.is_file() { remove_file_with_retry(&dest); return Err(format!("转换 {name} 失败。")); }
        success += 1;
    }
    Ok((success, out_folder.to_string_lossy().into_owned()))
}

fn trim_transparent_edges(img: image::DynamicImage) -> image::DynamicImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 { return img; }
    let (raw, row_bytes) = (rgba.as_raw(), (w as usize) * 4);
    let row_ink = |y: u32| raw[(y as usize) * row_bytes..(y as usize + 1) * row_bytes].as_chunks::<4>().0.iter().any(|p| p[3] > 0);
    let Some(min_y) = (0..h).find(|&y| row_ink(y)) else { return img };
    let max_y = (min_y..h).rev().find(|&y| row_ink(y)).unwrap_or(min_y);
    let col_ink = |x: u32| (min_y..=max_y).any(|y| raw[(y as usize) * row_bytes + (x as usize) * 4 + 3] > 0);
    let min_x = (0..w).find(|&x| col_ink(x)).unwrap_or(0);
    let max_x = (min_x..w).rev().find(|&x| col_ink(x)).unwrap_or(min_x);
    let (cw, ch) = (max_x - min_x + 1, max_y - min_y + 1);
    if cw == w && ch == h { img } else { img.crop_imm(min_x, min_y, cw, ch) }
}

fn build_ffmpeg_args(src: &Path, fmt: &str, strip_metadata: bool) -> (&'static str, Vec<String>) {
    let mut args = vec!["-y".into(), "-i".into(), src.to_string_lossy().into_owned()];
    if strip_metadata { args.extend(["-map_metadata".into(), "-1".into()]); }
    let (ext, extra): (&'static str, &[&str]) = match fmt {
        "jpg" => ("jpg", &["-q:v", "2"]),
        "webp" => ("webp", &["-quality", "92"]),
        "avif" => ("avif", &["-c:v", "libaom-av1", "-still-picture", "1", "-crf", "24", "-b:v", "0"]),
        "mp4" => ("mp4", &["-c:v", "libx264", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart"]),
        "mp4-h265" => ("mp4", &["-c:v", "libx265", "-crf", "23", "-tag:v", "hvc1", "-c:a", "copy", "-movflags", "+faststart"]),
        "webm" => ("webm", &["-c:v", "libvpx-vp9", "-crf", "28", "-b:v", "0"]),
        "gif" => ("gif", &["-vf", "fps=18,scale=640:-1:flags=lanczos,split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse"]),
        "extract-mp3" | "mp3" => ("mp3", &["-vn", "-c:a", "libmp3lame", "-b:a", "320k"]),
        "extract-flac" | "flac" => ("flac", &["-vn", "-c:a", "flac"]),
        "mute-mp4" => ("mp4", &["-c:v", "copy", "-an", "-movflags", "+faststart"]),
        "wav" => ("wav", &["-vn", "-c:a", "pcm_s16le"]),
        "ogg" => ("ogg", &["-vn", "-c:a", "libvorbis", "-q:a", "7"]),
        _ => ("png", &[]),
    };
    args.extend(extra.iter().map(|s| (*s).to_string()));
    (ext, args)
}

pub fn unpack_external_packages<FProgress: FnMut(ToolboxProgressPayload)>(
    export_directory: &str,
    cancel: Option<&AtomicBool>,
    on_progress: FProgress,
) -> Result<Option<(usize, usize, String)>, String> {
    let Some(picked) = rfd::FileDialog::new().add_filter("Wallpaper Engine 包 (.pkg, .tex)", &["pkg", "tex"]).pick_files() else {
        return Ok(None);
    };
    if picked.is_empty() { return Ok(None); }
    let unpack_root = abs_path(Path::new(export_directory)).join("野生解包");
    fs::create_dir_all(&unpack_root).map_err(|e| format!("无法创建解包输出目录：{e}"))?;

    let (total, done, total_files, total_tex, reserved) = (picked.len(), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(HashSet::new()));
    run_with_progress_channel(
        |tx| {
            picked.par_iter().try_for_each(|src| -> Result<(), String> {
                if is_cancelled(cancel) { return Err(CANCELLED_ERR.to_string()); }
                if !src.is_file() { return Ok(()); }
                let cur = done.fetch_add(1, Ordering::Relaxed) + 1;
                let fname = src.file_name().and_then(|n| n.to_str()).unwrap_or("package");
                let _ = tx.send(ToolboxProgressPayload {
                    task_kind: "unpack".into(), message: format!("正在解包 ({cur}/{total})：{fname}"),
                    current_index: cur, total_count: total, file_percent: None,
                    overall_percent: Some((((cur - 1) as f64 / total.max(1) as f64) * 100.0).clamp(0.0, 99.5)),
                    saved_bytes: None, eta_seconds: None, cancellable: true,
                });
                let safe = get_safe_file_name(src.file_stem().and_then(|s| s.to_str()).unwrap_or("package"), "package");
                let ext = src.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
                if ext == "tex" {
                    let dest = reserve_unique_dest(&unpack_root, &format!("{safe}.png"), &reserved);
                    if decode_tex_file_to_png(src, &dest) {
                        total_files.fetch_add(1, Ordering::Relaxed);
                        total_tex.fetch_add(1, Ordering::Relaxed);
                    } else if let Some(ffmpeg) = find_executable("ffmpeg.exe") {
                        let mut a = os_args(["-y", "-i"]);
                        a.push(src.as_os_str().to_os_string());
                        a.extend(os_args(["-frames:v", "1"]));
                        a.push(dest.as_os_str().to_os_string());
                        let run_res = run_status(&ffmpeg, &a, None, Duration::from_secs(30), cancel).inspect_err(|_| remove_file_with_retry(&dest));
                        if let Err(ref e) = run_res && e == CANCELLED_ERR { return Err(CANCELLED_ERR.to_string()); }
                        if run_res.unwrap_or(false) && fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
                            total_files.fetch_add(1, Ordering::Relaxed);
                            total_tex.fetch_add(1, Ordering::Relaxed);
                        } else {
                            remove_file_with_retry(&dest);
                        }
                    }
                } else if ext == "pkg" {
                    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() % 100_000).unwrap_or(0);
                    let pkg_out = reserve_unique_dest(&unpack_root, &format!("{safe} [{stamp}]"), &reserved);
                    let s = unpack_pkg_file(src, &pkg_out, true)?;
                    total_files.fetch_add(s.extracted_files, Ordering::Relaxed);
                    total_tex.fetch_add(s.decoded_textures, Ordering::Relaxed);
                }
                Ok(())
            })
        },
        on_progress,
    )?;
    let files = total_files.load(Ordering::Relaxed);
    if files == 0 { return Err("未能从所选外部包内解出有效图像或资源。".to_string()); }
    Ok(Some((files, total_tex.load(Ordering::Relaxed), unpack_root.to_string_lossy().into_owned())))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(usize, u64), String> { copy_dir_recursive_inner(src, dst, 0, false) }
fn copy_dir_recursive_strict(src: &Path, dst: &Path) -> Result<(usize, u64), String> { copy_dir_recursive_inner(src, dst, 0, true) }

fn copy_dir_recursive_inner(src: &Path, dst: &Path, depth: u32, fail_on_reparse: bool) -> Result<(usize, u64), String> {
    if depth > 16 { return Err("目录嵌套层级过深，已中止复制以防止无限递归。".to_string()); }
    fs::create_dir_all(dst).map_err(|e| format!("创建目录失败：{e}"))?;
    let (mut subdirs, mut files) = (Vec::new(), Vec::new());
    for entry_res in fs::read_dir(src).map_err(|e| format!("读取目录失败：{e}"))? {
        let entry = entry_res.map_err(|e| format!("遍历目录项失败：{e}"))?;
        let p = entry.path();
        let meta = fs::symlink_metadata(&p).map_err(|e| format!("读取文件属性失败 {}：{e}", p.display()))?;
        if is_metadata_reparse(&meta) {
            if fail_on_reparse { return Err(format!("目录中包含重解析点/符号链接 {}，已中止以防迁移遗漏或循环。", p.display())); }
            continue;
        }
        let target = dst.join(entry.file_name());
        if meta.is_dir() { subdirs.push((p, target)); } else if meta.is_file() { files.push((p, target)); }
    }
    let (mut file_count, mut byte_count) = if files.len() >= 4 {
        let sizes: Vec<u64> = files.par_iter()
            .map(|(p, t)| fs::copy(p, t).map_err(|e| format!("复制文件失败 {}：{e}", p.display())))
            .collect::<Result<Vec<_>, _>>()?;
        (sizes.len(), sizes.into_iter().sum())
    } else {
        let mut bytes = 0u64;
        for (p, t) in &files { bytes += fs::copy(p, t).map_err(|e| format!("复制文件失败 {}：{e}", p.display()))?; }
        (files.len(), bytes)
    };
    for (p, t) in subdirs {
        let (c, b) = copy_dir_recursive_inner(&p, &t, depth + 1, fail_on_reparse)?;
        file_count += c;
        byte_count += b;
    }
    Ok((file_count, byte_count))
}

pub fn resolve_target_items(ids: &[String], wallpapers: &HashMap<String, WallpaperItem>) -> Vec<WallpaperItem> {
    let mut seen = HashSet::with_capacity(ids.len());
    ids.iter().filter_map(|id| wallpapers.get(id)).filter(|w| seen.insert(w.id.as_str())).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_ntfs_junction_works_with_shell_metacharacters() {
        let base = std::env::temp_dir().join(format!("wallpull_junc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (target, junc) = (base.join("Target & (Test) ! ^ %TEMP%"), base.join("Link & Mount"));
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("hello.txt"), b"junction_ok").unwrap();
        create_ntfs_junction(&junc, &target).expect("create native NTFS junction");
        assert!(crate::models::is_reparse_point(&junc));
        assert_eq!(&fs::read(junc.join("hello.txt")).unwrap(), b"junction_ok");
        let _ = fs::remove_dir(&junc);
        assert!(target.join("hello.txt").is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_dir_recursive_skips_child_reparse_loops() {
        let base = std::env::temp_dir().join(format!("wallpull_loop_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (src, dst) = (base.join("src"), base.join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("real.txt"), b"ok").unwrap();
        let loop_junc = src.join("self_loop");
        create_ntfs_junction(&loop_junc, &src).unwrap();
        copy_dir_recursive(&src, &dst).unwrap();
        assert!(dst.join("real.txt").is_file());
        assert!(!dst.join("self_loop").exists());
        let _ = fs::remove_dir(&loop_junc);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn semver_comparison_detects_newer_releases() {
        assert!(is_newer_version("v1.0.1", "1.0.0") && is_newer_version("v1.1.0", "1.0.9") && is_newer_version("V2.0.0", "1.9.9"));
        assert!(!is_newer_version("v1.0.0", "1.0.0") && !is_newer_version("1.0.0", "1.0.1") && !is_newer_version("v0.9.9", "1.0.0"));
        assert!(!is_newer_version("v1.0.0-beta.1", "1.0.0") && is_newer_version("v1.0.1-rc.1", "1.0.0"));
    }

    #[test]
    fn extract_release_tag_parses_absolute_and_relative_locations() {
        assert_eq!(extract_release_tag_from_location("https://github.com/XiaonanXY/WallPull/releases/tag/v1.0.0"), Some(("v1.0.0".into(), "https://github.com/XiaonanXY/WallPull/releases/tag/v1.0.0".into())));
        assert_eq!(extract_release_tag_from_location("/XiaonanXY/WallPull/releases/tag/v1.2.3/"), Some(("v1.2.3".into(), "https://github.com/XiaonanXY/WallPull/releases/tag/v1.2.3".into())));
        assert_eq!(extract_release_tag_from_location("https://github.com/XiaonanXY/WallPull/releases"), None);
    }

    #[test]
    fn safe_file_name_escapes_windows_reserved_names() {
        assert_eq!(get_safe_file_name("CON", "fb"), "wp_CON");
        assert_eq!(get_safe_file_name("nul", "fb"), "wp_nul");
        assert_eq!(get_safe_file_name("COM1.txt", "fb"), "wp_COM1.txt");
        assert_eq!(get_safe_file_name("LPT9", "fb"), "wp_LPT9");
        assert_eq!(get_safe_file_name("Normal_Name", "fb"), "Normal_Name");
    }

    #[test]
    fn resolve_vault_directory_never_lands_in_we_scan_tree() {
        let normal = resolve_vault_directory(r"C:\Users\Demo\Desktop\壁纸", None);
        assert!(normal.ends_with(OFFLINE_VAULT_DIR_NAME));
        let inside_we = resolve_vault_directory(r"D:\Steam\steamapps\common\wallpaper_engine\projects\myprojects", None);
        assert!(inside_we.ends_with("OfflineVault"), "must escape WE projects tree: {inside_we:?}");
        let custom_we = Path::new(r"E:\CustomWE");
        let inside_custom = resolve_vault_directory(r"E:\CustomWE\projects\backup", Some(custom_we));
        assert!(inside_custom.ends_with("OfflineVault"), "must escape custom WE install tree: {inside_custom:?}");
    }

    #[test]
    fn archive_writes_only_to_isolated_vault_and_deduplicates_by_workshop_id() {
        let base = std::env::temp_dir().join(format!("wallpull_vault_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src_ws = base.join("workshop").join("3123456789");
        let export_dir = base.join("exports");
        fs::create_dir_all(&src_ws).unwrap();
        fs::write(src_ws.join("scene.pkg"), b"pkg-bytes").unwrap();
        fs::write(src_ws.join("project.json"), br#"{"title":"Demo","workshopid":"3123456789","steamworkshopid":"3123456789"}"#).unwrap();

        let item = WallpaperItem {
            id: "wp-1".into(), workshop_id: "3123456789".into(), title: "Demo".into(), item_type: "image".into(),
            preview_path: String::new(), source_path: src_ws.join("scene.pkg").to_string_lossy().into_owned(),
            workshop_directory: src_ws.to_string_lossy().into_owned(), original_type: "scene".into(),
            resolution: None, duration: None, file_size: 9, asset_paths: None, has_preview: false,
            preview_video_path: None, folder_size: 9, audio_paths: None, color_bucket: None, visual_fingerprint: None, subscribed_at: 0,
        };
        let (ids, dest) = archive_wallpapers_offline(std::slice::from_ref(&item), &export_dir.to_string_lossy(), None, |_| {}).unwrap();
        assert_eq!(ids, vec!["wp-1"]);
        let vault_dir = export_dir.join(OFFLINE_VAULT_DIR_NAME);
        assert_eq!(PathBuf::from(&dest), abs_path(&vault_dir));
        let archived_dir = vault_dir.join("Demo [3123456789]");
        assert!(archived_dir.join("scene.pkg").is_file());
        let pj = fs::read_to_string(archived_dir.join("project.json")).unwrap();
        assert!(!pj.contains("workshopid") && pj.contains("[离线典藏] Demo"));

        // Re-archiving after a Steam title rename must NOT create a duplicate folder for the same workshop_id.
        let mut renamed = item;
        renamed.title = "Demo Renamed".into();
        let (ids2, _) = archive_wallpapers_offline(&[renamed], &export_dir.to_string_lossy(), None, |_| {}).unwrap();
        assert_eq!(ids2, vec!["wp-1"]);
        let entries: Vec<_> = fs::read_dir(&vault_dir).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn migrate_legacy_we_archives_moves_only_wallpull_dirs_and_keeps_user_projects() {
        let base = std::env::temp_dir().join(format!("wallpull_migrate_legacy_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let legacy_mp = base.join("myprojects");
        let vault_dir = base.join(OFFLINE_VAULT_DIR_NAME);
        fs::create_dir_all(legacy_mp.join("WallPull_1001_Alpha")).unwrap();
        fs::write(legacy_mp.join("WallPull_1001_Alpha").join("wallpaper.mp4"), b"video-alpha").unwrap();
        fs::create_dir_all(legacy_mp.join("WallPull_1002_Beta")).unwrap();
        fs::write(legacy_mp.join("WallPull_1002_Beta").join("wallpaper.mp4"), b"video-beta").unwrap();
        // Existing copy of 1002 in vault should deduplicate legacy 1002 without touching vault copy.
        fs::create_dir_all(vault_dir.join("ExistingBeta [1002]")).unwrap();
        fs::write(vault_dir.join("ExistingBeta [1002]").join("wallpaper.mp4"), b"keep-me").unwrap();
        // Non-WallPull user projects and non-numeric WallPull_* names must NEVER be touched.
        fs::create_dir_all(legacy_mp.join("MyCustomEditorProject")).unwrap();
        fs::write(legacy_mp.join("MyCustomEditorProject").join("project.json"), b"{}").unwrap();
        fs::create_dir_all(legacy_mp.join("WallPull_custom_note")).unwrap();
        // Junction inside myprojects must NEVER be followed or deleted.
        let outside = base.join("outside_real");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), b"safe").unwrap();
        create_ntfs_junction(&legacy_mp.join("WallPull_9999_Link"), &outside).unwrap();

        let report = migrate_legacy_we_archives_between(&legacy_mp, &vault_dir);
        assert_eq!(report.migrated, 1);
        assert_eq!(report.deduplicated, 1);
        assert_eq!(report.skipped_locked, 0);
        assert!(!legacy_mp.join("WallPull_1001_Alpha").exists());
        assert!(!legacy_mp.join("WallPull_1002_Beta").exists());
        assert_eq!(fs::read(vault_dir.join("Alpha [1001]").join("wallpaper.mp4")).unwrap(), b"video-alpha");
        assert_eq!(fs::read(vault_dir.join("ExistingBeta [1002]").join("wallpaper.mp4")).unwrap(), b"keep-me");
        assert!(legacy_mp.join("MyCustomEditorProject").join("project.json").is_file());
        assert!(legacy_mp.join("WallPull_custom_note").is_dir());
        assert!(outside.join("keep.txt").is_file());

        let _ = fs::remove_dir(legacy_mp.join("WallPull_9999_Link"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn local_wallpaper_import_creates_99_dir_and_dedups_by_sha256() {
        let base = std::env::temp_dir().join(format!("wallpull_local_import_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let png_bytes = b"\x89PNG\r\n\x1a\ndemo-wallpaper-bytes";
        let sha = hex::encode(Sha256::digest(png_bytes));
        let (dir1, title1) = persist_local_wallpaper_in_root(&base, "Sunset 4K.png", &sha, |dest| fs::write(dest, png_bytes).map_err(|e| e.to_string())).unwrap();
        assert_eq!(title1, "Sunset 4K");
        assert!(dir1.file_name().unwrap().to_string_lossy().starts_with("99"));
        assert!(dir1.join("project.json").is_file());
        let (dir2, _) = persist_local_wallpaper_in_root(&base, "Sunset Duplicate.png", &sha, |dest| fs::write(dest, png_bytes).map_err(|e| e.to_string())).unwrap();
        assert_eq!(dir1, dir2, "identical SHA-256 should deduplicate to the same imported folder");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore]
    fn live_github_release_redirect_check() {
        let (has_update, tag, url) = check_latest_release("1.0.0").expect("live release check should succeed via redirect");
        assert!(!has_update && !tag.is_empty() && url.contains("/releases/tag/"));
    }
}
