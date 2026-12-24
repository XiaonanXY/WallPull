use crate::media::{
    detect_media_type, find_executable, pack_multi_size_ico_pure_rust, probe_or_fallback,
};
use crate::models::{
    AppSettings, ToolboxProgressPayload, WallpaperItem, canonical_path_key, is_metadata_reparse,
    is_reparse_point, strip_verbatim_prefix,
};
use crate::pkg::{decode_tex_file_to_png, ensure_wallpaper_materialized, unpack_pkg_file};
use crate::process_runner::{
    CANCELLED_ERR, assign_child_to_job, drain_pipe_bounded, os_args, remove_file_with_retry,
    run_ffmpeg_progress, run_output, run_status,
};
use crate::scanner::rewrite_as_offline_project_json;
use crate::settings::{
    atomic_commit_file, cache_root, calculate_directory_bytes, imported_wallpapers_root,
    resolve_configured_workshop_roots,
};
use crate::we_bridge::{
    is_wallpaper_engine_running, send_control_command, try_find_install_directory,
};
use image::ImageFormat;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
    GetVolumeInformationW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING, FO_DELETE,
    SHFILEOPSTRUCTW, SHFileOperationW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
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

pub fn format_byte_size(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < units.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{} B", bytes)
    } else if val >= 10.0 {
        let s = format!("{val:.1}");
        let trimmed = s.strip_suffix(".0").unwrap_or(&s);
        format!("{trimmed} {}", units[idx])
    } else {
        let s = format!("{val:.2}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed} {}", units[idx])
    }
}

pub(crate) fn is_windows_reserved_name(stem: &str) -> bool {
    let base = stem.trim().trim_end_matches('.');
    let head = base.split('.').next().unwrap_or(base).trim().to_ascii_uppercase();
    matches!(
        head.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

pub fn get_safe_file_name(value: &str, fallback: &str) -> String {
    let safe: String = value
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_string();
    let base = if safe.is_empty() {
        fallback.to_string()
    } else {
        safe
    };
    let truncated = base
        .chars()
        .take(90)
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .trim()
        .to_string();
    let final_name = if truncated.is_empty() {
        fallback.trim().trim_end_matches('.').to_string()
    } else {
        truncated
    };
    let stem = final_name.split('.').next().unwrap_or(&final_name);
    if is_windows_reserved_name(stem) {
        format!("_{final_name}")
    } else {
        final_name
    }
}

pub fn get_unique_destination_path(directory: &Path, file_name: &str) -> PathBuf {
    let p = Path::new(file_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let mut cand = directory.join(file_name);
    let mut suffix = 2usize;
    while cand.exists() {
        cand = directory.join(format!("{stem} ({suffix}){ext}"));
        suffix += 1;
    }
    cand
}

pub fn clean_track_title(audio_path: &str) -> String {
    let stem = Path::new(audio_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let chars: Vec<char> = stem.chars().collect();
    let trimmed = if chars.len() > 3 && chars[0].is_ascii_digit() && chars[1].is_ascii_digit() && chars[2] == '-' {
        chars[3..].iter().collect::<String>().trim().to_string()
    } else {
        stem.to_string()
    };
    if trimmed.is_empty() {
        stem.to_string()
    } else {
        trimmed
    }
}

pub fn open_wallpaper_folder(source_path: &Path) -> Result<(), String> {
    if !source_path.is_file() {
        return Err(format!("原始壁纸文件已不存在，请重新扫描：{}", source_path.display()));
    }
    let full = std::path::absolute(source_path).unwrap_or_else(|_| source_path.to_path_buf());
    Command::new("explorer.exe")
        .arg("/select,")
        .arg(full)
        .spawn()
        .map_err(|e| format!("打开资源管理器失败：{e}"))?;
    Ok(())
}

pub fn open_explorer_path(raw_path: &str) -> Result<(), String> {
    if raw_path.trim().is_empty() {
        return Err("路径无效。".to_string());
    }
    let p = std::path::absolute(Path::new(raw_path)).unwrap_or_else(|_| PathBuf::from(raw_path));
    if p.is_dir() {
        Command::new("explorer.exe")
            .arg(&p)
            .spawn()
            .map_err(|e| format!("打开文件夹失败：{e}"))?;
    } else if p.is_file() {
        Command::new("explorer.exe")
            .arg("/select,")
            .arg(&p)
            .spawn()
            .map_err(|e| format!("定位文件失败：{e}"))?;
    } else {
        return Err("目标路径不存在。".to_string());
    }
    Ok(())
}

pub fn open_steam_workshop_page(workshop_id: &str) -> Result<(), String> {
    if workshop_id.is_empty() || !workshop_id.chars().all(|c| c.is_ascii_digit()) {
        return Err("当前壁纸缺少有效的创意工坊 ID。".to_string());
    }
    let steam_uri = format!("steam://url/CommunityFilePage/{workshop_id}");
    if !shell_open_url(&steam_uri) {
        let https_url = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={workshop_id}");
        if !shell_open_url(&https_url) {
            return Err("无法启动 Steam 或浏览器打开创意工坊页面。".to_string());
        }
    }
    Ok(())
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("仅支持打开 http/https 链接。".to_string());
    }
    if shell_open_url(trimmed) {
        Ok(())
    } else {
        Err("无法唤起系统默认浏览器。".to_string())
    }
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let cleaned = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = cleaned.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_semver_tuple(latest), parse_semver_tuple(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

pub fn extract_release_tag_from_location(location: &str) -> Option<(String, String)> {
    let cleaned = location.trim();
    let without_query = cleaned.split(['?', '#']).next().unwrap_or(cleaned);
    let trimmed = without_query.trim_end_matches('/');
    const MARKER: &str = "/releases/tag/";
    let idx = trimmed.find(MARKER)?;
    let tag = trimmed[idx + MARKER.len()..].trim();
    if tag.is_empty() || tag.contains('/') {
        return None;
    }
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
    let op: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let target: Vec<u16> = OsStr::new(url).encode_wide().chain(Some(0)).collect();
    let h = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (h.0 as isize) > 32
}

pub fn export_wallpapers<FProgress>(
    items: &[WallpaperItem],
    destination_root: &Path,
    format: Option<&str>,
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<(usize, String), String>
where
    FProgress: FnMut(&str),
{
    if items.is_empty() {
        return Err("请先选择要导出的壁纸。".to_string());
    }
    let normalized_fmt = format
        .map(|f| f.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|f| !f.is_empty() && f != "original");

    let export_root =
        std::path::absolute(destination_root).unwrap_or_else(|_| destination_root.to_path_buf());
    fs::create_dir_all(&export_root).map_err(|e| format!("无法创建导出目录：{e}"))?;

    let mut exported_count = 0usize;
    for wallpaper in items {
        if cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false) {
            return Err("导出任务已被新任务取消。".to_string());
        }
        ensure_wallpaper_materialized(wallpaper);
        let type_folder = export_root.join(if wallpaper.item_type == "video" {
            "视频"
        } else {
            "图片"
        });
        fs::create_dir_all(&type_folder).map_err(|e| e.to_string())?;

        let fallback_assets = vec![wallpaper.source_path.clone()];
        let assets = wallpaper
            .asset_paths
            .as_ref()
            .filter(|a| !a.is_empty())
            .unwrap_or(&fallback_assets);

        let dest_dir = if assets.len() > 1 {
            let sub = type_folder.join(format!(
                "{} [{}]",
                get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id),
                wallpaper.workshop_id
            ));
            fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
            sub
        } else {
            type_folder
        };

        for src_str in assets {
            if cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false) {
                return Err("导出任务已被新任务取消。".to_string());
            }
            let src = Path::new(src_str);
            if !src.is_file() {
                continue;
            }
            let src_ext = src
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            let target_ext = normalized_fmt.as_deref().unwrap_or(&src_ext);
            let needs_convert = normalized_fmt.is_some()
                && !target_ext.eq_ignore_ascii_case(&src_ext)
                && !(target_ext == "jpg" && src_ext == "jpeg");

            let base_name = if assets.len() == 1 {
                get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id)
            } else {
                src.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("asset")
                    .to_string()
            };
            let dest_path = get_unique_destination_path(&dest_dir, &format!("{base_name}.{target_ext}"));

            if needs_convert {
                on_progress(&format!(
                    "正在转换为 {} 并导出…",
                    target_ext.to_ascii_uppercase()
                ));
                convert_export_file(src, &dest_path, target_ext, cancel)?;
            } else {
                fs::copy(src, &dest_path).map_err(|e| format!("复制文件失败：{e}"))?;
            }
            exported_count += 1;
        }
    }

    Ok((exported_count, export_root.to_string_lossy().into_owned()))
}

fn flatten_to_rgb8(img: &image::DynamicImage) -> image::DynamicImage {
    let rgba = img.to_rgba8();
    let has_alpha = rgba.pixels().any(|p| p.0[3] < 255);
    if !has_alpha {
        return image::DynamicImage::ImageRgb8(img.to_rgb8());
    }
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, px) in rgba.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        if a == 255 {
            rgb.put_pixel(x, y, image::Rgb([r, g, b]));
        } else {
            let a16 = a as u16;
            let inv = 255 - a16;
            let rr = ((r as u16 * a16 + 255 * inv + 127) / 255) as u8;
            let gg = ((g as u16 * a16 + 255 * inv + 127) / 255) as u8;
            let bb = ((b as u16 * a16 + 255 * inv + 127) / 255) as u8;
            rgb.put_pixel(x, y, image::Rgb([rr, gg, bb]));
        }
    }
    image::DynamicImage::ImageRgb8(rgb)
}

fn convert_export_file(
    src: &Path,
    dest: &Path,
    target_fmt: &str,
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    if matches!(target_fmt, "png" | "jpg" | "jpeg" | "webp" | "bmp") {
        let img = image::ImageReader::open(src)
            .map_err(|e| format!("打开原图片失败：{e}"))?
            .with_guessed_format()
            .map_err(|e| format!("识别原图片格式失败：{e}"))?
            .decode()
            .map_err(|e| format!("解码原图片失败：{e}"))?;
        let fmt = match target_fmt {
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "webp" => ImageFormat::WebP,
            "bmp" => ImageFormat::Bmp,
            _ => ImageFormat::Png,
        };
        let out_img = if matches!(fmt, ImageFormat::Jpeg | ImageFormat::Bmp) {
            flatten_to_rgb8(&img)
        } else {
            img
        };
        out_img
            .save_with_format(dest, fmt)
            .map_err(|e| format!("保存转换图片失败：{e}"))?;
        return Ok(());
    }

    let ffmpeg = find_executable("ffmpeg.exe").ok_or_else(|| {
        format!(
            "转换为 {} 格式需要 FFmpeg，请在「设置 → 常规与目录」或工具箱顶部点击「一键下载安装」自动配置。",
            target_fmt.to_ascii_uppercase()
        )
    })?;
    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        src.to_string_lossy().into_owned(),
    ];
    match target_fmt {
        "mp4" => args.extend([
            "-c:v".into(),
            "libx264".into(),
            "-crf".into(),
            "18".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-movflags".into(),
            "+faststart".into(),
        ]),
        "webm" => args.extend([
            "-c:v".into(),
            "libvpx-vp9".into(),
            "-crf".into(),
            "28".into(),
            "-b:v".into(),
            "0".into(),
        ]),
        "gif" => args.extend(["-vf".into(), "fps=20,scale=720:-1:flags=lanczos".into()]),
        _ => {}
    }
    args.push(dest.to_string_lossy().into_owned());

    let ok = match run_output(&ffmpeg, &os_args(&args), None, Duration::from_secs(600), cancel) {
        Ok(out) => out.status.success(),
        Err(err) => {
            let _ = fs::remove_file(dest);
            return Err(err);
        }
    };
    if !ok || !dest.is_file() {
        let _ = fs::remove_file(dest);
        return Err("格式转换失败：未生成目标文件。".to_string());
    }
    Ok(())
}

pub fn export_wallpaper_audio(
    wallpaper: &WallpaperItem,
    track_index: Option<usize>,
    export_directory: &str,
) -> Result<(usize, Option<String>), String> {
    let mut tracks: Vec<String> = wallpaper
        .audio_paths
        .as_ref()
        .map(|list| {
            list.iter()
                .filter(|p| Path::new(p).is_file())
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if tracks.is_empty()
        && wallpaper.item_type == "video"
        && Path::new(&wallpaper.source_path).is_file()
    {
        tracks.push(wallpaper.source_path.clone());
    }
    if tracks.is_empty() {
        return Err("当前壁纸包内未检测到可导出的音频文件。".to_string());
    }

    let selected: Vec<String> = match track_index {
        Some(idx) if idx < tracks.len() => vec![tracks[idx].clone()],
        _ => tracks,
    };

    let audio_dir = std::path::absolute(Path::new(export_directory))
        .unwrap_or_else(|_| PathBuf::from(export_directory))
        .join("音频");
    fs::create_dir_all(&audio_dir).map_err(|e| format!("无法创建音频目录：{e}"))?;

    let safe_title = get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id);
    let mut last_name = None;
    let mut exported = 0usize;

    for track_path in &selected {
        let src = Path::new(track_path);
        if detect_media_type(src) == Some("video") {
            let ffmpeg = find_executable("ffmpeg.exe")
                .ok_or_else(|| "未找到 ffmpeg，无法从视频提取音频。".to_string())?;
            let mp3_dest = get_unique_destination_path(&audio_dir, &format!("{safe_title} - BGM.mp3"));
            let mp3_args = os_args([
                "-y",
                "-i",
                &src.to_string_lossy(),
                "-vn",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                &mp3_dest.to_string_lossy(),
            ]);
            let mp3_ok = run_output(&ffmpeg, &mp3_args, None, Duration::from_secs(180), None)
                .map(|o| o.status.success())
                .unwrap_or(false)
                && mp3_dest.is_file()
                && fs::metadata(&mp3_dest).map(|m| m.len() > 256).unwrap_or(false);

            let final_dest = if mp3_ok {
                mp3_dest
            } else {
                let _ = fs::remove_file(&mp3_dest);
                let m4a_dest =
                    get_unique_destination_path(&audio_dir, &format!("{safe_title} - BGM.m4a"));
                let m4a_args = os_args([
                    "-y",
                    "-i",
                    &src.to_string_lossy(),
                    "-vn",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                    "-movflags",
                    "+faststart",
                    &m4a_dest.to_string_lossy(),
                ]);
                let m4a_ok = run_output(&ffmpeg, &m4a_args, None, Duration::from_secs(180), None)
                    .map(|o| o.status.success())
                    .unwrap_or(false)
                    && m4a_dest.is_file()
                    && fs::metadata(&m4a_dest).map(|m| m.len() > 256).unwrap_or(false);
                if !m4a_ok {
                    let _ = fs::remove_file(&m4a_dest);
                    return Err("该视频不包含可提取的背景音乐音轨。".to_string());
                }
                m4a_dest
            };

            last_name = final_dest
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToString::to_string);
            exported += 1;
            continue;
        }

        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let clean_track = get_safe_file_name(&clean_track_title(track_path), "bgm");
        let base_name = if selected.len() == 1 && clean_track.eq_ignore_ascii_case(&safe_title) {
            safe_title.clone()
        } else {
            format!("{safe_title} - {clean_track}")
        };
        let dest = get_unique_destination_path(&audio_dir, &format!("{base_name}{ext}"));
        fs::copy(src, &dest).map_err(|e| format!("导出音频失败：{e}"))?;
        last_name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string);
        exported += 1;
    }

    Ok((exported, last_name))
}

pub(crate) const OFFLINE_VAULT_DIR_NAME: &str = "离线永久保险箱";

pub fn is_offline_vault_root(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == OFFLINE_VAULT_DIR_NAME || n.eq_ignore_ascii_case("OfflineVault"))
}

pub fn is_dir_inside_offline_vault(project_dir: &Path) -> bool {
    project_dir.parent().is_some_and(is_offline_vault_root)
}

pub fn is_dir_inside_we_local_projects(project_dir: &Path) -> bool {
    let Some(parent) = project_dir.parent() else {
        return false;
    };
    let Some(name) = parent.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    (name.eq_ignore_ascii_case("myprojects") || name.eq_ignore_ascii_case("backup"))
        && parent
            .parent()
            .and_then(|gp| gp.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("projects"))
}

fn looks_like_we_scan_path(candidate: &Path) -> bool {
    let norm = crate::models::canonical_path_key(&candidate.to_string_lossy());
    norm.contains(r"\wallpaper_engine\projects")
        || norm.contains(r"\projects\myprojects")
        || norm.contains(r"\projects\defaultprojects")
        || norm.contains(r"\projects\backup")
        || norm.contains(r"\workshop\content\431960")
}

/// Resolves the isolated offline vault directory strictly outside Wallpaper Engine's auto-scan paths
/// so archived backups never show up as duplicates inside Wallpaper Engine.
pub fn resolve_vault_directory(export_directory: &str, we_install_dir: Option<&Path>) -> PathBuf {
    let base_raw = if export_directory.trim().is_empty() {
        crate::models::default_export_directory()
    } else {
        export_directory.trim().to_string()
    };
    let candidate = std::path::absolute(Path::new(&base_raw))
        .unwrap_or_else(|_| PathBuf::from(&base_raw))
        .join(OFFLINE_VAULT_DIR_NAME);
    let inside_we_projects = we_install_dir.is_some_and(|we| {
        let c_key = crate::models::canonical_path_key(&candidate.to_string_lossy());
        let p_key = crate::models::canonical_path_key(&we.join("projects").to_string_lossy());
        !p_key.is_empty() && (c_key == p_key || c_key.starts_with(&format!("{p_key}\\")))
    });
    if inside_we_projects || looks_like_we_scan_path(&candidate) {
        return crate::settings::local_app_data_root().join("OfflineVault");
    }
    candidate
}

pub fn collect_offline_and_local_project_roots(
    export_directory: &str,
    hint_workshop_dir: Option<&str>,
) -> Vec<String> {
    let we_install = try_find_install_directory(hint_workshop_dir);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_if_dir = |p: PathBuf| {
        if p.is_dir() {
            let clean = crate::models::clean_path_str(&p);
            let key = crate::models::canonical_path_key(&clean);
            if !key.is_empty() && seen.insert(key) {
                out.push(clean);
            }
        }
    };
    push_if_dir(resolve_vault_directory(export_directory, we_install.as_deref()));
    push_if_dir(crate::settings::local_app_data_root().join("OfflineVault"));
    if let Some(we) = we_install {
        push_if_dir(we.join("projects").join("myprojects"));
        push_if_dir(we.join("projects").join("backup"));
    }
    out
}

fn dir_has_completed_vault_payload(dir: &Path) -> bool {
    if dir.join("project.json").is_file() {
        return true;
    }
    fs::read_dir(dir).ok().is_some_and(|rd| {
        rd.flatten().any(|f| {
            let Some(fname) = f.file_name().to_str().map(ToString::to_string) else {
                return false;
            };
            !fname.starts_with('.')
                && !fname.ends_with(".part")
                && f.metadata().map(|m| m.is_file() && m.len() > 0).unwrap_or(false)
        })
    })
}

pub fn collect_archived_workshop_ids(
    hint_workshop_dir: Option<&str>,
    export_directory: &str,
) -> HashSet<String> {
    let mut ids = HashSet::new();
    let we_dir = try_find_install_directory(hint_workshop_dir);
    if let Some(ref we) = we_dir {
        let my_projects = we.join("projects").join("myprojects");
        if let Ok(entries) = fs::read_dir(&my_projects) {
            for e in entries.flatten() {
                if !e.path().is_dir() {
                    continue;
                }
                if let Some(name) = e.file_name().to_str()
                    && !name.starts_with('.')
                    && !name.contains(".partial_")
                    && dir_has_completed_vault_payload(&e.path())
                    && let Some(rest) = name.strip_prefix("WallPull_")
                    && let Some((ws_id, _)) = rest.split_once('_')
                    && !ws_id.is_empty()
                    && ws_id.bytes().all(|b| b.is_ascii_digit())
                {
                    ids.insert(ws_id.to_string());
                }
            }
        }
    }

    let primary_vault = resolve_vault_directory(export_directory, we_dir.as_deref());
    let fallback_vault = crate::settings::local_app_data_root().join("OfflineVault");
    for vault_dir in [primary_vault, fallback_vault] {
        if let Ok(entries) = fs::read_dir(&vault_dir) {
            for e in entries.flatten() {
                if !e.path().is_dir() {
                    continue;
                }
                if let Some(name) = e.file_name().to_str()
                    && !name.starts_with('.')
                    && !name.contains(".partial_")
                    && dir_has_completed_vault_payload(&e.path())
                {
                    if let Some(start) = name.rfind('[')
                        && let Some(rel_end) = name[start + 1..].find(']')
                    {
                        let ws_id = name[start + 1..start + 1 + rel_end].trim();
                        if ws_id.len() >= 6 && ws_id.bytes().all(|b| b.is_ascii_digit()) {
                            ids.insert(ws_id.to_string());
                        }
                    } else if name.len() >= 6 && name.bytes().all(|b| b.is_ascii_digit()) {
                        ids.insert(name.to_string());
                    }
                }
            }
        }
    }
    ids
}

pub fn is_archived_offline(item: &WallpaperItem, export_directory: &str) -> bool {
    is_dir_inside_offline_vault(Path::new(&item.workshop_directory))
        || collect_archived_workshop_ids(Some(&item.workshop_directory), export_directory)
            .contains(&item.workshop_id)
}

pub fn resolve_archive_directory(
    settings: &AppSettings,
    detected_roots: &[String],
    items: &[WallpaperItem],
) -> PathBuf {
    let hint = settings
        .workshop_root
        .as_deref()
        .or_else(|| detected_roots.first().map(String::as_str))
        .or_else(|| items.first().map(|w| w.workshop_directory.as_str()));
    let we_install = try_find_install_directory(hint);
    resolve_vault_directory(&settings.export_directory, we_install.as_deref())
}

pub fn archive_wallpapers_offline<FProgress>(
    items: &[WallpaperItem],
    export_directory: &str,
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<(Vec<String>, String, bool), String>
where
    FProgress: FnMut(ToolboxProgressPayload),
{
    if items.is_empty() {
        return Err("请先选择或收藏至少一张要加入离线保险箱的壁纸。".to_string());
    }
    let hint = items.first().map(|w| w.workshop_directory.as_str());
    let we_install = try_find_install_directory(hint);
    let archive_base = resolve_vault_directory(export_directory, we_install.as_deref());
    fs::create_dir_all(&archive_base).map_err(|e| e.to_string())?;
    let into_we = false;

    let mut archived_ids = Vec::new();
    let total = items.len();
    for (idx, item) in items.iter().enumerate() {
        if cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false) {
            return Err(CANCELLED_ERR.to_string());
        }
        let src_dir = Path::new(&item.workshop_directory);
        if item.workshop_directory.trim().is_empty() || !src_dir.is_dir() {
            continue;
        }
        let overall = ((idx as f64 / total.max(1) as f64) * 100.0).clamp(0.0, 99.5);
        on_progress(ToolboxProgressPayload {
            task_kind: "archive".to_string(),
            message: format!("正在离线典藏 ({}/{total}): {}", idx + 1, item.title),
            current_index: idx + 1,
            total_count: total,
            file_percent: None,
            overall_percent: Some(overall),
            saved_bytes: None,
            eta_seconds: None,
            cancellable: true,
        });
        let safe_title = get_safe_file_name(&item.title, &item.workshop_id);
        let folder_name = if into_we {
            format!("WallPull_{}_{}", item.workshop_id, safe_title)
        } else {
            format!("{safe_title} [{}]", item.workshop_id)
        };
        let dest_dir = archive_base.join(&folder_name);
        if !dest_dir.exists() {
            let partial_dir = archive_base.join(format!(".{folder_name}.partial_{}", std::process::id()));
            if partial_dir.exists() {
                let _ = fs::remove_dir_all(&partial_dir);
            }
            if let Err(e) = copy_dir_recursive(src_dir, &partial_dir) {
                let _ = fs::remove_dir_all(&partial_dir);
                return Err(e);
            }
            let src_pj = src_dir.join("project.json");
            let dst_pj = partial_dir.join("project.json");
            if src_pj.is_file()
                && let Err(e) = rewrite_as_offline_project_json(&src_pj, &dst_pj, Some("[离线典藏] ")) {
                    let _ = fs::remove_dir_all(&partial_dir);
                    return Err(e);
                }
            if let Err(e) = fs::rename(&partial_dir, &dest_dir) {
                let _ = fs::remove_dir_all(&partial_dir);
                return Err(format!("写入离线典藏目录失败：{e}"));
            }
        }
        archived_ids.push(item.id.clone());
    }

    if archived_ids.is_empty() {
        return Err("所选壁纸缺少有效的工坊原始目录，无法离线归档。".to_string());
    }
    Ok((
        archived_ids,
        archive_base.to_string_lossy().into_owned(),
        into_we,
    ))
}

pub fn recycle_workshop_wallpapers(
    targets: &[WallpaperItem],
    allowed_roots: &[String],
    export_directory: &str,
    also_delete_vault: bool,
) -> Result<(HashSet<String>, usize, usize, i64), String> {
    if targets.is_empty() {
        return Err("找不到可清理的创意工坊壁纸文件夹。".to_string());
    }

    let mut seen_dirs = HashSet::new();
    let mut validated: Vec<(PathBuf, String, i64)> = Vec::new();
    let mut rejected_invalid = 0usize;
    for item in targets {
        if item.workshop_directory.trim().is_empty() {
            continue;
        }
        let abs = std::path::absolute(Path::new(&item.workshop_directory))
            .unwrap_or_else(|_| PathBuf::from(&item.workshop_directory));
        let key = abs
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        if !abs.is_dir() || !seen_dirs.insert(key) {
            continue;
        }
        if !is_direct_child_of_allowed_root(&abs, allowed_roots) {
            rejected_invalid += 1;
            continue;
        }
        let size = if item.folder_size > 0 {
            item.folder_size
        } else {
            item.file_size
        };
        validated.push((abs, item.workshop_id.clone(), size));
    }

    if validated.is_empty() {
        if rejected_invalid > 0 {
            return Err("拒绝删除非创意工坊根目录下的路径。".to_string());
        }
        return Err("找不到可清理的创意工坊壁纸文件夹。".to_string());
    }

    let we_install = try_find_install_directory(
        validated[0].0.to_str(),
    );
    let mut deleted_dirs = HashSet::new();
    let mut deleted_ws_ids = HashSet::new();
    let mut freed_bytes = 0i64;
    let mut attempted_close_we = false;

    for (dir, ws_id, size) in &validated {
        let key = dir
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        if try_send_to_recycle_bin(dir) {
            deleted_dirs.insert(key);
            if !ws_id.is_empty() {
                deleted_ws_ids.insert(ws_id.clone());
            }
            freed_bytes += *size;
            continue;
        }

        if !attempted_close_we && is_wallpaper_engine_running() {
            attempted_close_we = true;
            send_control_command("closeWallpaper", &[]);
            std::thread::sleep(std::time::Duration::from_millis(350));
            if try_send_to_recycle_bin(dir) {
                deleted_dirs.insert(key);
                if !ws_id.is_empty() {
                    deleted_ws_ids.insert(ws_id.clone());
                }
                freed_bytes += *size;
            }
        }
    }

    if deleted_dirs.is_empty() {
        return Err("未能将所选壁纸移入回收站，请确认文件未被 Wallpaper Engine 或其他程序占用后重试。".to_string());
    }

    cleanup_deleted_artifacts(
        &deleted_ws_ids,
        we_install.as_deref(),
        export_directory,
        also_delete_vault,
    );

    let total_targets = validated.len() + rejected_invalid;
    let recycled_count = deleted_dirs.len();
    Ok((deleted_dirs, recycled_count, total_targets, freed_bytes))
}

fn cleanup_deleted_artifacts(
    deleted_ws_ids: &HashSet<String>,
    we_install: Option<&Path>,
    export_directory: &str,
    also_delete_vault: bool,
) {
    if deleted_ws_ids.is_empty() {
        return;
    }
    if also_delete_vault {
        if let Some(we_dir) = we_install {
            let my_proj = we_dir.join("projects").join("myprojects");
            if let Ok(entries) = fs::read_dir(&my_proj) {
                for e in entries.flatten() {
                    let p = e.path();
                    if let Some(name) = p.file_name().and_then(|n| n.to_str())
                        && deleted_ws_ids
                            .iter()
                            .any(|id| name.starts_with(&format!("WallPull_{id}_")))
                        {
                            let _ = try_send_to_recycle_bin(&p);
                        }
                }
            }
        }

        let vault_dir = Path::new(export_directory).join("离线永久保险箱");
        if let Ok(entries) = fs::read_dir(&vault_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str())
                    && deleted_ws_ids
                        .iter()
                        .any(|id| name.contains(&format!("[{id}]")))
                    {
                        let _ = try_send_to_recycle_bin(&p);
                    }
            }
        }
    }

    let cache = cache_root();
    let scenes = cache.join("scenes");
    for id in deleted_ws_ids {
        purge_deleted_scene_state(id);
        let s_dir = scenes.join(id);
        if s_dir.is_dir() {
            let _ = fs::remove_dir_all(s_dir);
        }
    }
    for sub in ["video-previews", "video-clips"] {
        let sub_dir = cache.join(sub);
        if let Ok(entries) = fs::read_dir(&sub_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str())
                    && deleted_ws_ids
                        .iter()
                        .any(|id| name.starts_with(&format!("{id}-")))
                    {
                        let _ = fs::remove_file(p);
                    }
            }
        }
    }
}

fn is_direct_child_of_allowed_root(full_dir: &Path, allowed_roots: &[String]) -> bool {
    let Some(parent) = full_dir.parent() else {
        return false;
    };
    let parent_key = parent
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();

    for root in allowed_roots {
        let norm = std::path::absolute(Path::new(root))
            .unwrap_or_else(|_| PathBuf::from(root))
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        if norm == parent_key {
            return true;
        }
        if let Ok(canon) = fs::canonicalize(root) {
            let canon_key = canon
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .trim_end_matches(['\\', '/'])
                .to_ascii_lowercase();
            if canon_key == parent_key {
                return true;
            }
        }
    }
    false
}

pub fn try_send_to_recycle_bin(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut from_wide: Vec<u16> = abs.as_os_str().encode_wide().collect();
    from_wide.push(0);
    from_wide.push(0);

    let mut op = SHFILEOPSTRUCTW {
        hwnd: Default::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from_wide.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        fAnyOperationsAborted: false.into(),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    let res = unsafe { SHFileOperationW(&mut op) };
    res == 0 && !op.fAnyOperationsAborted.as_bool()
}

pub fn recycle_zombie_directories(
    dirs: &[String],
    export_directory: &str,
) -> Result<(usize, i64, HashSet<String>), String> {
    let mut recycled = 0usize;
    let mut freed_bytes = 0i64;
    let mut recycled_keys = HashSet::new();
    let mut seen = HashSet::new();
    let archived_ids =
        collect_archived_workshop_ids(dirs.first().map(String::as_str), export_directory);
    for raw in dirs {
        let p = PathBuf::from(raw);
        if !p.is_dir() {
            continue;
        }
        // Safety guard: only allow recycling numeric folders directly inside a `431960` Steam workshop directory.
        let is_numeric_name = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let parent_is_431960 =
            p.parent().and_then(|par| par.file_name()).and_then(|n| n.to_str()) == Some("431960");
        if !is_numeric_name || !parent_is_431960 {
            continue;
        }
        let key = canonical_path_key(&p.to_string_lossy());
        if key.is_empty() || !seen.insert(key.clone()) {
            continue;
        }
        let bytes = calculate_directory_bytes(&p) as i64;
        if try_send_to_recycle_bin(&p) {
            recycled += 1;
            freed_bytes += bytes;
            recycled_keys.insert(key);
            if let Some(ws_id) = p.file_name().and_then(|n| n.to_str())
                && !archived_ids.contains(ws_id)
            {
                let digits: String = ws_id.chars().filter(char::is_ascii_digit).collect();
                if !digits.is_empty() {
                    let _ = fs::remove_dir_all(cache_root().join("scenes").join(&digits));
                }
            }
        }
    }
    if recycled == 0 {
        return Err("未能将选中的残留目录移入回收站，请检查目录是否被占用。".to_string());
    }
    Ok((recycled, freed_bytes, recycled_keys))
}

static LOCAL_IMPORT_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn pick_local_wallpaper_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(
            "壁纸图片与视频",
            &[
                "png", "jpg", "jpeg", "webp", "bmp", "gif", "avif", "mp4", "webm", "mkv", "mov",
                "avi", "m4v",
            ],
        )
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
        if !p.is_dir() {
            continue;
        }
        let Ok(bytes) = fs::read(p.join("project.json")) else {
            continue;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if val
            .get("wallpullSha256")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(sha_hex))
        {
            let title = val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("本机壁纸")
                .to_string();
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
        if n == 0 {
            break;
        }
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
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "avif" | "mp4" | "webm" | "mkv" | "mov"
            | "avi" | "m4v"
    ) {
        return Err(format!(
            "暂不支持将 .{ext} 导入壁纸库，请选择图片或视频文件。"
        ));
    }
    let clean_name = get_safe_file_name(file_name, &format!("wallpaper.{ext}"));
    let title = Path::new(&clean_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("本机壁纸")
        .to_string();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let seq = LOCAL_IMPORT_SEQ.fetch_add(1, Ordering::Relaxed) % 1000;
    let folder_id = format!("99{:013}{:03}", now_ms % 10_000_000_000_000, seq);
    let project_dir = managed_root.join(folder_id);
    let res: Result<(), String> = (|| {
        fs::create_dir_all(&project_dir).map_err(|e| format!("创建导入目录失败：{e}"))?;
        let final_path = get_unique_destination_path(&project_dir, &clean_name);
        write_payload(&final_path)?;
        let stored_rel = final_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&clean_name);
        let media_type = if detect_media_type(&final_path) == Some("video") {
            "video"
        } else {
            "image"
        };
        let pj = serde_json::to_vec_pretty(&serde_json::json!({
            "title": title,
            "file": stored_rel,
            "type": media_type,
            "contentrating": "Everyone",
            "wallpullSource": "本机导入",
            "wallpullSha256": sha_hex,
        }))
        .map_err(|e| e.to_string())?;
        fs::write(project_dir.join("project.json"), pj)
            .map_err(|e| format!("写入壁纸元数据失败：{e}"))
    })();
    if let Err(err) = res {
        let _ = fs::remove_dir_all(&project_dir);
        return Err(err);
    }
    Ok((project_dir, title))
}

pub fn import_local_wallpaper_file(src_path: &Path) -> Result<(PathBuf, String), String> {
    let name = src_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wallpaper.png");
    let sha_hex = stream_file_sha256(src_path)?;
    persist_local_wallpaper_in_root(&imported_wallpapers_root(), name, &sha_hex, |dest| {
        fs::copy(src_path, dest)
            .map(|_| ())
            .map_err(|e| format!("拷贝壁纸文件失败：{e}"))
    })
}

pub fn import_local_wallpaper_bytes(
    file_name: &str,
    bytes: &[u8],
) -> Result<(PathBuf, String), String> {
    if bytes.is_empty() {
        return Err("拖入的文件内容为空。".to_string());
    }
    let sha_hex = hex::encode(Sha256::digest(bytes));
    persist_local_wallpaper_in_root(&imported_wallpapers_root(), file_name, &sha_hex, |dest| {
        fs::write(dest, bytes).map_err(|e| format!("写入壁纸文件失败：{e}"))
    })
}

#[allow(dead_code)]
pub fn import_local_scene_directory(
    stage_dir: &Path,
    display_title: &str,
) -> Result<(PathBuf, String), String> {
    let pkg_path = stage_dir.join("scene.pkg");
    let pj_src = stage_dir.join("project.json");
    if !pkg_path.is_file() || !pj_src.is_file() {
        return Err("超分后的 2D 场景目录缺少 scene.pkg 或 project.json。".to_string());
    }
    let managed_root = imported_wallpapers_root();
    fs::create_dir_all(&managed_root).map_err(|e| format!("无法创建本机导入目录：{e}"))?;
    let sha_hex = stream_file_sha256(&pkg_path)?;
    if let Some(existing) = find_imported_by_sha(&managed_root, &sha_hex) {
        return Ok(existing);
    }
    let clean_title = display_title.trim();
    let final_title = if clean_title.is_empty() {
        "2D 动态壁纸 (AI超分)".to_string()
    } else if clean_title.contains("AI超分") || clean_title.contains("2D超分") {
        clean_title.to_string()
    } else {
        format!("{clean_title} (2D超分)")
    };
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let seq = LOCAL_IMPORT_SEQ.fetch_add(1, Ordering::Relaxed) % 1000;
    let folder_id = format!("99{:013}{:03}", now_ms % 10_000_000_000_000, seq);
    let project_dir = managed_root.join(folder_id);
    let res: Result<(), String> = (|| {
        copy_dir_recursive(stage_dir, &project_dir)?;
        let mut pj: serde_json::Value = fs::read(project_dir.join("project.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| serde_json::json!({ "file": "scene.json", "type": "scene" }));
        if let Some(obj) = pj.as_object_mut() {
            obj.remove("workshopid");
            obj.remove("steamworkshopid");
            obj.insert("title".into(), serde_json::Value::String(final_title.clone()));
            obj.insert("type".into(), serde_json::Value::String("scene".into()));
            obj.entry("file")
                .or_insert_with(|| serde_json::Value::String("scene.json".into()));
            obj.insert("wallpullSource".into(), serde_json::Value::String("本机导入".into()));
            obj.insert("wallpullSha256".into(), serde_json::Value::String(sha_hex.clone()));
        }
        let pj_bytes = serde_json::to_vec_pretty(&pj).map_err(|e| e.to_string())?;
        fs::write(project_dir.join("project.json"), pj_bytes)
            .map_err(|e| format!("写入 2D 场景元数据失败：{e}"))
    })();
    if let Err(err) = res {
        let _ = fs::remove_dir_all(&project_dir);
        return Err(err);
    }
    Ok((project_dir, final_title))
}

#[allow(dead_code)]
pub fn export_scene_directory_to(
    stage_dir: &Path,
    dest_parent: &Path,
    folder_name: &str,
) -> Result<PathBuf, String> {
    let safe_name = get_safe_file_name(folder_name, "scene-upscaled");
    let mut target = dest_parent.join(&safe_name);
    let mut suffix = 2u32;
    while target.exists() {
        target = dest_parent.join(format!("{safe_name} ({suffix})"));
        suffix += 1;
    }
    copy_dir_recursive(stage_dir, &target)?;
    Ok(target)
}

#[allow(dead_code)]
pub(crate) fn copy_scene_aux_files(src_dir: &Path, dst_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dst_dir).map_err(|e| format!("创建场景暂存目录失败：{e}"))?;
    let rd = fs::read_dir(src_dir).map_err(|e| format!("读取源场景目录失败：{e}"))?;
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_metadata_reparse(&meta) {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "scene.pkg" | "project.json")
            || lower.starts_with("preview.")
            || lower.starts_with('.')
        {
            continue;
        }
        let dst = dst_dir.join(name);
        if meta.is_dir() {
            copy_dir_recursive(&p, &dst)?;
        } else if meta.is_file() {
            fs::copy(&p, &dst).map_err(|e| format!("复制场景附属资源失败 ({name})：{e}"))?;
        }
    }
    Ok(())
}

pub fn resolve_primary_workshop_root(
    settings: &AppSettings,
    detected_roots: &[String],
) -> Option<String> {
    let configured = resolve_configured_workshop_roots(settings.workshop_root.as_deref());
    configured
        .into_iter()
        .next()
        .or_else(|| detected_roots.first().cloned())
}

pub fn get_migration_status(
    settings: &AppSettings,
    detected_roots: &[String],
    wallpapers: &[WallpaperItem],
) -> MigrationStatus {
    let primary = resolve_primary_workshop_root(settings, detected_roots);
    let Some(root_str) = primary.as_deref() else {
        return MigrationStatus {
            workshop_root: None,
            is_junction: false,
            link_target: None,
            total_bytes: 0,
        };
    };

    let p = Path::new(root_str);
    if !p.is_dir() {
        return MigrationStatus {
            workshop_root: Some(root_str.to_string()),
            is_junction: false,
            link_target: None,
            total_bytes: 0,
        };
    }

    let is_junction = fs::symlink_metadata(p)
        .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
        .unwrap_or(false);
    let link_target = if is_junction {
        fs::canonicalize(p)
            .ok()
            .map(|c| c.to_string_lossy().trim_start_matches(r"\\?\").to_string())
    } else {
        None
    };

    let mut total_bytes = 0i64;
    let mut seen_ws = HashSet::new();
    for w in wallpapers {
        if seen_ws.insert(w.workshop_id.as_str()) {
            total_bytes += if w.folder_size > 0 { w.folder_size } else { w.file_size };
        }
    }

    MigrationStatus {
        workshop_root: Some(root_str.to_string()),
        is_junction,
        link_target,
        total_bytes,
    }
}

pub fn migrate_workshop_with_junction<FProgress>(
    primary_root: &str,
    picked_dest_base: &Path,
    mut on_progress: FProgress,
) -> Result<(String, u64, bool, Option<String>), String>
where
    FProgress: FnMut(&str),
{
    let src = std::path::absolute(Path::new(primary_root))
        .unwrap_or_else(|_| PathBuf::from(primary_root));
    if !src.is_dir() {
        return Err("未检测到可迁移的 Steam 创意工坊 431960 目录。".to_string());
    }
    let is_junc = fs::symlink_metadata(&src)
        .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
        .unwrap_or(false);
    if is_junc {
        return Err("当前工坊目录已经是跨盘联接，无需重复迁移。".to_string());
    }

    let dst_base = std::path::absolute(picked_dest_base)
        .unwrap_or_else(|_| picked_dest_base.to_path_buf());
    let src_lower = src.to_string_lossy().trim_end_matches('\\').to_ascii_lowercase();
    let dst_lower = dst_base.to_string_lossy().trim_end_matches('\\').to_ascii_lowercase();
    if src_lower == dst_lower || dst_lower.starts_with(&format!("{src_lower}\\")) {
        return Err("目标文件夹不能位于原 431960 目录内部。".to_string());
    }

    let root_anc = dst_base
        .ancestors()
        .last()
        .ok_or_else(|| "无法识别目标磁盘驱动器。".to_string())?;
    let mut root_str = root_anc.to_string_lossy().into_owned();
    if !root_str.ends_with('\\') {
        root_str.push('\\');
    }
    let drive_wide: Vec<u16> = OsStr::new(&root_str).encode_wide().chain(Some(0)).collect();
    let mut fs_name_buf = [0u16; 32];
    unsafe {
        GetVolumeInformationW(
            PCWSTR(drive_wide.as_ptr()),
            None,
            None,
            None,
            None,
            Some(&mut fs_name_buf),
        )
        .map_err(|e| format!("读取目标磁盘分区信息失败：{e}"))?;
    }
    let end = fs_name_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(fs_name_buf.len());
    let fs_name = String::from_utf16_lossy(&fs_name_buf[..end]);
    if !fs_name.eq_ignore_ascii_case("NTFS") {
        return Err(format!("目标磁盘为 {fs_name} 格式，NTFS 目录联接需要 NTFS 分区。"));
    }

    let mut avail = 0u64;
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(drive_wide.as_ptr()), Some(&mut avail), None, None)
            .map_err(|e| format!("检查目标磁盘可用空间失败：{e}"))?;
    }
    let needed = calculate_directory_bytes(&src);
    if avail < needed.saturating_add(512 * 1024 * 1024) {
        return Err(format!(
            "目标磁盘可用空间不足（需要至少 {}）。",
            format_byte_size(needed as i64)
        ));
    }

    let target_ws_dir = dst_base.join("WallpaperEngine_431960");
    if target_ws_dir.exists()
        && fs::read_dir(&target_ws_dir)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        return Err(format!(
            "目标目录 {} 已存在且非空，请换一个空文件夹。",
            target_ws_dir.display()
        ));
    }

    on_progress(&format!("正在复制工坊文件到 {}…", target_ws_dir.display()));
    let (copied_files, copied_bytes) = match copy_dir_recursive_strict(&src, &target_ws_dir) {
        Ok(counts) => counts,
        Err(e) => {
            let _ = fs::remove_dir_all(&target_ws_dir);
            return Err(e);
        }
    };
    if copied_bytes < needed || (needed > 0 && copied_files == 0) {
        let _ = fs::remove_dir_all(&target_ws_dir);
        return Err(format!(
            "复制校验未通过（期望至少 {needed} 字节，实际仅复制 {copied_bytes} 字节），已中止迁移并保护原目录。"
        ));
    }

    let clean_src = strip_verbatim_prefix(&src.to_string_lossy());
    let backup_orig = PathBuf::from(format!(
        "{}.wallpull_bak_{}",
        clean_src.trim_end_matches(['\\', '/']),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    if let Err(e) = fs::rename(&src, &backup_orig) {
        let _ = fs::remove_dir_all(&target_ws_dir);
        return Err(format!(
            "原目录被 Steam 或 Wallpaper Engine 占用，请先完全退出 Steam 与 Wallpaper Engine 后再执行搬家：{e}"
        ));
    }

    if let Err(err) = create_ntfs_junction(&src, &target_ws_dir) {
        let _ = fs::remove_dir(&src);
        if !src.exists() && backup_orig.exists() {
            let _ = fs::rename(&backup_orig, &src);
        }
        let _ = fs::remove_dir_all(&target_ws_dir);
        return Err(err);
    }

    let recycled_backup = try_send_to_recycle_bin(&backup_orig);
    let kept_backup_path = if recycled_backup {
        None
    } else {
        Some(backup_orig.to_string_lossy().into_owned())
    };
    Ok((
        target_ws_dir.to_string_lossy().into_owned(),
        copied_bytes,
        recycled_backup,
        kept_backup_path,
    ))
}

pub fn create_ntfs_junction(junction_path: &Path, target_dir: &Path) -> Result<(), String> {
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    let abs_target = std::path::absolute(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    let clean_target = strip_verbatim_prefix(&abs_target.to_string_lossy());
    let print_target = if clean_target.len() > 3 {
        clean_target.trim_end_matches(['\\', '/']).to_string()
    } else {
        clean_target
    };
    let substitute_target = format!(r"\??\{print_target}");

    let sub_units: Vec<u16> = OsStr::new(&substitute_target).encode_wide().collect();
    let print_units: Vec<u16> = OsStr::new(&print_target).encode_wide().collect();
    let sub_len_bytes = sub_units
        .len()
        .checked_mul(2)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| "目标路径过长，无法创建目录联接。".to_string())?;
    let print_len_bytes = print_units
        .len()
        .checked_mul(2)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| "目标路径过长，无法创建目录联接。".to_string())?;
    let print_offset_bytes = sub_len_bytes
        .checked_add(2)
        .ok_or_else(|| "目标路径过长。".to_string())?;
    let path_buf_bytes = (sub_units.len() + 1 + print_units.len() + 1) * 2;
    let reparse_data_length = u16::try_from(8 + path_buf_bytes)
        .map_err(|_| "目录联接重解析缓冲区超限。".to_string())?;

    let mut buffer = Vec::with_capacity(8 + reparse_data_length as usize);
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend_from_slice(&reparse_data_length.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&sub_len_bytes.to_le_bytes());
    buffer.extend_from_slice(&print_offset_bytes.to_le_bytes());
    buffer.extend_from_slice(&print_len_bytes.to_le_bytes());
    for u in &sub_units {
        buffer.extend_from_slice(&u.to_le_bytes());
    }
    buffer.extend_from_slice(&0u16.to_le_bytes());
    for u in &print_units {
        buffer.extend_from_slice(&u.to_le_bytes());
    }
    buffer.extend_from_slice(&0u16.to_le_bytes());

    fs::create_dir(junction_path).map_err(|e| format!("创建目录联接挂载点失败：{e}"))?;

    let junction_wide: Vec<u16> = junction_path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let handle = match unsafe {
        CreateFileW(
            PCWSTR(junction_wide.as_ptr()),
            FILE_GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            let _ = fs::remove_dir(junction_path);
            return Err(format!("打开目录联接句柄失败：{e}"));
        }
    };

    let mut bytes_returned = 0u32;
    let io_res = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_SET_REPARSE_POINT,
            Some(buffer.as_ptr() as *const _),
            buffer.len() as u32,
            None,
            0,
            Some(&mut bytes_returned),
            None,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    if let Err(e) = io_res {
        let _ = fs::remove_dir(junction_path);
        return Err(format!("创建 NTFS 目录联接失败：{e}"));
    }
    Ok(())
}

pub fn slim_workshop_videos<FProgress>(
    targets: &[WallpaperItem],
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<(usize, i64), String>
where
    FProgress: FnMut(ToolboxProgressPayload),
{
    if targets.is_empty() {
        return Err("当前没有找到需要瘦身压制的大体积 MP4 视频壁纸。".to_string());
    }
    let ffmpeg = find_executable("ffmpeg.exe")
        .ok_or_else(|| "未检测到 FFmpeg，请在「设置 → 常规与目录」或工具箱顶部点击「一键下载安装」自动配置。".to_string())?;
    let ffprobe = find_executable("ffprobe.exe");

    let mut slimmed = 0usize;
    let mut saved = 0i64;
    let total = targets.len();

    for (i, item) in targets.iter().enumerate() {
        if cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false) {
            return Err(CANCELLED_ERR.to_string());
        }
        let src = Path::new(&item.source_path);
        if !src.is_file() {
            continue;
        }
        let old_bytes = fs::metadata(src).map(|m| m.len() as i64).unwrap_or(0);
        let duration_secs = probe_or_fallback(src, ffprobe.as_deref())
            .duration_seconds
            .filter(|d| *d > 0.05);
        let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let parent = src.parent().unwrap_or(Path::new("."));
        let tmp = parent.join(format!(".{stem}.h265_tmp_{}_{}.mp4", std::process::id(), seq));

        let base_overall = ((i as f64 / total as f64) * 100.0).clamp(0.0, 99.5);
        on_progress(ToolboxProgressPayload {
            task_kind: "slim-videos".to_string(),
            message: format!("正在压制 ({}/{})：{}", i + 1, total, item.title),
            current_index: i + 1,
            total_count: total,
            file_percent: duration_secs.map(|_| 0.0),
            overall_percent: Some(base_overall),
            saved_bytes: (saved > 0).then_some(saved),
            eta_seconds: None,
            cancellable: true,
        });
        let mut args = os_args(["-y", "-i"]);
        args.push(src.as_os_str().to_os_string());
        args.extend(os_args([
            "-c:v",
            "libx265",
            "-crf",
            "23",
            "-preset",
            "medium",
            "-tag:v",
            "hvc1",
            "-c:a",
            "copy",
            "-movflags",
            "+faststart",
        ]));
        args.push(tmp.as_os_str().to_os_string());

        let started = std::time::Instant::now();
        let ok = match run_ffmpeg_progress(
            &ffmpeg,
            &args,
            None,
            Duration::from_secs(900),
            cancel,
            |tick| {
                let file_pct = duration_secs
                    .map(|dur| ((tick.out_time_secs / dur) * 100.0).clamp(0.0, 99.5));
                let overall_pct = if let Some(fp) = file_pct {
                    (((i as f64) + fp / 100.0) / (total as f64) * 100.0).clamp(0.0, 99.8)
                } else {
                    base_overall
                };
                let eta_seconds = duration_secs.and_then(|dur| {
                    let remain = (dur - tick.out_time_secs).max(0.0);
                    if let Some(sp) = tick.speed_factor
                        && sp > 0.01 {
                            return Some((remain / sp).ceil() as u64);
                        }
                    let frac = (tick.out_time_secs / dur).clamp(0.0, 1.0);
                    if frac >= 0.03 {
                        let elapsed = started.elapsed().as_secs_f64();
                        Some(((elapsed / frac) * (1.0 - frac)).ceil() as u64)
                    } else {
                        None
                    }
                });
                on_progress(ToolboxProgressPayload {
                    task_kind: "slim-videos".to_string(),
                    message: format!("正在压制 ({}/{})：{}", i + 1, total, item.title),
                    current_index: i + 1,
                    total_count: total,
                    file_percent: file_pct,
                    overall_percent: Some(overall_pct),
                    saved_bytes: (saved > 0).then_some(saved),
                    eta_seconds,
                    cancellable: true,
                });
            },
        ) {
            Ok(success) => success,
            Err(err) => {
                remove_file_with_retry(&tmp);
                return Err(err);
            }
        };

        if !ok || !tmp.is_file() {
            remove_file_with_retry(&tmp);
            continue;
        }
        let new_bytes = fs::metadata(&tmp).map(|m| m.len() as i64).unwrap_or(0);
        if new_bytes <= 1024 || new_bytes >= (old_bytes as f64 * 0.92) as i64 {
            remove_file_with_retry(&tmp);
            continue;
        }

        let bak = parent.join(format!(".{stem}.orig_bak_{}_{}.mp4", std::process::id(), seq));
        if fs::rename(src, &bak).is_err() {
            remove_file_with_retry(&tmp);
            continue;
        }
        if fs::rename(&tmp, src).is_err() {
            let _ = fs::rename(&bak, src);
            remove_file_with_retry(&tmp);
            continue;
        }
        if !try_send_to_recycle_bin(&bak) {
            // Keep backup file untouched if OS recycle bin failed or declined, instead of permanent delete
            let _ = std::fs::File::open(&bak);
        }
        saved += old_bytes - new_bytes;
        slimmed += 1;
    }

    Ok((slimmed, saved))
}

pub fn pick_toolbox_media_files() -> Vec<PickedToolboxFile> {
    let picked = rfd::FileDialog::new()
        .add_filter(
            "媒体文件",
            &[
                "png", "jpg", "jpeg", "webp", "avif", "bmp", "gif", "ico", "mp4", "webm", "mkv",
                "mov", "avi", "mp3", "flac", "wav", "ogg", "m4a",
            ],
        )
        .pick_files();
    let Some(paths) = picked else {
        return Vec::new();
    };
    paths
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            let kind = match ext.as_str() {
                "png" | "jpg" | "jpeg" | "webp" | "avif" | "bmp" | "gif" | "ico" => "image",
                "mp4" | "webm" | "mkv" | "mov" | "avi" => "video",
                _ => "audio",
            }
            .to_string();
            let size = fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0);
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            PickedToolboxFile {
                path: p.to_string_lossy().into_owned(),
                name,
                size,
                ext,
                kind,
            }
        })
        .collect()
}

pub fn convert_toolbox_media<FProgress>(
    paths: &[String],
    target_format: &str,
    strip_metadata: bool,
    trim_transparency: bool,
    export_directory: &str,
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<(usize, String), String>
where
    FProgress: FnMut(ToolboxProgressPayload),
{
    let valid_paths: Vec<PathBuf> = paths
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect();
    if valid_paths.is_empty() {
        return Err("没有找到有效的待转换文件。".to_string());
    }

    let out_folder = std::path::absolute(Path::new(export_directory))
        .unwrap_or_else(|_| PathBuf::from(export_directory))
        .join("格式工坊");
    fs::create_dir_all(&out_folder).map_err(|e| format!("无法创建格式工坊目录：{e}"))?;

    let fmt = target_format.trim().to_ascii_lowercase();
    let ffprobe = find_executable("ffprobe.exe");
    let mut success_count = 0usize;
    let total = valid_paths.len();

    for (i, src) in valid_paths.iter().enumerate() {
        if cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false) {
            return Err(CANCELLED_ERR.to_string());
        }
        let name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let base_name = get_safe_file_name(
            src.file_stem().and_then(|s| s.to_str()).unwrap_or("item"),
            &format!("item-{}", i + 1),
        );
        let base_overall = ((i as f64 / total as f64) * 100.0).clamp(0.0, 99.5);
        on_progress(ToolboxProgressPayload {
            task_kind: "convert".to_string(),
            message: format!("格式工坊处理中 ({}/{}): {name}", i + 1, total),
            current_index: i + 1,
            total_count: total,
            file_percent: None,
            overall_percent: Some(base_overall),
            saved_bytes: None,
            eta_seconds: None,
            cancellable: true,
        });

        if fmt == "ico" {
            let dest_ico = get_unique_destination_path(&out_folder, &format!("{base_name}.ico"));
            pack_multi_size_ico_pure_rust(src, &dest_ico)?;
            success_count += 1;
            continue;
        }

        if matches!(fmt.as_str(), "png" | "jpg" | "webp") && !trim_transparency
            && let Ok(reader) = image::ImageReader::open(src)
                && let Ok(guessed) = reader.with_guessed_format()
                    && let Ok(img) = guessed.decode() {
                        let (ext, img_fmt) = match fmt.as_str() {
                            "jpg" => ("jpg", ImageFormat::Jpeg),
                            "webp" => ("webp", ImageFormat::WebP),
                            _ => ("png", ImageFormat::Png),
                        };
                        let dest = get_unique_destination_path(&out_folder, &format!("{base_name}.{ext}"));
                        let out_img = if matches!(img_fmt, ImageFormat::Jpeg) {
                            flatten_to_rgb8(&img)
                        } else {
                            img
                        };
                        if out_img.save_with_format(&dest, img_fmt).is_ok() {
                            success_count += 1;
                            continue;
                        }
                    }

        let ffmpeg = find_executable("ffmpeg.exe").ok_or_else(|| {
            "未检测到 FFmpeg，请在「设置 → 常规与目录」或工具箱顶部点击「一键下载安装」自动配置。".to_string()
        })?;
        let duration_secs = probe_or_fallback(src, ffprobe.as_deref())
            .duration_seconds
            .filter(|d| *d > 0.05);
        let (out_ext, args) = build_ffmpeg_args(src, &fmt, strip_metadata, trim_transparency);
        let dest = get_unique_destination_path(&out_folder, &format!("{base_name}.{out_ext}"));
        let mut full_args = args;
        full_args.push(dest.to_string_lossy().into_owned());

        let started = std::time::Instant::now();
        let ok = run_ffmpeg_progress(
            &ffmpeg,
            &os_args(&full_args),
            None,
            Duration::from_secs(600),
            cancel,
            |tick| {
                let file_pct = duration_secs
                    .map(|dur| ((tick.out_time_secs / dur) * 100.0).clamp(0.0, 99.5));
                let overall_pct = if let Some(fp) = file_pct {
                    (((i as f64) + fp / 100.0) / (total as f64) * 100.0).clamp(0.0, 99.8)
                } else {
                    base_overall
                };
                let eta_seconds = duration_secs.and_then(|dur| {
                    let remain = (dur - tick.out_time_secs).max(0.0);
                    if let Some(sp) = tick.speed_factor
                        && sp > 0.01 {
                            return Some((remain / sp).ceil() as u64);
                        }
                    let frac = (tick.out_time_secs / dur).clamp(0.0, 1.0);
                    if frac >= 0.03 {
                        let elapsed = started.elapsed().as_secs_f64();
                        Some(((elapsed / frac) * (1.0 - frac)).ceil() as u64)
                    } else {
                        None
                    }
                });
                on_progress(ToolboxProgressPayload {
                    task_kind: "convert".to_string(),
                    message: format!("格式工坊处理中 ({}/{}): {name}", i + 1, total),
                    current_index: i + 1,
                    total_count: total,
                    file_percent: file_pct,
                    overall_percent: Some(overall_pct),
                    saved_bytes: None,
                    eta_seconds,
                    cancellable: true,
                });
            },
        )
        .inspect_err(|_| {
            remove_file_with_retry(&dest);
        })?;
        if !ok || !dest.is_file() {
            remove_file_with_retry(&dest);
            return Err(format!("转换 {name} 失败。"));
        }
        success_count += 1;
    }

    Ok((success_count, out_folder.to_string_lossy().into_owned()))
}

fn build_ffmpeg_args(
    src: &Path,
    fmt: &str,
    strip_metadata: bool,
    _trim_transparency: bool,
) -> (&'static str, Vec<String>) {
    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        src.to_string_lossy().into_owned(),
    ];
    if strip_metadata {
        args.extend(["-map_metadata".into(), "-1".into()]);
    }
    match fmt {
        "jpg" => {
            args.extend(["-q:v".into(), "2".into()]);
            ("jpg", args)
        }
        "webp" => {
            args.extend(["-quality".into(), "92".into()]);
            ("webp", args)
        }
        "avif" => {
            args.extend([
                "-c:v".into(),
                "libaom-av1".into(),
                "-still-picture".into(),
                "1".into(),
                "-crf".into(),
                "24".into(),
                "-b:v".into(),
                "0".into(),
            ]);
            ("avif", args)
        }
        "mp4" => {
            args.extend([
                "-c:v".into(),
                "libx264".into(),
                "-crf".into(),
                "18".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-movflags".into(),
                "+faststart".into(),
            ]);
            ("mp4", args)
        }
        "mp4-h265" => {
            args.extend([
                "-c:v".into(),
                "libx265".into(),
                "-crf".into(),
                "23".into(),
                "-tag:v".into(),
                "hvc1".into(),
                "-c:a".into(),
                "copy".into(),
                "-movflags".into(),
                "+faststart".into(),
            ]);
            ("mp4", args)
        }
        "webm" => {
            args.extend([
                "-c:v".into(),
                "libvpx-vp9".into(),
                "-crf".into(),
                "28".into(),
                "-b:v".into(),
                "0".into(),
            ]);
            ("webm", args)
        }
        "gif" => {
            args.extend([
                "-vf".into(),
                "fps=18,scale=640:-1:flags=lanczos,split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse".into(),
            ]);
            ("gif", args)
        }
        "extract-mp3" | "mp3" => {
            args.extend(["-vn".into(), "-c:a".into(), "libmp3lame".into(), "-b:a".into(), "320k".into()]);
            ("mp3", args)
        }
        "extract-flac" | "flac" => {
            args.extend(["-vn".into(), "-c:a".into(), "flac".into()]);
            ("flac", args)
        }
        "mute-mp4" => {
            args.extend(["-c:v".into(), "copy".into(), "-an".into(), "-movflags".into(), "+faststart".into()]);
            ("mp4", args)
        }
        "wav" => {
            args.extend(["-vn".into(), "-c:a".into(), "pcm_s16le".into()]);
            ("wav", args)
        }
        "ogg" => {
            args.extend(["-vn".into(), "-c:a".into(), "libvorbis".into(), "-q:a".into(), "7".into()]);
            ("ogg", args)
        }
        _ => ("png", args),
    }
}

pub fn unpack_external_packages<FProgress>(
    export_directory: &str,
    cancel: Option<&AtomicBool>,
    mut on_progress: FProgress,
) -> Result<Option<(usize, usize, String)>, String>
where
    FProgress: FnMut(ToolboxProgressPayload),
{
    let Some(picked) = rfd::FileDialog::new()
        .add_filter("Wallpaper Engine 包 (.pkg, .tex)", &["pkg", "tex"])
        .pick_files()
    else {
        return Ok(None);
    };
    if picked.is_empty() {
        return Ok(None);
    }

    let unpack_root = std::path::absolute(Path::new(export_directory))
        .unwrap_or_else(|_| PathBuf::from(export_directory))
        .join("野生解包");
    fs::create_dir_all(&unpack_root).map_err(|e| format!("无法创建解包输出目录：{e}"))?;

    let mut total_files = 0usize;
    let mut total_textures = 0usize;
    let total = picked.len();

    for (idx, src) in picked.into_iter().enumerate() {
        if cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false) {
            return Err(CANCELLED_ERR.to_string());
        }
        if !src.is_file() {
            continue;
        }
        let file_name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("package");
        let overall = ((idx as f64 / total.max(1) as f64) * 100.0).clamp(0.0, 99.5);
        on_progress(ToolboxProgressPayload {
            task_kind: "unpack".to_string(),
            message: format!("正在解包 ({}/{total})：{file_name}", idx + 1),
            current_index: idx + 1,
            total_count: total,
            file_percent: None,
            overall_percent: Some(overall),
            saved_bytes: None,
            eta_seconds: None,
            cancellable: true,
        });
        let safe_name = get_safe_file_name(
            src.file_stem().and_then(|s| s.to_str()).unwrap_or("package"),
            "package",
        );
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        if ext == "tex" {
            let dest_png = get_unique_destination_path(&unpack_root, &format!("{safe_name}.png"));
            if decode_tex_file_to_png(&src, &dest_png) {
                total_files += 1;
                total_textures += 1;
            } else if let Some(ffmpeg) = find_executable("ffmpeg.exe") {
                let mut ff_args = os_args(["-y", "-i"]);
                ff_args.push(src.as_os_str().to_os_string());
                ff_args.extend(os_args(["-frames:v", "1"]));
                ff_args.push(dest_png.as_os_str().to_os_string());
                let ok = run_status(&ffmpeg, &ff_args, None, Duration::from_secs(30), cancel)
                    .inspect_err(|_| remove_file_with_retry(&dest_png))
                    .unwrap_or(false);
                if ok && fs::metadata(&dest_png).map(|m| m.len() > 0).unwrap_or(false) {
                    total_files += 1;
                    total_textures += 1;
                } else {
                    remove_file_with_retry(&dest_png);
                }
            }
        } else if ext == "pkg" {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() % 100_000)
                .unwrap_or(0);
            let pkg_out = unpack_root.join(format!("{safe_name} [{stamp}]"));
            let summary = unpack_pkg_file(&src, &pkg_out, true)?;
            total_files += summary.extracted_files;
            total_textures += summary.decoded_textures;
        }
    }

    if total_files == 0 {
        return Err("未能从所选外部包内解出有效图像或资源。".to_string());
    }
    Ok(Some((
        total_files,
        total_textures,
        unpack_root.to_string_lossy().into_owned(),
    )))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(usize, u64), String> {
    copy_dir_recursive_inner(src, dst, 0, false)
}

fn copy_dir_recursive_strict(src: &Path, dst: &Path) -> Result<(usize, u64), String> {
    copy_dir_recursive_inner(src, dst, 0, true)
}

fn copy_dir_recursive_inner(
    src: &Path,
    dst: &Path,
    depth: u32,
    fail_on_reparse: bool,
) -> Result<(usize, u64), String> {
    if depth > 16 {
        return Err("目录嵌套层级过深，已中止复制以防止无限递归。".to_string());
    }
    fs::create_dir_all(dst).map_err(|e| format!("创建目录失败：{e}"))?;
    let entries = fs::read_dir(src).map_err(|e| format!("读取目录失败：{e}"))?;
    let mut file_count = 0usize;
    let mut byte_count = 0u64;
    for entry_res in entries {
        let entry = entry_res.map_err(|e| format!("遍历目录项失败：{e}"))?;
        let p = entry.path();
        if is_reparse_point(&p) {
            if fail_on_reparse {
                return Err(format!(
                    "目录中包含重解析点/符号链接 {}，已中止以防迁移遗漏或循环。",
                    p.display()
                ));
            }
            continue;
        }
        let meta = fs::symlink_metadata(&p)
            .map_err(|e| format!("读取文件属性失败 {}：{e}", p.display()))?;
        let target = dst.join(entry.file_name());
        if meta.is_dir() {
            let (c, b) = copy_dir_recursive_inner(&p, &target, depth + 1, fail_on_reparse)?;
            file_count += c;
            byte_count += b;
        } else if meta.is_file() {
            let copied = fs::copy(&p, &target)
                .map_err(|e| format!("复制文件失败 {}：{e}", p.display()))?;
            file_count += 1;
            byte_count += copied;
        }
    }
    Ok((file_count, byte_count))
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

pub(crate) struct LiveSceneRecorderChild {
    pub(crate) worker: std::process::Child,
    pub(crate) stdout: std::process::ChildStdout,
    pub(crate) err_buf: std::sync::Arc<std::sync::Mutex<String>>,
    pub(crate) err_handle: Option<std::thread::JoinHandle<()>>,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl LiveSceneRecorderChild {
    fn abort(&mut self) {
        let _ = self.worker.kill();
        let _ = self.worker.wait();
        if let Some(jh) = self.err_handle.take() { let _ = jh.join(); }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_live_scene_recorder(
    item: &WallpaperItem,
    max_w: u32,
    max_h: u32,
    fps: u32,
    frames: u32,
    warmup: u32,
    timeout: Duration,
    cancel: &AtomicBool,
    label: &str,
) -> Result<LiveSceneRecorderChild, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let exe = std::env::current_exe().map_err(|e| format!("无法定位场景{label}：{e}"))?;
    let dir = Path::new(&item.workshop_directory);
    if !dir.is_dir() { return Err("找不到该 2D 场景壁纸的项目目录。".to_string()); }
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
        .arg("--frames").arg(frames.to_string())
        .arg("--warmup").arg(warmup.to_string());
    if let Some(a) = &assets { worker_cmd.arg("--assets").arg(a); }
    if let Some(p) = &props_file { worker_cmd.arg("--props-file").arg(p); }
    let mut worker = worker_cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动 2D 场景{label}失败：{e}"))?;
    assign_child_to_job(&worker);
    let (err_buf, mut err_handle) = drain_pipe_bounded(worker.stderr.take(), 4096);
    let w_out_raw = worker.stdout.take().ok_or_else(|| format!("无法读取场景{label}流。"))?;
    let (hdr, stdout) = match read_pipe_header_cancellable(w_out_raw, timeout, cancel) {
        Ok(pair) => pair,
        Err(e) => {
            let _ = worker.kill();
            let _ = worker.wait();
            if let Some(h) = err_handle.take() { let _ = h.join(); }
            if e == CANCELLED_ERR { return Err(e); }
            let detail = err_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
            return Err(if !detail.is_empty() { detail } else { format!("2D 场景{label}初始化失败：{e}") });
        }
    };
    let width = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let height = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if width < 2 || height < 2 || width > 7680 || height > 7680 {
        let _ = worker.kill();
        let _ = worker.wait();
        if let Some(h) = err_handle.take() { let _ = h.join(); }
        return Err(format!("2D 场景{label}尺寸异常。"));
    }
    Ok(LiveSceneRecorderChild { worker, stdout, err_buf, err_handle, width, height })
}

fn read_pipe_header_cancellable(
    mut out: std::process::ChildStdout,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<([u8; 8], std::process::ChildStdout), String> {
    use std::io::Read;
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("wallpull-scene-hdr".into())
        .spawn(move || {
            let mut hdr = [0u8; 8];
            let res = out.read_exact(&mut hdr).map(|()| (hdr, out)).map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
    let started = std::time::Instant::now();
    loop {
        if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
        if started.elapsed() > timeout { return Err("2D 场景渲染器初始化响应超时。".to_string()); }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(res) => return res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err("2D 场景渲染管道意外关闭。".to_string()),
        }
    }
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
        .ok_or_else(|| "未检测到 FFmpeg，请在「设置 → 常规与目录」或工具箱顶部点击「一键下载安装」自动配置。".to_string())?;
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

    let LiveSceneRecorderChild {
        mut worker, stdout: mut w_out, err_buf: worker_err_buf,
        err_handle: worker_err_handle, width, height,
    } = spawn_live_scene_recorder(
        item, max_w, max_h, fps, total_frames, warmup_frames,
        Duration::from_secs(30), cancel, "录制器",
    )?;

    if let Some(parent) = output_mp4.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建导出目录：{e}"))?;
    }
    let tmp_mp4 = output_mp4.with_file_name(format!(
        ".wallpull_rec_{}_{}.mp4",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));

    let audio_path = if opts.include_audio {
        ensure_wallpaper_materialized(item);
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

    let mut ff = match ff_cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = worker.kill();
            let _ = worker.wait();
            if let Some(h) = worker_err_handle { let _ = h.join(); }
            return Err(format!("启动 FFmpeg 编码器失败：{e}"));
        }
    };
    assign_child_to_job(&ff);

    let (ff_err_buf, ff_err_handle) = drain_pipe_bounded(ff.stderr.take(), 4096);
    let mut frame_buf = vec![0u8; (width as usize) * (height as usize) * 4];
    let started = std::time::Instant::now();
    let mut last_report = std::time::Instant::now() - Duration::from_secs(1);

    let stream_res: Result<(), String> = (|| {
        let mut ff_in = ff.stdin.take().ok_or("无法连接 FFmpeg 输入流。")?;
        for idx in 0..total_frames {
            if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
            w_out.read_exact(&mut frame_buf).map_err(|e| format!("读取第 {} 帧渲染画面失败：{e}", idx + 1))?;
            ff_in.write_all(&frame_buf).map_err(|e| format!("写入 FFmpeg 编码流失败：{e}"))?;
            let done = idx + 1;
            if done == total_frames || last_report.elapsed() >= Duration::from_millis(120) {
                last_report = std::time::Instant::now();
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
    if let Err(err) = atomic_commit_file(&tmp_mp4, output_mp4) {
        remove_file_with_retry(&tmp_mp4);
        return Err(err);
    }

    Ok((width, height, size))
}

pub fn scene_backups_root() -> PathBuf {
    crate::settings::local_app_data_root().join("SceneBackups")
}

pub fn scene_backup_pkg_path(workshop_id: &str) -> Option<PathBuf> {
    let safe: String = workshop_id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if safe.is_empty() {
        return None;
    }
    Some(scene_backups_root().join(safe).join("scene.pkg.orig"))
}

pub fn existing_scene_backup_pkg(workshop_id: &str) -> Option<PathBuf> {
    let p = scene_backup_pkg_path(workshop_id)?;
    fs::metadata(&p).ok().filter(|m| m.is_file() && m.len() >= 64).map(|_| p)
}

pub fn list_backed_up_scene_ids() -> Vec<String> {
    let mut ids: Vec<String> = fs::read_dir(scene_backups_root())
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let orig = e.path().join("scene.pkg.orig");
            if fs::metadata(&orig).is_ok_and(|m| m.is_file() && m.len() >= 64) {
                e.file_name().into_string().ok()
            } else {
                None
            }
        })
        .collect();
    ids.sort();
    ids
}

fn extract_bracket_id(name: &str) -> Option<&str> {
    let start = name.rfind('[')?;
    let rest = &name[start + 1..];
    let end = rest.find(']')?;
    let id = &rest[..end];
    if !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        Some(id)
    } else {
        None
    }
}

fn purge_deleted_scene_state(workshop_id: &str) {
    invalidate_scene_disk_caches(workshop_id);
    if let Some(pf) = crate::live_scene::scene_properties_path(workshop_id) {
        let _ = fs::remove_file(pf);
    }
    if let Some(bak_dir) = scene_backup_pkg_path(workshop_id).and_then(|p| p.parent().map(Path::to_path_buf))
        && bak_dir.is_dir()
    {
        let _ = fs::remove_dir_all(bak_dir);
    }
}

fn atomic_copy_pkg_file(src: &Path, dst: &Path) -> Result<(), String> {
    let expected = fs::metadata(src).map(|m| m.len()).map_err(|e| e.to_string())?;
    let Some(parent) = dst.parent() else { return Err("无效目标路径".into()); };
    let tmp = parent.join(format!(".scene.pkg.tmp_{}_{}", std::process::id(), TEMP_SEQ.fetch_add(1, Ordering::Relaxed)));
    let copied = fs::copy(src, &tmp).map_err(|e| e.to_string());
    match copied {
        Ok(written) if written == expected && expected > 0 => {
            atomic_commit_file(&tmp, dst).inspect_err(|_| remove_file_with_retry(&tmp))
        }
        _ => {
            remove_file_with_retry(&tmp);
            Err("离线保险箱 scene.pkg 原子同步校验未通过".into())
        }
    }
}

fn sync_offline_vault_scene_pkg(workshop_dir: &Path, workshop_id: &str, target_pkg: &Path, export_dir: &str) {
    if is_dir_inside_offline_vault(workshop_dir) || cfg!(test) {
        return;
    }
    let we_inst = try_find_install_directory(workshop_dir.to_str());
    let primary_vault = resolve_vault_directory(export_dir, we_inst.as_deref());
    let fallback_vault = crate::settings::local_app_data_root().join("OfflineVault");
    for vault in [primary_vault, fallback_vault] {
        if let Ok(rd) = fs::read_dir(&vault) {
            for e in rd.flatten() {
                let vp = e.path();
                if vp.is_dir()
                    && e.file_name().to_str().and_then(extract_bracket_id) == Some(workshop_id)
                    && vp.join("scene.pkg").is_file()
                {
                    let _ = atomic_copy_pkg_file(target_pkg, &vp.join("scene.pkg"));
                }
            }
        }
    }
}

fn invalidate_scene_disk_caches(workshop_id: &str) {
    let digits: String = workshop_id.chars().filter(char::is_ascii_digit).collect();
    if !digits.is_empty() {
        let _ = fs::remove_dir_all(cache_root().join("scenes").join(&digits));
    }
    let safe_prefix: String = workshop_id
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if !safe_prefix.is_empty()
        && let Ok(rd) = fs::read_dir(cache_root().join("scene-live-posters"))
    {
        let prefix = format!("{safe_prefix}-");
        for entry in rd.flatten() {
            if entry.file_name().to_str().is_some_and(|n| n.starts_with(&prefix)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Atomically upgrades an existing 2D scene wallpaper's `scene.pkg` in-place while preserving a
/// one-time lossless backup of the pristine original `scene.pkg` in `SceneBackups/<workshop_id>/scene.pkg.orig`.
pub fn upgrade_scene_pkg_in_place(item: &WallpaperItem, stage_dir: &Path, export_dir: &str) -> Result<PathBuf, String> {
    let staged_pkg = stage_dir.join("scene.pkg");
    let staged_meta = fs::metadata(&staged_pkg).map_err(|e| format!("找不到超分后的 scene.pkg：{e}"))?;
    if !staged_meta.is_file() || staged_meta.len() < 64 {
        return Err("超分后的 scene.pkg 无效或已损坏。".to_string());
    }
    let workshop_dir = Path::new(&item.workshop_directory);
    if !workshop_dir.is_dir() {
        return Err("找不到原 2D 壁纸所在的目录。".to_string());
    }
    let target_pkg = workshop_dir.join("scene.pkg");
    let target_meta = fs::symlink_metadata(&target_pkg).map_err(|e| format!("找不到原壁纸的 scene.pkg：{e}"))?;
    if is_metadata_reparse(&target_meta) || !target_meta.is_file() {
        return Err("原壁纸 scene.pkg 状态异常，已拒绝原地替换以保护数据安全。".to_string());
    }

    if existing_scene_backup_pkg(&item.workshop_id).is_none() {
        let backup_pkg = scene_backup_pkg_path(&item.workshop_id)
            .ok_or_else(|| "无法为当前壁纸生成备份标识。".to_string())?;
        let backup_dir = backup_pkg.parent().ok_or("无效的备份目录路径。")?;
        fs::create_dir_all(backup_dir).map_err(|e| format!("无法创建原版备份目录：{e}"))?;
        let tmp_bak = backup_dir.join(format!("scene.pkg.orig.{}.tmp", std::process::id()));
        let copied = fs::copy(&target_pkg, &tmp_bak).map_err(|e| format!("备份原版 scene.pkg 失败：{e}"))?;
        if copied != target_meta.len() {
            let _ = fs::remove_file(&tmp_bak);
            return Err("备份原版 scene.pkg 字节校验不一致，已中止升级。".to_string());
        }
        if let Err(err) = atomic_commit_file(&tmp_bak, &backup_pkg) {
            let _ = fs::remove_file(&tmp_bak);
            return Err(format!("提交原版 scene.pkg 备份失败：{err}"));
        }
    }

    let tmp_target = workshop_dir.join(format!(".scene.pkg.wallpull_up_{}.tmp", std::process::id()));
    fs::copy(&staged_pkg, &tmp_target).map_err(|e| format!("写入新场景包临时文件失败：{e}"))?;
    if let Err(err) = atomic_commit_file(&tmp_target, &target_pkg) {
        let _ = fs::remove_file(&tmp_target);
        return Err(format!("替换原壁纸 scene.pkg 失败（若壁纸正在运行占用，请先切换桌面壁纸后重试）：{err}"));
    }

    invalidate_scene_disk_caches(&item.workshop_id);
    sync_managed_scene_project_sha_if_present(workshop_dir, &target_pkg);
    let staged_preview = stage_dir.join("preview.jpg");
    if staged_preview.is_file() {
        if item.workshop_id.starts_with("99") && item.workshop_id.len() >= 15 {
            let orig_prev = workshop_dir.join("preview.jpg");
            if orig_prev.is_file()
                && let Some(bak_dir) = scene_backup_pkg_path(&item.workshop_id).and_then(|p| p.parent().map(Path::to_path_buf))
            {
                let bak_prev = bak_dir.join("preview.jpg.orig");
                if !bak_prev.is_file() {
                    let _ = fs::copy(&orig_prev, &bak_prev);
                }
            }
            let _ = fs::copy(&staged_preview, &orig_prev);
        }
        if let Some(poster_dst) = crate::live_scene::scene_live_poster_path(&item.workshop_id, workshop_dir) {
            if let Some(parent) = poster_dst.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::copy(&staged_preview, &poster_dst);
        }
    }
    sync_offline_vault_scene_pkg(workshop_dir, &item.workshop_id, &target_pkg, export_dir);
    Ok(workshop_dir.to_path_buf())
}

fn sync_managed_scene_project_sha_if_present(workshop_dir: &Path, target_pkg: &Path) {
    let pj_path = workshop_dir.join("project.json");
    let Ok(bytes) = fs::read(&pj_path) else { return };
    let Ok(mut pj) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return };
    if pj.get("wallpullSha256").is_none() {
        return;
    }
    if let Ok(sha) = stream_file_sha256(target_pkg)
        && let Some(obj) = pj.as_object_mut()
    {
        obj.insert("wallpullSha256".into(), serde_json::Value::String(sha));
        if let Ok(updated) = serde_json::to_vec_pretty(&pj) {
            let _ = fs::write(&pj_path, updated);
        }
    }
}

/// Atomically restores the pristine original `scene.pkg` from `SceneBackups/<workshop_id>/scene.pkg.orig`
/// and removes the backup once verified.
pub fn restore_scene_pkg_backup(item: &WallpaperItem, export_dir: &str) -> Result<PathBuf, String> {
    let backup_pkg = existing_scene_backup_pkg(&item.workshop_id)
        .ok_or_else(|| "未找到该 2D 壁纸的原版备份文件。".to_string())?;
    let bak_len = fs::metadata(&backup_pkg).map(|m| m.len()).unwrap_or(0);
    let workshop_dir = Path::new(&item.workshop_directory);
    if !workshop_dir.is_dir() {
        return Err("找不到该 2D 壁纸所在的目录。".to_string());
    }
    let target_pkg = workshop_dir.join("scene.pkg");
    if let Ok(meta) = fs::symlink_metadata(&target_pkg)
        && is_metadata_reparse(&meta)
    {
        return Err("目标 scene.pkg 为符号链接或重解析点，已拒绝覆盖。".to_string());
    }
    let tmp_restore = workshop_dir.join(format!(".scene.pkg.wallpull_restore_{}.tmp", std::process::id()));
    let copied = fs::copy(&backup_pkg, &tmp_restore).map_err(|e| format!("读取原版备份失败：{e}"))?;
    if copied != bak_len {
        let _ = fs::remove_file(&tmp_restore);
        return Err("原版备份读取长度不一致，已中止还原。".to_string());
    }
    if let Err(err) = atomic_commit_file(&tmp_restore, &target_pkg) {
        let _ = fs::remove_file(&tmp_restore);
        return Err(format!("还原原版 scene.pkg 失败：{err}"));
    }
    if let Some(bak_dir) = backup_pkg.parent() {
        let bak_prev = bak_dir.join("preview.jpg.orig");
        if bak_prev.is_file() {
            let _ = fs::copy(&bak_prev, workshop_dir.join("preview.jpg"));
        }
        let _ = fs::remove_dir_all(bak_dir);
    }
    sync_offline_vault_scene_pkg(workshop_dir, &item.workshop_id, &target_pkg, export_dir);
    invalidate_scene_disk_caches(&item.workshop_id);
    sync_managed_scene_project_sha_if_present(workshop_dir, &target_pkg);
    Ok(workshop_dir.to_path_buf())
}

pub fn capture_scene_snapshot_png(
    item: &WallpaperItem,
    max_w: u32,
    max_h: u32,
    dest_png: &Path,
    cancel: &AtomicBool,
) -> Result<(u32, u32), String> {
    use std::io::Read;

    let mut rec = spawn_live_scene_recorder(
        item, max_w.clamp(320, 5120), max_h.clamp(240, 5120), 30, 1, 18,
        Duration::from_secs(25), cancel, "快照渲染器",
    )?;
    let (width, height) = (rec.width, rec.height);
    if cancel.load(Ordering::SeqCst) {
        rec.abort();
        return Err(CANCELLED_ERR.to_string());
    }
    let byte_len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    let mut rgba = vec![0u8; byte_len];
    if let Err(e) = rec.stdout.read_exact(&mut rgba) {
        rec.abort();
        return Err(format!("读取 2D 场景帧数据失败：{e}"));
    }
    let _ = rec.worker.wait();
    if let Some(h) = rec.err_handle.take() { let _ = h.join(); }

    let mut rgb = vec![0u8; (width as usize) * (height as usize) * 3];
    for (dst, px) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(rgba.as_chunks::<4>().0) {
        *dst = [px[0], px[1], px[2]];
    }
    if let Some(parent) = dest_png.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let out_file = fs::File::create(dest_png).map_err(|e| format!("创建 2D 场景快照文件失败：{e}"))?;
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        std::io::BufWriter::with_capacity(256 * 1024, out_file),
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    );
    image::ImageEncoder::write_image(encoder, &rgb, width, height, image::ColorType::Rgb8.into())
        .map_err(|e| format!("保存 2D 场景快照失败：{e}"))?;
    Ok((width, height))
}

pub fn resolve_target_items(
    ids: &[String],
    wallpapers: &std::collections::HashMap<String, WallpaperItem>,
) -> Vec<WallpaperItem> {
    let mut seen_ids = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        if let Some(item) = wallpapers.get(id)
            && seen_ids.insert(item.id.clone()) {
                out.push(item.clone());
            }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_ntfs_junction_works_with_shell_metacharacters() {
        let base = std::env::temp_dir().join(format!("wallpull_junc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let target = base.join("Target & (Test) ! ^ %TEMP%");
        let junc = base.join("Link & Mount");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("hello.txt"), b"junction_ok").unwrap();

        create_ntfs_junction(&junc, &target).expect("create native NTFS junction");
        assert!(is_reparse_point(&junc));
        let read_back = fs::read(junc.join("hello.txt")).expect("read through junction");
        assert_eq!(&read_back, b"junction_ok");

        // Remove junction only (must preserve target files) and test loop guard
        let _ = fs::remove_dir(&junc);
        assert!(target.join("hello.txt").is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_dir_recursive_skips_child_reparse_loops() {
        let base = std::env::temp_dir().join(format!("wallpull_loop_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("real.txt"), b"ok").unwrap();
        let loop_junc = src.join("self_loop");
        create_ntfs_junction(&loop_junc, &src).expect("create self-loop junction");

        copy_dir_recursive(&src, &dst).expect("copy must terminate despite loop junction");
        assert!(dst.join("real.txt").is_file());
        assert!(!dst.join("self_loop").exists());

        let _ = fs::remove_dir(&loop_junc);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn semver_comparison_detects_newer_releases() {
        assert!(is_newer_version("v1.0.1", "1.0.0"));
        assert!(is_newer_version("v1.1.0", "1.0.9"));
        assert!(is_newer_version("V2.0.0", "1.9.9"));
        assert!(!is_newer_version("v1.0.0", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.1"));
        assert!(!is_newer_version("v0.9.9", "1.0.0"));
        assert!(!is_newer_version("v1.0.0-beta.1", "1.0.0"));
        assert!(is_newer_version("v1.0.1-rc.1", "1.0.0"));
    }

    #[test]
    fn extract_release_tag_parses_absolute_and_relative_locations() {
        assert_eq!(
            extract_release_tag_from_location("https://github.com/XiaonanXY/WallPull/releases/tag/v1.0.0"),
            Some((
                "v1.0.0".to_string(),
                "https://github.com/XiaonanXY/WallPull/releases/tag/v1.0.0".to_string()
            ))
        );
        assert_eq!(
            extract_release_tag_from_location("/XiaonanXY/WallPull/releases/tag/v1.2.3/"),
            Some((
                "v1.2.3".to_string(),
                "https://github.com/XiaonanXY/WallPull/releases/tag/v1.2.3".to_string()
            ))
        );
        assert_eq!(
            extract_release_tag_from_location("https://github.com/XiaonanXY/WallPull/releases"),
            None
        );
    }

    #[test]
    #[ignore]
    fn live_github_release_redirect_check() {
        let (has_update, tag, url) =
            check_latest_release("1.0.0").expect("live release check should succeed via redirect");
        assert!(!has_update);
        assert!(!tag.is_empty());
        assert!(url.contains("/releases/tag/"));
    }

    #[test]
    fn get_safe_file_name_guards_reserved_names_and_trailing_dots() {
        assert_eq!(get_safe_file_name("CON", "fb"), "_CON");
        assert_eq!(get_safe_file_name("nul.txt", "fb"), "_nul.txt");
        let dotted = format!("{}.trailing", "a".repeat(89));
        assert!(!get_safe_file_name(&dotted, "fb").ends_with('.'));
    }

    #[test]
    fn resolve_vault_directory_stays_outside_we_projects() {
        let we = Path::new(r"E:\SteamLibrary\steamapps\common\wallpaper_engine");
        let inside = r"E:\SteamLibrary\steamapps\common\wallpaper_engine\projects\myprojects";
        let resolved = resolve_vault_directory(inside, Some(we));
        assert!(!looks_like_we_scan_path(&resolved));
        assert!(is_offline_vault_root(&resolved));
    }
}
