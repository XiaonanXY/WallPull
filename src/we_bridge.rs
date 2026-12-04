use crate::image_capture::load_oriented_image;
use crate::models::WallpaperItem;
use crate::process_runner::{os_args, run_status};
use crate::settings::{discover_steam_library_roots, local_app_data_root};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, MAX_PATH};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{OpenMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, SYNCHRONIZATION_ACCESS_RIGHTS};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW};
use windows::core::{PCWSTR, PWSTR};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

const WE_PROC_NAMES: &[&str] = &["wallpaper64", "wallpaper32"];

fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}
fn is_native_static_wallpaper_image(path: &Path) -> bool { has_ext(path, &["png", "jpg", "jpeg", "bmp"]) }
fn is_we_live_image_file(path: &Path) -> bool { has_ext(path, &["png", "jpg", "jpeg", "bmp", "webp", "gif"]) }
pub fn is_wallpaper_engine_running() -> bool { !find_process_ids_by_names(WE_PROC_NAMES).is_empty() }

pub fn find_process_ids_by_names(targets: &[&str]) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    // SAFETY: snapshot handle is closed before returning.
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return found };
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    unsafe {
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                let exe = OsString::from_wide(&entry.szExeFile[..end]).to_string_lossy().to_ascii_lowercase();
                let stem = exe.strip_suffix(".exe").unwrap_or(&exe);
                for &target in targets {
                    let t = target.strip_suffix(".exe").or_else(|| target.strip_suffix(".EXE")).unwrap_or(target);
                    if stem.eq_ignore_ascii_case(t) { found.push((entry.th32ProcessID, target.to_string())); }
                }
                if Process32NextW(snap, &mut entry).is_err() { break; }
            }
        }
        let _ = CloseHandle(snap);
    }
    found
}

pub fn try_find_install_directory(hint_workshop_dir: Option<&str>) -> Option<PathBuf> {
    if let Some(exe) = try_find_running_executable(hint_workshop_dir) { return exe.parent().map(Path::to_path_buf); }
    enumerate_fallback_install_dirs(hint_workshop_dir).into_iter().find(|d| d.join("wallpaper64.exe").is_file() || d.join("wallpaper32.exe").is_file())
}

pub fn send_control_command(command: &str, extra_args: &[&str]) -> bool {
    let Some(we_exe) = try_find_running_executable(None) else { return false };
    let mut args = vec!["-control".to_string(), command.to_string()];
    args.extend(extra_args.iter().map(|s| (*s).to_string()));
    std::thread::spawn(move || { let _ = dispatch_control_command(&we_exe, &args); });
    true
}

fn walk_we_selected_wallpapers<F: FnMut(&str, &str)>(exe_path: &Path, mut visit: F) {
    let Some(doc) = exe_path.parent().and_then(|d| fs::read(d.join("config.json")).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return };
    fn recurse<F: FnMut(&str, &str)>(val: &Value, visit: &mut F) {
        match val {
            Value::Object(map) => for (k, v) in map {
                if k.eq_ignore_ascii_case("wallpaperconfigrecent") { continue; }
                if k.eq_ignore_ascii_case("selectedwallpapers") {
                    if let Some(m) = v.as_object() {
                        for (mk, mv) in m { visit(mk, mv.get("file").and_then(Value::as_str).unwrap_or("")); }
                    }
                } else { recurse(v, visit); }
            },
            Value::Array(arr) => for item in arr { recurse(item, visit); },
            _ => {}
        }
    }
    recurse(&doc, &mut visit);
}

fn is_wallpaper_currently_active(exe_path: &Path, workshop_dir: &str) -> bool {
    let trimmed = workshop_dir.trim();
    if trimmed.is_empty() { return false; }
    let norm_dir = trimmed.replace('\\', "/").trim_end_matches('/').to_ascii_lowercase();
    let (prefix, mut active) = (format!("{norm_dir}/"), false);
    walk_we_selected_wallpapers(exe_path, |_, f| {
        let nf = f.replace('\\', "/").to_ascii_lowercase();
        if nf == norm_dir || nf.starts_with(&prefix) { active = true; }
    });
    active
}

pub fn apply_wallpaper_properties(wallpaper: &WallpaperItem, raw_json_object: &str) -> Result<bool, String> {
    let we_exe = try_find_running_executable(Some(&wallpaper.workshop_directory))
        .ok_or_else(|| "请先启动 Wallpaper Engine，再同步壁纸隐藏属性开关。".to_string())?;
    if !is_wallpaper_currently_active(&we_exe, &wallpaper.workshop_directory) { return Ok(false); }
    let props_arg = format!("RAW~({})~END", raw_json_object.replace(")~END", "\\u0029~END"));
    std::thread::spawn(move || { let _ = dispatch_control_command(&we_exe, &["-control".into(), "applyProperties".into(), "-properties".into(), props_arg]); });
    Ok(true)
}

fn extract_full_video_desktop_frame(wallpaper: &WallpaperItem) -> Option<PathBuf> {
    let src = Path::new(&wallpaper.source_path);
    if !src.is_file() { return None; }
    let dir = local_app_data_root().join("AppliedDesktop");
    let _ = fs::create_dir_all(&dir);
    let target_name = format!("video-frame-{}.jpg", crate::media::sanitize_cache_key(&wallpaper.id));
    let dest = dir.join(&target_name);
    if let Ok(rd) = fs::read_dir(&dir) {
        for p in rd.flatten().map(|e| e.path()) {
            if p.file_name().and_then(|s| s.to_str()).is_some_and(|n| n.starts_with("video-frame-") && n != target_name) {
                let _ = fs::remove_file(p);
            }
        }
    }
    if fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() > 2048) { return Some(dest); }
    let ffmpeg = crate::media::find_executable("ffmpeg.exe")?;
    for seek in ["0.5", "0"] {
        let mut args = os_args(["-y", "-ss", seek, "-i"]);
        args.push(src.as_os_str().to_os_string());
        args.extend(os_args(["-frames:v", "1", "-vf", "scale='min(3840,iw)':-2:flags=lanczos", "-q:v", "2"]));
        args.push(dest.as_os_str().to_os_string());
        if matches!(run_status(&ffmpeg, &args, None, Duration::from_secs(20), None), Ok(true))
            && fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() > 1024)
        {
            return Some(dest);
        }
    }
    let _ = fs::remove_file(&dest);
    None
}

fn is_we_ipc_ready() -> bool {
    let name: Vec<u16> = "cxWallpaperEngineGlobalMutex".encode_utf16().chain(Some(0)).collect();
    // SAFETY: `name` is NUL-terminated UTF-16; ACCESS_DENIED proves the mutex exists under an elevated WE process.
    match unsafe { OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000), false, PCWSTR(name.as_ptr())) } {
        Ok(h) => { unsafe { let _ = CloseHandle(h); } true }
        Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

fn find_or_launch_wallpaper_engine(hint_workshop_dir: Option<&str>, allow_launch: bool) -> Option<PathBuf> {
    if let Some(exe) = try_find_running_executable(hint_workshop_dir) { return Some(exe); }
    if !allow_launch { return None; }
    let dir = try_find_install_directory(hint_workshop_dir)?;
    let exe = ["wallpaper64.exe", "wallpaper32.exe"].into_iter().map(|n| dir.join(n)).find(|p| p.is_file())?;
    std::process::Command::new(&exe).arg("-silent").current_dir(&dir).creation_flags(0x0800_0000).spawn().ok()?;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(100));
        if is_we_ipc_ready() { std::thread::sleep(Duration::from_millis(450)); return Some(exe); }
    }
    is_wallpaper_engine_running().then_some(exe)
}

pub fn apply_wallpaper_item(wallpaper: &WallpaperItem, asset_index: Option<usize>) -> Result<bool, String> {
    apply_wallpaper_item_with_engine(wallpaper, asset_index, find_or_launch_wallpaper_engine)
}

/// Core desktop-apply state machine. Enforces KNOWN_PITFALLS #1:
/// non-image original types (e.g. 2D `scene`) MUST NEVER fall through into Windows static wallpaper API.
fn apply_wallpaper_item_with_engine<F: FnOnce(Option<&str>, bool) -> Option<PathBuf>>(
    wallpaper: &WallpaperItem, asset_index: Option<usize>, locate_we: F,
) -> Result<bool, String> {
    let is_primary = asset_index.unwrap_or(0) == 0;
    let is_dynamic_scene = is_primary && !wallpaper.workshop_directory.trim().is_empty() && !wallpaper.original_type.eq_ignore_ascii_case("image");
    if let Some(we_exe) = locate_we(Some(&wallpaper.workshop_directory), wallpaper.item_type == "video" || is_dynamic_scene) {
        if wallpaper.item_type == "image" {
            if is_dynamic_scene {
                let pj = Path::new(&wallpaper.workshop_directory).join("project.json");
                return if pj.is_file() { run_open_wallpaper(&we_exe, &pj).map(|()| true) }
                    else { Err("当前动态场景壁纸缺少 project.json，已阻止静态桌面覆盖。".into()) };
            }
            let img_path = PathBuf::from(resolve_wallpaper_asset_path(wallpaper, asset_index));
            if img_path.is_file() { let _ = apply_desktop_wallpaper_path(&img_path); }
            if img_path.is_file() && is_we_live_image_file(&img_path) {
                let wrapper = materialize_live_slot(&img_path, &wallpaper.title, false)?;
                run_open_wallpaper(&we_exe, &wrapper)?;
                return Ok(true);
            }
            return Err("当前壁纸缺少可用的原画面文件，无法在 Wallpaper Engine 中打开。".into());
        }
        if is_primary && !wallpaper.workshop_directory.trim().is_empty() {
            let pj = Path::new(&wallpaper.workshop_directory).join("project.json");
            if pj.is_file() { run_open_wallpaper(&we_exe, &pj)?; return Ok(true); }
        }
        if wallpaper.item_type == "video" && Path::new(&wallpaper.source_path).is_file() {
            let wrapper = materialize_live_slot(Path::new(&wallpaper.source_path), &wallpaper.title, true)?;
            run_open_wallpaper(&we_exe, &wrapper)?;
            return Ok(true);
        }
        return Err("当前动态壁纸缺少可用的项目或原视频文件，无法在 Wallpaper Engine 中打开。".into());
    }
    if is_dynamic_scene && wallpaper.item_type != "video" {
        return Err("当前为动态场景壁纸，未检测到运行中的 Wallpaper Engine，已阻止静态桌面覆盖。".into());
    }
    let full_static = if wallpaper.item_type == "image" {
        let p = PathBuf::from(resolve_wallpaper_asset_path(wallpaper, asset_index));
        p.is_file().then_some(p)
    } else { extract_full_video_desktop_frame(wallpaper) };
    let Some(static_path) = full_static else {
        return Err(if wallpaper.item_type == "video" {
            "当前为动态视频壁纸，未检测到已安装的 Wallpaper Engine 且未能提取高清视频帧。".into()
        } else { format!("找不到可设为桌面背景的图片文件：{}", wallpaper.source_path) });
    };
    apply_desktop_wallpaper_path(&static_path)?;
    if wallpaper.item_type == "video" {
        return Err("未检测到已安装的 Wallpaper Engine，已提取高清首帧设为静态桌面（动态播放需先安装 Wallpaper Engine）。".into());
    }
    Ok(false)
}

pub fn apply_custom_image(image_path: &Path, title: &str) -> Result<bool, String> {
    if !image_path.is_file() { return Err(format!("找不到可设为桌面背景的图片文件：{}", image_path.display())); }
    apply_desktop_wallpaper_path(image_path)?;
    if let Some(we_exe) = try_find_running_executable(None) {
        let wrapper = materialize_live_slot(image_path, title, false)?;
        run_open_wallpaper(&we_exe, &wrapper)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn resolve_wallpaper_asset_path(item: &WallpaperItem, asset_index: Option<usize>) -> String {
    if let (Some(idx), Some(assets)) = (asset_index, item.asset_paths.as_ref())
        && let Some(p) = assets.get(idx) && Path::new(p).is_file()
    {
        return p.clone();
    }
    item.source_path.clone()
}

pub fn apply_desktop_wallpaper_path(target_path: &Path) -> Result<(), String> {
    let apply_path = if is_native_static_wallpaper_image(target_path) {
        target_path.to_path_buf()
    } else if target_path.is_file() {
        let dir = local_app_data_root().join("AppliedDesktop");
        let _ = fs::create_dir_all(&dir);
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let conv = dir.join(format!("static-converted-{ts}.png"));
        load_oriented_image(target_path).map_err(|e| format!("无法解码图片为静态桌面：{e}"))?
            .save(&conv).map_err(|e| format!("转换桌面图片为 PNG 失败：{e}"))?;
        if let Ok(rd) = fs::read_dir(&dir) {
            for p in rd.flatten().map(|e| e.path()) {
                if p != conv && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("static-converted") && n.ends_with(".png")) {
                    let _ = fs::remove_file(p);
                }
            }
        }
        conv
    } else { return Err("Windows 原生静态桌面壁纸仅支持常见图片格式。".into()); };

    let (w, h) = crate::media::read_image_dimensions(&apply_path);
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Control Panel\Desktop", KEY_SET_VALUE) {
        let _ = key.set_value("TileWallpaper", &"0");
        let _ = key.set_value("WallpaperStyle", &(if w > 0 && h > w { "6" } else { "10" }));
    }
    let full = std::path::absolute(&apply_path).unwrap_or(apply_path);
    let wide: Vec<u16> = full.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated UTF-16 valid for the call.
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }
        .map_err(|e| format!("设置 Windows 桌面壁纸失败：{e}"))
}

fn run_open_wallpaper(exe_path: &Path, project_json_path: &Path) -> Result<(), String> {
    let full_pj = std::path::absolute(project_json_path).unwrap_or_else(|_| project_json_path.to_path_buf()).to_string_lossy().into_owned();
    let monitors = get_active_monitor_indices(exe_path);
    if monitors.len() <= 1 { return dispatch_control_command(exe_path, &["-control".into(), "openWallpaper".into(), "-file".into(), full_pj]); }
    let (mut any_ok, mut last_err) = (false, None);
    for m in monitors {
        match dispatch_control_command(exe_path, &["-control".into(), "openWallpaper".into(), "-file".into(), full_pj.clone(), "-monitor".into(), m.to_string()]) {
            Ok(()) => any_ok = true, Err(e) => last_err = Some(e),
        }
    }
    if !any_ok && let Some(err) = last_err { return Err(err); }
    Ok(())
}

fn dispatch_control_command(exe_path: &Path, args: &[String]) -> Result<(), String> {
    match run_status(exe_path, &os_args(args), exe_path.parent(), Duration::from_secs(3), None) {
        Ok(true) => Ok(()),
        Ok(false) => Err("Wallpaper Engine 拒绝或未能执行应用壁纸命令。".into()),
        Err(e) => Err(format!("调用 Wallpaper Engine 控制命令失败：{e}")),
    }
}

fn get_active_monitor_indices(exe_path: &Path) -> Vec<usize> {
    if unsafe { GetSystemMetrics(SM_CMONITORS) } <= 1 { return Vec::new(); }
    let mut indices = BTreeSet::new();
    walk_we_selected_wallpapers(exe_path, |mk, _| {
        if mk.len() > 7 && mk[..7].eq_ignore_ascii_case("monitor") && let Ok(idx) = mk[7..].parse::<usize>() { indices.insert(idx); }
    });
    indices.into_iter().collect()
}

fn materialize_live_slot(media_path: &Path, title: &str, is_video: bool) -> Result<PathBuf, String> {
    static SLOT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let live_root = local_app_data_root().join("LiveDesktop");
    let seq = SLOT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let slot_dir = live_root.join(format!("slot-{}-{}-{seq}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
    fs::create_dir_all(&slot_dir).map_err(|e| format!("无法创建 LiveDesktop 目录：{e}"))?;
    let ext = media_path.extension().and_then(|e| e.to_str()).map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_else(|| if is_video { ".mp4".into() } else { ".png".into() });
    let media_name = format!("wallpaper{ext}");
    let dst_media = slot_dir.join(&media_name);
    if fs::hard_link(media_path, &dst_media).is_err() {
        // Unlink any pre-existing hardlink before copy so we never truncate the source workshop file.
        let _ = fs::remove_file(&dst_media);
        fs::copy(media_path, &dst_media).map_err(|e| format!("复制壁纸文件失败：{e}"))?;
    }
    let safe_title = if title.trim().is_empty() { "WallPull Desktop" } else { title };
    let pj = if is_video {
        json!({ "file": media_name, "title": safe_title, "type": "video" })
    } else {
        let html = format!("<!doctype html><html><head><meta charset=\"utf-8\"><style>html,body{{margin:0;padding:0;width:100vw;height:100vh;overflow:hidden;background:#000}}img{{display:block;width:100vw;height:100vh;object-fit:cover;user-select:none;-webkit-user-drag:none}}</style></head><body><img src=\"{media_name}\" alt=\"\"/></body></html>");
        fs::write(slot_dir.join("index.html"), html).map_err(|e| e.to_string())?;
        json!({ "file": "index.html", "preview": media_name, "title": safe_title, "type": "web" })
    };
    let pj_path = slot_dir.join("project.json");
    fs::write(&pj_path, serde_json::to_vec_pretty(&pj).unwrap_or_default()).map_err(|e| e.to_string())?;
    cleanup_older_slots(&live_root, &slot_dir);
    Ok(pj_path)
}

fn cleanup_older_slots(live_root: &Path, current_slot: &Path) {
    let Ok(rd) = fs::read_dir(live_root) else { return };
    let mut dirs: Vec<_> = rd.flatten().filter_map(|e| {
        let p = e.path();
        (p.is_dir() && p != current_slot && p.file_name()?.to_str()?.starts_with("slot-"))
            .then(|| (e.metadata().ok().and_then(|m| m.created().ok()).unwrap_or(UNIX_EPOCH), p))
    }).collect();
    dirs.sort_by_key(|(ct, _)| std::cmp::Reverse(*ct));
    for (_, dir) in dirs.into_iter().skip(2) { let _ = fs::remove_dir_all(dir); }
}

fn try_find_running_executable(hint_workshop_dir: Option<&str>) -> Option<PathBuf> {
    let procs = find_process_ids_by_names(WE_PROC_NAMES);
    if procs.is_empty() { return None; }
    for (pid, _) in &procs {
        if let Ok(h) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *pid) } {
            let (mut buf, mut len) = ([0u16; MAX_PATH as usize * 2], (MAX_PATH * 2));
            let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
            unsafe { let _ = CloseHandle(h); }
            if ok.is_ok() && len > 0 {
                let p = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
                if p.is_file() { return Some(p); }
            }
        }
    }
    let mut exe_names: Vec<String> = procs.iter().map(|(_, n)| format!("{n}.exe")).collect();
    for fb in ["wallpaper64.exe", "wallpaper32.exe"] {
        if !exe_names.iter().any(|e| e.eq_ignore_ascii_case(fb)) { exe_names.push(fb.into()); }
    }
    enumerate_fallback_install_dirs(hint_workshop_dir).into_iter()
        .flat_map(|d| exe_names.iter().map(move |e| d.join(e)))
        .find(|p| p.is_file())
}

fn enumerate_fallback_install_dirs(hint_workshop_dir: Option<&str>) -> Vec<PathBuf> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    let mut push_dir = |cand: PathBuf| {
        if cand.is_dir() && seen.insert(cand.to_string_lossy().to_ascii_lowercase()) { out.push(cand); }
    };
    if let Some(hint) = hint_workshop_dir.filter(|s| !s.trim().is_empty()) {
        let mut cur = std::path::absolute(Path::new(hint)).ok();
        while let Some(dir) = cur {
            if dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("steamapps")) {
                push_dir(dir.join("common").join("wallpaper_engine"));
                break;
            }
            cur = dir.parent().map(Path::to_path_buf);
        }
    }
    for lib in discover_steam_library_roots() { push_dir(lib.join("steamapps").join("common").join("wallpaper_engine")); }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") { push_dir(PathBuf::from(pf86).join("Steam").join("steamapps").join("common").join("wallpaper_engine")); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_scene_never_falls_through_to_static_wallpaper_api() {
        let scene_item = WallpaperItem {
            id: "123".into(), workshop_id: "123".into(), title: "2D Scene".into(), item_type: "image".into(),
            preview_path: String::new(), source_path: "nonexistent.png".into(), workshop_directory: r"C:\nonexistent\123".into(),
            original_type: "scene".into(), resolution: None, duration: None, file_size: 0, asset_paths: None,
            has_preview: false, preview_video_path: None, folder_size: 0, audio_paths: None, color_bucket: None, visual_fingerprint: None, subscribed_at: 0,
        };
        let err = apply_wallpaper_item_with_engine(&scene_item, None, |_, _| None).unwrap_err();
        assert!(err.contains("已阻止静态桌面覆盖"), "unexpected err: {err}");
    }
}
