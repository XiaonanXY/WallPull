use crate::models::{
    AppSettings, CpuInfo, GpuAdapterInfo, TrustedLanPeer, canonical_path_key, clean_path_str,
    default_export_directory, is_metadata_reparse, is_reparse_point,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::thread::JoinHandle;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDrives, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    MoveFileExW,
};
use windows::core::PCWSTR;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

static SETTINGS_RAND_SEQ: AtomicU64 = AtomicU64::new(1);
static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);
static CUSTOM_CACHE_ROOT: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();
const WALLPAPER_ENGINE_APP_ID: &str = "431960";
const DISPLAY_CLASS_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(
        h_algorithm: *mut core::ffi::c_void,
        pb_buffer: *mut u8,
        cb_buffer: u32,
        dw_flags: u32,
    ) -> i32;
}

pub fn fill_os_random(buf: &mut [u8]) -> bool {
    let Ok(len) = u32::try_from(buf.len()) else {
        return false;
    };
    // SAFETY: `buf.as_mut_ptr()` is valid for `len` writable bytes; system RNG needs no handle.
    unsafe { BCryptGenRandom(core::ptr::null_mut(), buf.as_mut_ptr(), len, 0x0000_0002) == 0 }
}

pub fn next_entropy_bytes() -> [u8; 32] {
    let mut out = [0u8; 32];
    if fill_os_random(&mut out) {
        return out;
    }
    let seq = SETTINGS_RAND_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut h = Sha256::new();
    h.update(std::process::id().to_le_bytes());
    h.update(seq.to_le_bytes());
    h.update(nanos.to_le_bytes());
    h.update(((&seq as *const u64) as usize).to_le_bytes());
    h.finalize().into()
}

pub fn generate_lan_device_id() -> String {
    hex::encode(&next_entropy_bytes()[..16])
}

pub fn generate_lan_pair_pin() -> String {
    let b = next_entropy_bytes();
    format!("{:04}", u32::from_le_bytes([b[0], b[1], b[2], b[3]]) % 10000)
}

pub fn is_valid_pair_pin(pin: &str) -> bool {
    let t = pin.trim();
    t.len() == 4 && t.bytes().all(|b| b.is_ascii_digit())
}

pub fn local_app_data_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
                .unwrap_or_else(std::env::temp_dir)
        })
        .join("WallpaperVault")
}

pub fn default_cache_root() -> PathBuf {
    local_app_data_root().join("Cache")
}

pub fn imported_wallpapers_root() -> PathBuf {
    local_app_data_root().join("ImportedWallpapers")
}

pub fn settings_file_path() -> PathBuf {
    local_app_data_root().join("settings.json")
}

pub fn set_custom_cache_override(path: Option<&str>) {
    if let Ok(mut g) = CUSTOM_CACHE_ROOT.get_or_init(|| RwLock::new(None)).write() {
        *g = trim_opt_path(path).map(PathBuf::from);
    }
}

pub fn cache_root() -> PathBuf {
    if let Some(cell) = CUSTOM_CACHE_ROOT.get()
        && let Ok(g) = cell.read()
        && let Some(c) = g.as_ref()
    {
        return c.clone();
    }
    default_cache_root()
}

pub fn preferred_tools_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let portable = dir.join("Tools");
        if portable.join("ffmpeg.exe").is_file() || portable.join("ffprobe.exe").is_file() {
            return portable;
        }
    }
    local_app_data_root().join("Tools")
}

pub fn append_managed_roots(mut roots: Vec<String>) -> Vec<String> {
    let managed = clean_path_str(&imported_wallpapers_root());
    let key = canonical_path_key(&managed);
    if Path::new(&managed).is_dir() && !roots.iter().any(|r| canonical_path_key(r) == key) {
        roots.push(managed);
    }
    roots
}

pub fn load_settings_from(path: &Path) -> AppSettings {
    let Ok(bytes) = fs::read(path) else {
        return sanitize_settings(AppSettings::default());
    };
    match serde_json::from_slice::<AppSettings>(&bytes) {
        Ok(parsed) => sanitize_settings(parsed),
        Err(_) => {
            if !bytes.is_empty()
                && let Some(parent) = path.parent()
            {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("settings.json");
                let backup = parent.join(format!("{fname}.bad.{ts}"));
                if fs::rename(path, &backup).is_err() {
                    let _ = fs::write(&backup, &bytes);
                }
            }
            sanitize_settings(AppSettings::default())
        }
    }
}

pub fn replace_file_with_retry(tmp: &Path, dest: &Path) -> Result<(), String> {
    let src_w: Vec<u16> = OsStr::new(tmp).encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = OsStr::new(dest).encode_wide().chain(Some(0)).collect();
    let mut last_err = String::new();
    for attempt in 0..4u64 {
        // SAFETY: both pointers are NUL-terminated UTF-16 slices live for the call.
        match unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(25 * (attempt + 1)));
                }
            }
        }
    }
    Err(last_err)
}

pub fn atomic_write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "目标文件目录无效。".to_string())?;
    fs::create_dir_all(dir).map_err(|e| format!("无法创建目标目录：{e}"))?;
    let base = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(
        ".{base}.{}.{}.tmp",
        std::process::id(),
        ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    {
        let mut f = File::create(&tmp).map_err(|e| format!("创建临时文件失败：{e}"))?;
        f.write_all(data)
            .and_then(|_| f.sync_all())
            .map_err(|e| {
                let _ = fs::remove_file(&tmp);
                format!("写入临时文件失败：{e}")
            })?;
    }
    replace_file_with_retry(&tmp, path).map_err(|last_err| {
        let _ = fs::remove_file(&tmp);
        format!("原子替换文件失败：{last_err}")
    })
}

/// Atomically replaces `dest` with `tmp` via `MoveFileExW`, falling back to copy across volumes.
#[allow(dead_code)]
pub fn atomic_commit_file(tmp: &Path, dest: &Path) -> Result<(), String> {
    replace_file_with_retry(tmp, dest).or_else(|last_err| {
        fs::copy(tmp, dest)
            .map(|_| {
                let _ = fs::remove_file(tmp);
            })
            .map_err(|e| format!("保存目标文件失败（{last_err} / {e}）"))
    })
}

pub fn save_settings_to(path: &Path, settings: &AppSettings) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(settings).map_err(|e| format!("序列化设置失败：{e}"))?;
    atomic_write_file(path, &json).map_err(|e| format!("保存设置失败：{e}"))
}

#[derive(Default)]
struct SaverState {
    pending: Option<AppSettings>,
    writing: bool,
    stop: bool,
}

/// Coalescing background settings persistence worker so UI interactions never stall on `sync_all()`.
pub struct SettingsSaver {
    shared: Arc<(Mutex<SaverState>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl SettingsSaver {
    pub fn new(path: PathBuf, on_error: Option<Arc<dyn Fn(String) + Send + Sync>>) -> Self {
        let shared = Arc::new((Mutex::new(SaverState::default()), Condvar::new()));
        let bg = shared.clone();
        let handle = std::thread::Builder::new()
            .name("wallpull-settings-saver".into())
            .spawn(move || {
                let (lock, cv) = &*bg;
                loop {
                    let next = {
                        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while g.pending.is_none() && !g.stop {
                            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                        }
                        if let Some(s) = g.pending.take() {
                            g.writing = true;
                            Some(s)
                        } else if g.stop {
                            break;
                        } else {
                            None
                        }
                    };
                    if let Some(s) = next {
                        if let Err(err) = save_settings_to(&path, &s)
                            && let Some(cb) = &on_error
                        {
                            cb(err);
                        }
                        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                        g.writing = false;
                        cv.notify_all();
                    }
                }
            })
            .ok();
        Self {
            shared,
            worker: Mutex::new(handle),
        }
    }

    pub fn enqueue(&self, settings: AppSettings) {
        let mut g = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        g.pending = Some(settings);
        self.shared.1.notify_one();
    }

    pub fn flush(&self) {
        let mut g = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        while g.pending.is_some() || g.writing {
            g = self.shared.1.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for SettingsSaver {
    fn drop(&mut self) {
        {
            let mut g = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
            g.stop = true;
            self.shared.1.notify_all();
        }
        if let Some(h) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
    }
}

fn pick_enum(val: String, allowed: &[&str], fallback: &str) -> String {
    if allowed.contains(&val.as_str()) {
        val
    } else {
        fallback.to_string()
    }
}

fn trim_opt_path(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_path_str)
}

pub fn sanitize_settings(u: AppSettings) -> AppSettings {
    let (mut fav_seen, mut hidden_seen, mut seen_fp) =
        (HashSet::new(), HashSet::new(), HashSet::new());
    let favorite_ids = u
        .favorite_ids
        .into_iter()
        .filter(|id| !id.trim().is_empty() && fav_seen.insert(id.clone()))
        .collect();
    let hidden_ids = u
        .hidden_ids
        .into_iter()
        .filter(|id| !id.trim().is_empty() && hidden_seen.insert(id.clone()))
        .collect();
    let custom_titles = u
        .custom_titles
        .into_iter()
        .filter_map(|(k, v)| {
            let key = k.trim().to_string();
            let val: String = v.trim().chars().take(120).collect();
            (!key.is_empty() && !val.is_empty()).then_some((key, val))
        })
        .collect();
    let localsend_trusted_peers = u
        .localsend_trusted_peers
        .into_iter()
        .filter_map(|p| {
            let fp = p.fingerprint.trim().to_string();
            (!fp.is_empty() && !p.incoming_token.trim().is_empty() && seen_fp.insert(fp.clone()))
                .then(|| TrustedLanPeer {
                    fingerprint: fp,
                    alias: p.alias.trim().chars().take(48).collect(),
                    incoming_token: p.incoming_token.trim().into(),
                    outgoing_token: p.outgoing_token.trim().into(),
                    last_ip: p.last_ip.trim().into(),
                    last_port: p.last_port,
                })
        })
        .collect();
    let dev_id = u.localsend_device_id.trim();
    let localsend_device_id = if dev_id.len() >= 16
        && dev_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        dev_id.to_string()
    } else {
        generate_lan_device_id()
    };
    let pin = u.localsend_pair_pin.trim();
    let alias = u.localsend_alias.trim();
    let boss_shortcut = u.boss_key_shortcut.trim();

    AppSettings {
        workshop_root: trim_opt_path(u.workshop_root.as_deref()),
        export_directory: trim_opt_path(Some(&u.export_directory))
            .unwrap_or_else(default_export_directory),
        auto_scan: u.auto_scan,
        parse_scenes: true,
        high_quality_video_previews: true,
        hover_video_preview: u.hover_video_preview,
        card_mode: pick_enum(u.card_mode, &["magnet", "tilt"], "tilt"),
        card_drag_mode: pick_enum(u.card_drag_mode, &["spline", "slingshot"], "spline"),
        spark_size_percent: u.spark_size_percent.clamp(0, 200),
        spark_color: if is_hex_color(&u.spark_color) {
            u.spark_color
        } else {
            "#7c3aed".into()
        },
        selection_border_mode: pick_enum(u.selection_border_mode, &["snake", "orbit"], "snake"),
        hardware_acceleration_mode: pick_enum(u.hardware_acceleration_mode, &["cpu", "gpu"], "gpu"),
        theme_mode: pick_enum(u.theme_mode, &["dark", "light"], "light"),
        navigation_style: pick_enum(u.navigation_style, &["island", "drawer"], "island"),
        toolbox_layout: pick_enum(u.toolbox_layout, &["sidebar", "bento", "dual"], "sidebar"),
        close_to_tray: u.close_to_tray,
        boss_key_enabled: u.boss_key_enabled,
        boss_key_shortcut: if boss_shortcut.is_empty() {
            "Ctrl+Alt+B".to_string()
        } else {
            boss_shortcut.chars().take(48).collect()
        },
        boss_key_hide_window: u.boss_key_hide_window,
        show_archived_badge: u.show_archived_badge,
        favorite_ids,
        localsend_enabled: u.localsend_enabled,
        localsend_alias: if alias.is_empty() {
            "WallPull PC".into()
        } else {
            alias.chars().take(48).collect()
        },
        media_filter: pick_enum(u.media_filter, &["all", "image", "video", "favorite"], "all"),
        spec_filter: pick_enum(
            u.spec_filter,
            &["all", "4k", "landscape", "portrait", "audio", "layered"],
            "all",
        ),
        rating_filter: pick_enum(u.rating_filter, &["all", "everyone", "mature"], "all"),
        sort_by: pick_enum(
            u.sort_by,
            &["default", "size", "resolution", "title", "subscribed-asc", "subscribed-desc"],
            "default",
        ),
        color_filter: u
            .color_filter
            .filter(|c| matches!(c.as_str(), "dark" | "light" | "blue" | "purple" | "green" | "warm")),
        localsend_device_id,
        localsend_pair_pin: if is_valid_pair_pin(pin) {
            pin.to_string()
        } else {
            generate_lan_pair_pin()
        },
        localsend_trusted_peers,
        custom_ffmpeg_path: trim_opt_path(u.custom_ffmpeg_path.as_deref()),
        custom_cache_directory: trim_opt_path(u.custom_cache_directory.as_deref()),
        gallery_card_layout: pick_enum(
            u.gallery_card_layout,
            &["square", "widescreen", "adaptive"],
            "square",
        ),
        gallery_2d_preview_mode: pick_enum(
            u.gallery_2d_preview_mode,
            &["all", "hover", "detail"],
            "all",
        ),
        enable_2d_live_render: u.enable_2d_live_render,
        custom_titles,
        hidden_ids,
    }
}

pub fn normalize_path_str(input: &str) -> String {
    clean_path_str(Path::new(input))
}

pub fn is_hex_color(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 7 && b[0] == b'#' && b[1..].iter().all(|c| c.is_ascii_hexdigit())
}

/// Zero-extra-syscall reparse-safe iterative walker (Windows `DirEntry::metadata` reads `WIN32_FIND_DATA`).
pub fn walk_dir_files<F: FnMut(PathBuf, Metadata)>(dir: &Path, max_depth: u32, mut on_file: F) {
    let mut stack = vec![(dir.to_path_buf(), 0u32)];
    while let Some((cur, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if is_metadata_reparse(&meta) {
                continue;
            }
            if meta.is_dir() {
                if depth < max_depth {
                    stack.push((entry.path(), depth + 1));
                }
            } else if meta.is_file() {
                on_file(entry.path(), meta);
            }
        }
    }
}

pub fn calculate_cache_size_bytes() -> i64 {
    let r = cache_root();
    if r.exists() {
        calculate_directory_bytes(&r) as i64
    } else {
        0
    }
}

pub fn calculate_directory_bytes(dir: &Path) -> u64 {
    let mut t = 0u64;
    walk_dir_files(dir, 16, |_, m| t = t.saturating_add(m.len()));
    t
}

pub fn clear_media_cache() -> (f64, i64) {
    clear_media_cache_at(&cache_root())
}

pub fn clear_media_cache_at(root: &Path) -> (f64, i64) {
    let before = if root.exists() {
        calculate_directory_bytes(root) as i64
    } else {
        0
    };
    for sub in [
        "scenes",
        "scene-live-posters",
        "scene-card-clips",
        "upscaled",
        "scene_recordings",
        "frame-captures",
        "layer-studio",
        "drag-staging",
        "clipboard-staging",
        "video-previews",
        "video-clips",
        "previews",
        "lan_ios_mp4_v2",
        "lan_preview_mp4_v3",
        "lan-audio",
        "lan-thumbs-v2",
        "localsend-tmp",
    ] {
        let d = root.join(sub);
        if d.exists() && !is_reparse_point(&d) {
            remove_dir_contents(&d, 0);
        }
    }
    for legacy in ["scene-clips", "scene-streams", "lan-thumbs"] {
        let d = root.join(legacy);
        if d.exists() && !is_reparse_point(&d) {
            let _ = fs::remove_dir_all(&d);
        }
    }
    let _ = fs::remove_file(root.join("wallpaper-catalog.json"));
    let after = if root.exists() {
        calculate_directory_bytes(root) as i64
    } else {
        0
    };
    (((before - after).max(0) as f64) / (1024.0 * 1024.0), after)
}

fn remove_dir_contents(dir: &Path, depth: u32) {
    if depth > 16 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_metadata_reparse(&meta) {
            continue;
        }
        if meta.is_dir() {
            remove_dir_contents(&path, depth + 1);
            let _ = fs::remove_dir(&path);
        } else if meta.is_file() {
            let _ = fs::remove_file(&path);
        }
    }
}

pub fn sync_windows_gpu_preference(prefer_high_perf: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe_str = clean_path_str(&exe);
    if exe_str.is_empty() { return; }
    const GPU_PREF_KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
    let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(GPU_PREF_KEY) else { return };
    let existing: Option<String> = key.get_value(&exe_str).ok();
    if prefer_high_perf {
        if existing.as_deref() != Some("GpuPreference=2;") {
            let _ = key.set_value(&exe_str, &"GpuPreference=2;");
        }
    } else if existing.as_deref() == Some("GpuPreference=2;") {
        let _ = key.delete_value(&exe_str);
    }
}

pub fn get_gpu_adapters() -> Vec<GpuAdapterInfo> {
    const VIRTUAL_KW: &[&str] = &[
        "virtual",
        "basic render",
        "gameviewer",
        "parsec",
        "indirect",
        "mirror",
        "remote",
        "sunshine",
    ];
    let (mut adapters, mut seen) = (Vec::new(), HashSet::new());
    let Ok(class_key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(DISPLAY_CLASS_KEY) else {
        return adapters;
    };
    for sub in class_key.enum_keys().flatten() {
        if sub.len() != 4 || !sub.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(key) = class_key.open_subkey(&sub) else {
            continue;
        };
        let Ok(desc): Result<String, _> = key.get_value("DriverDesc") else {
            continue;
        };
        let (trimmed, lower) = (desc.trim(), desc.trim().to_ascii_lowercase());
        if trimmed.is_empty()
            || VIRTUAL_KW.iter().any(|kw| lower.contains(kw))
            || !seen.insert(lower)
        {
            continue;
        }
        adapters.push(GpuAdapterInfo {
            name: trimmed.to_string(),
            memory_bytes: read_adapter_memory_bytes(&key),
        });
    }
    adapters.sort_by_key(|a| std::cmp::Reverse(a.memory_bytes));
    adapters.truncate(1);
    adapters
}

/// Normalizes a raw CPU brand string while retaining the official vendor/family prefix
/// (e.g. "AMD Ryzen 7 9800X3D", "Intel Core i7-13700K", "Intel Core Ultra 7 265K").
pub fn clean_cpu_display_name(raw: &str) -> String {
    let mut s = raw
        .replace("(R)", "")
        .replace("(r)", "")
        .replace("(TM)", "")
        .replace("(tm)", "")
        .replace(['\u{00AE}', '\u{2122}'], "");
    for cut in [" with ", " w/ ", " @ "] {
        if let Some(idx) = s.to_ascii_lowercase().find(cut) {
            s.truncate(idx);
        }
    }
    let tokens: Vec<&str> = s.split_whitespace().collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        let tl = t.to_ascii_lowercase();
        // Skip "12th Gen", "13th Gen", etc.
        if (tl.ends_with("th") || tl.ends_with("st") || tl.ends_with("nd") || tl.ends_with("rd"))
            && tl[..tl.len() - 2].bytes().all(|b| b.is_ascii_digit())
            && tokens
                .get(i + 1)
                .is_some_and(|n| n.eq_ignore_ascii_case("gen"))
        {
            i += 2;
            continue;
        }
        // Skip "8-Core", "16-Core", "Processor", "CPU", "APU", "Mobile"
        if tl == "processor"
            || tl == "cpu"
            || tl == "apu"
            || tl.ends_with("-core")
            || tl == "core-processor"
        {
            i += 1;
            continue;
        }
        if tl == "radeon" || tl == "vega" || tl == "graphics" {
            break;
        }
        out.push(t);
        i += 1;
    }
    out.join(" ").trim().to_string()
}

fn count_physical_cpu_cores() -> u32 {
    use windows::Win32::System::SystemInformation::{
        GetLogicalProcessorInformation, RelationProcessorCore,
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
    };
    let mut len = 0u32;
    // SAFETY: Passing None queries the required buffer size without writing memory.
    let _ = unsafe { GetLogicalProcessorInformation(None, &mut len) };
    if len == 0 {
        return 0;
    }
    let elem = std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    let count = (len as usize).div_ceil(elem);
    let mut buf = vec![SYSTEM_LOGICAL_PROCESSOR_INFORMATION::default(); count];
    // SAFETY: `buf` is allocated for at least `len` bytes matching `SYSTEM_LOGICAL_PROCESSOR_INFORMATION`.
    if unsafe { GetLogicalProcessorInformation(Some(buf.as_mut_ptr()), &mut len) }.is_err() {
        return 0;
    }
    let filled = (len as usize) / elem;
    buf[..filled]
        .iter()
        .filter(|info| info.Relationship == RelationProcessorCore)
        .count() as u32
}

pub fn get_cpu_info() -> Option<CpuInfo> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .ok()?;
    let raw: String = key.get_value("ProcessorNameString").ok()?;
    let name = clean_cpu_display_name(&raw);
    if name.is_empty() {
        return None;
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(0);
    let cores = count_physical_cpu_cores();
    Some(CpuInfo {
        name,
        cores,
        threads,
    })
}

fn read_adapter_memory_bytes(key: &RegKey) -> i64 {
    if let Ok(qw) = key.get_value::<u64, _>("HardwareInformation.qwMemorySize")
        && qw > 0
    {
        return qw.min(i64::MAX as u64) as i64;
    }
    if let Ok(dw) = key.get_value::<u32, _>("HardwareInformation.MemorySize")
        && dw > 0
    {
        return dw as i64;
    }
    if let Ok(val) = key.get_raw_value("HardwareInformation.MemorySize") {
        if let Ok(arr) = val.bytes.get(..8).unwrap_or(&[]).try_into() {
            let v = u64::from_le_bytes(arr);
            if v > 0 {
                return v.min(i64::MAX as u64) as i64;
            }
        } else if let Ok(arr) = val.bytes.get(..4).unwrap_or(&[]).try_into() {
            let v = u32::from_le_bytes(arr);
            if v > 0 {
                return v as i64;
            }
        }
    }
    0
}

fn extract_vdf_library_paths(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = content;
    while let Some(q) = rest.find('"') {
        let after_q = &rest[q + 1..];
        if after_q.len() >= 5
            && after_q.is_char_boundary(5)
            && after_q[..5].eq_ignore_ascii_case("path\"")
        {
            let after_key = &after_q[5..];
            let trimmed = after_key.trim_start();
            if trimmed.len() < after_key.len()
                && let Some(val_start) = trimmed.strip_prefix('"')
                && let Some(end_q) = val_start.find('"')
            {
                if end_q > 0 {
                    out.push(val_start[..end_q].to_string());
                }
                rest = &val_start[end_q + 1..];
                continue;
            }
        }
        rest = after_q;
    }
    out
}

#[allow(dead_code)]
pub fn discover_steam_library_roots() -> Vec<PathBuf> {
    collect_steam_library_roots(None)
}

fn collect_steam_library_roots(seed_roots: Option<&[PathBuf]>) -> Vec<PathBuf> {
    let (mut lib_roots, mut seen) = (Vec::new(), HashSet::new());
    for root in seed_roots.map(|s| s.to_vec()).unwrap_or_else(discover_steam_roots) {
        add_dir_if_valid(&mut lib_roots, &mut seen, &root);
        if let Ok(content) = fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
            for raw_path in extract_vdf_library_paths(&content) {
                add_dir_if_valid(
                    &mut lib_roots,
                    &mut seen,
                    Path::new(&raw_path.replace(r"\\", r"\")),
                );
            }
        }
    }
    lib_roots
}

pub fn locate_workshop_roots(seed_roots: Option<&[PathBuf]>) -> Vec<String> {
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for lib in collect_steam_library_roots(seed_roots) {
        let ws = lib
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID);
        if ws.is_dir() {
            let s = ws.to_string_lossy().into_owned();
            if seen.insert(s.to_ascii_lowercase()) {
                out.push(s);
            }
        }
    }
    out.sort_by_key(|a| a.to_ascii_lowercase());
    out
}

pub fn resolve_configured_workshop_roots(configured: Option<&str>) -> Vec<String> {
    let Some(raw) = configured.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let full = Path::new(raw);
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for cand in [
        full.to_path_buf(),
        full.join("steamapps")
            .join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID),
        full.join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID),
    ] {
        if cand.is_dir()
            && cand
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(WALLPAPER_ENGINE_APP_ID))
        {
            let norm = std::path::absolute(&cand)
                .unwrap_or(cand)
                .to_string_lossy()
                .into_owned();
            if seen.insert(norm.to_ascii_lowercase()) {
                out.push(norm);
            }
        }
    }
    out
}

fn discover_steam_roots() -> Vec<PathBuf> {
    let (mut roots, mut seen) = (Vec::new(), HashSet::new());
    if let Ok(hk) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam")
        && let Ok(p) = hk.get_value::<String, _>("SteamPath")
    {
        add_dir_if_valid(&mut roots, &mut seen, Path::new(&p));
    }
    for kp in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
        if let Ok(hk) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(kp)
            && let Ok(p) = hk.get_value::<String, _>("InstallPath")
        {
            add_dir_if_valid(&mut roots, &mut seen, Path::new(&p));
        }
    }
    let drives = fixed_drive_roots();
    for drive in &drives {
        for rel in [
            "Steam",
            "SteamLibrary",
            r"Program Files (x86)\Steam",
            r"Program Files\Steam",
            r"Games\Steam",
            r"Games\SteamLibrary",
        ] {
            add_dir_if_valid(&mut roots, &mut seen, &drive.join(rel));
        }
    }
    if roots.is_empty() {
        for drive in drives {
            if let Ok(rd) = fs::read_dir(&drive) {
                for top in rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
                    if top
                        .join("steamapps")
                        .join("workshop")
                        .join("content")
                        .join(WALLPAPER_ENGINE_APP_ID)
                        .is_dir()
                        || top.join("steamapps").join("libraryfolders.vdf").is_file()
                    {
                        add_dir_if_valid(&mut roots, &mut seen, &top);
                    }
                }
            }
        }
    }
    roots
}

pub fn fixed_drive_roots() -> Vec<PathBuf> {
    // SAFETY: GetLogicalDrives takes no pointers and returns a 26-bit drive bitmask.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter_map(|i| {
            if (mask & (1u32 << i)) == 0 {
                return None;
            }
            let root_str = format!("{}:\\", (b'A' + i) as char);
            let wide: Vec<u16> = root_str.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `wide` is NUL-terminated UTF-16.
            (unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } == 3)
                .then(|| PathBuf::from(root_str))
                .filter(|p| p.exists())
        })
        .collect()
}

fn add_dir_if_valid(roots: &mut Vec<PathBuf>, seen: &mut HashSet<String>, path: &Path) {
    if !path.is_dir() {
        return;
    }
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if seen.insert(
        abs.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase(),
    ) {
        roots.push(abs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_filter_preferences_across_restart() {
        let tmp = std::env::temp_dir().join(format!("wp_settings_persist_{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let s = AppSettings {
            rating_filter: "everyone".into(),
            spec_filter: "4k".into(),
            sort_by: "resolution".into(),
            media_filter: "image".into(),
            color_filter: Some("blue".into()),
            ..AppSettings::default()
        };
        save_settings_to(&tmp, &s).unwrap();
        let l = load_settings_from(&tmp);
        assert_eq!(
            (&l.rating_filter[..], &l.spec_filter[..], &l.sort_by[..], &l.media_filter[..], l.color_filter.as_deref()),
            ("everyone", "4k", "resolution", "image", Some("blue"))
        );
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn corrupt_settings_json_is_backed_up_to_bad_file() {
        let dir = std::env::temp_dir().join(format!("wp_settings_bad_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("settings.json");
        fs::write(&cfg, b"{broken json").unwrap();
        assert!(is_valid_pair_pin(&load_settings_from(&cfg).localsend_pair_pin));
        assert_eq!(
            fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains("settings.json.bad."))
                .count(),
            1
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_managed_roots_adds_directory_without_duplicates() {
        let managed = imported_wallpapers_root();
        let _ = fs::create_dir_all(&managed);
        let mstr = clean_path_str(&managed);
        let first = append_managed_roots(vec![r"C:\Temp\Workshop".into()]);
        assert!(first.iter().any(|p| p.eq_ignore_ascii_case(&mstr)));
        assert_eq!(
            append_managed_roots(first)
                .iter()
                .filter(|p| p.eq_ignore_ascii_case(&mstr))
                .count(),
            1
        );
    }

    #[test]
    fn sanitize_and_persist_v104_gallery_layout_and_ffmpeg_path() {
        let cleaned = sanitize_settings(AppSettings {
            gallery_card_layout: "portrait".into(),
            gallery_2d_preview_mode: "bogus".into(),
            custom_ffmpeg_path: Some("   ".into()),
            card_drag_mode: "slingshot".into(),
            spark_size_percent: 999,
            ..AppSettings::default()
        });
        assert_eq!(
            (
                cleaned.gallery_card_layout.as_str(),
                cleaned.gallery_2d_preview_mode.as_str(),
                cleaned.custom_ffmpeg_path,
                cleaned.card_drag_mode.as_str(),
                cleaned.spark_size_percent,
            ),
            ("square", "all", None, "slingshot", 200)
        );
        let tmp = std::env::temp_dir().join(format!("wp_settings_v104_{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp);
        save_settings_to(
            &tmp,
            &AppSettings {
                gallery_card_layout: "adaptive".into(),
                custom_ffmpeg_path: Some(r"C:\Tools\ffmpeg.exe".into()),
                ..AppSettings::default()
            },
        )
        .unwrap();
        let l = load_settings_from(&tmp);
        assert_eq!(
            (l.gallery_card_layout.as_str(), l.custom_ffmpeg_path.as_deref()),
            ("adaptive", Some(r"C:\Tools\ffmpeg.exe"))
        );
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn settings_saver_coalesces_and_flushes_latest_state() {
        let tmp = std::env::temp_dir().join(format!("wp_settings_saver_{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let saver = SettingsSaver::new(tmp.clone(), None);
        for i in 0..8 {
            saver.enqueue(AppSettings {
                localsend_alias: format!("Alias-{i}"),
                ..AppSettings::default()
            });
        }
        saver.flush();
        assert_eq!(load_settings_from(&tmp).localsend_alias, "Alias-7");
        drop(saver);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn legacy_gallery_live_scene_mode_hover_is_ignored_and_defaults_to_all() {
        let legacy = sanitize_settings(
            serde_json::from_str::<AppSettings>(r#"{"galleryLiveSceneMode":"hover"}"#).unwrap(),
        );
        assert_eq!(legacy.gallery_2d_preview_mode, "all");
        let explicit_hover = sanitize_settings(
            serde_json::from_str::<AppSettings>(r#"{"gallery2dPreviewMode":"hover"}"#).unwrap(),
        );
        assert_eq!(explicit_hover.gallery_2d_preview_mode, "hover");
        let invalid = sanitize_settings(
            serde_json::from_str::<AppSettings>(r#"{"gallery2dPreviewMode":"bogus"}"#).unwrap(),
        );
        assert_eq!(invalid.gallery_2d_preview_mode, "all");
    }

    #[test]
    fn extract_vdf_library_paths_parses_case_insensitive_entries() {
        let vdf = r#""libraryfolders" { "0" { "path" "C:\\Program Files\\Steam" } "1" { "PATH"   "D:\\SteamLibrary" "other" "ignored" } "2" { "path" "" } }"#;
        assert_eq!(
            extract_vdf_library_paths(vdf),
            vec![r"C:\\Program Files\\Steam".to_string(), r"D:\\SteamLibrary".to_string()]
        );
    }

    #[test]
    fn clean_cpu_display_name_keeps_official_prefix_and_strips_noise() {
        assert_eq!(
            clean_cpu_display_name("AMD Ryzen 7 9800X3D 8-Core Processor           "),
            "AMD Ryzen 7 9800X3D"
        );
        assert_eq!(
            clean_cpu_display_name("13th Gen Intel(R) Core(TM) i7-13700K"),
            "Intel Core i7-13700K"
        );
        assert_eq!(
            clean_cpu_display_name("Intel(R) Core(TM) Ultra 7 265K"),
            "Intel Core Ultra 7 265K"
        );
        assert_eq!(
            clean_cpu_display_name("AMD Ryzen 7 7840H w/ Radeon 780M Graphics"),
            "AMD Ryzen 7 7840H"
        );
        assert_eq!(
            clean_cpu_display_name("Intel(R) Xeon(R) CPU E5-2680 v4 @ 2.40GHz"),
            "Intel Xeon E5-2680 v4"
        );
    }
}
