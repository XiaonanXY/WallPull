use crate::models::{AppSettings, GpuAdapterInfo, TrustedLanPeer, default_export_directory};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::sync::atomic::{AtomicU64, Ordering};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDrives, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    MoveFileExW,
};
use windows::core::PCWSTR;

static SETTINGS_RAND_SEQ: AtomicU64 = AtomicU64::new(1);
static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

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
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let Ok(len) = u32::try_from(buf.len()) else {
        return false;
    };
    let status = unsafe {
        BCryptGenRandom(
            core::ptr::null_mut(),
            buf.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    status == 0
}

pub fn next_entropy_bytes() -> [u8; 32] {
    let mut out = [0u8; 32];
    if fill_os_random(&mut out) {
        return out;
    }
    let seq = SETTINGS_RAND_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(nanos.to_le_bytes());
    let ptr_addr = (&seq as *const u64) as usize;
    hasher.update(ptr_addr.to_le_bytes());
    hasher.finalize().into()
}

pub fn generate_lan_device_id() -> String {
    hex::encode(&next_entropy_bytes()[..16])
}

pub fn generate_lan_pair_pin() -> String {
    let b = next_entropy_bytes();
    let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) % 10000;
    format!("{v:04}")
}

pub fn is_valid_pair_pin(pin: &str) -> bool {
    let t = pin.trim();
    t.len() == 4 && t.bytes().all(|b| b.is_ascii_digit())
}

const WALLPAPER_ENGINE_APP_ID: &str = "431960";
const DISPLAY_CLASS_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

pub fn local_app_data_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
                .unwrap_or_else(std::env::temp_dir)
        });
    base.join("WallpaperVault")
}

static CUSTOM_CACHE_ROOT: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

pub fn default_cache_root() -> PathBuf {
    local_app_data_root().join("Cache")
}

pub fn set_custom_cache_override(path: Option<&str>) {
    let normalized = path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| PathBuf::from(normalize_path_str(s)));
    let cell = CUSTOM_CACHE_ROOT.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = cell.write() {
        *guard = normalized;
    }
}

pub fn cache_root() -> PathBuf {
    if let Some(cell) = CUSTOM_CACHE_ROOT.get() {
        if let Ok(guard) = cell.read() {
            if let Some(custom) = guard.as_ref() {
                return custom.clone();
            }
        }
    }
    default_cache_root()
}

pub fn imported_wallpapers_root() -> PathBuf {
    local_app_data_root().join("ImportedWallpapers")
}

pub fn preferred_tools_dir() -> PathBuf {
    if let Ok(cur_exe) = std::env::current_exe() {
        if let Some(dir) = cur_exe.parent() {
            let bundled = dir.join("Tools");
            if bundled.is_dir() {
                return bundled;
            }
            if dir.is_dir() {
                return dir.join("Tools");
            }
        }
    }
    local_app_data_root().join("Tools")
}

pub fn append_managed_roots(mut roots: Vec<String>) -> Vec<String> {
    let managed = crate::models::clean_path_str(&imported_wallpapers_root());
    let managed_norm = managed.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    if Path::new(&managed).is_dir()
        && !roots.iter().any(|r| {
            crate::models::clean_path_str(Path::new(r))
                .trim_end_matches(['\\', '/'])
                .eq_ignore_ascii_case(&managed_norm)
        })
    {
        roots.push(managed);
    }
    roots
}

pub fn settings_file_path() -> PathBuf {
    local_app_data_root().join("settings.json")
}

pub fn load_settings_from(path: &Path) -> AppSettings {
    let Ok(bytes) = fs::read(path) else {
        return sanitize_settings(AppSettings::default());
    };
    match serde_json::from_slice::<AppSettings>(&bytes) {
        Ok(parsed) => sanitize_settings(parsed),
        Err(_) => {
            if !bytes.is_empty() {
                if let Some(parent) = path.parent() {
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("settings.json");
                    let backup = parent.join(format!("{fname}.bad.{ts}"));
                    if fs::rename(path, &backup).is_err() {
                        let _ = fs::write(&backup, &bytes);
                    }
                }
            }
            sanitize_settings(AppSettings::default())
        }
    }
}

pub fn atomic_write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "目标文件目录无效。".to_string())?;
    fs::create_dir_all(dir).map_err(|e| format!("无法创建目标目录：{e}"))?;

    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!(".{base_name}.{}.{seq}.tmp", std::process::id()));
    {
        let mut f = File::create(&tmp_path).map_err(|e| format!("创建临时文件失败：{e}"))?;
        f.write_all(data)
            .and_then(|_| f.sync_all())
            .map_err(|e| {
                let _ = fs::remove_file(&tmp_path);
                format!("写入临时文件失败：{e}")
            })?;
    }

    let src_wide: Vec<u16> = OsStr::new(&tmp_path).encode_wide().chain(Some(0)).collect();
    let dst_wide: Vec<u16> = OsStr::new(path).encode_wide().chain(Some(0)).collect();
    let mut last_err = String::new();
    for attempt in 0..4 {
        let res = unsafe {
            MoveFileExW(
                PCWSTR(src_wide.as_ptr()),
                PCWSTR(dst_wide.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if res.is_ok() {
            return Ok(());
        }
        last_err = res.err().map(|e| e.to_string()).unwrap_or_default();
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(25 * (attempt + 1) as u64));
        }
    }
    let _ = fs::remove_file(&tmp_path);
    Err(format!("原子替换文件失败：{last_err}"))
}

pub fn save_settings_to(path: &Path, settings: &AppSettings) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|e| format!("序列化设置失败：{e}"))?;
    atomic_write_file(path, &json).map_err(|e| format!("保存设置失败：{e}"))
}

pub fn sanitize_settings(updated: AppSettings) -> AppSettings {
    let export_dir = if updated.export_directory.trim().is_empty() {
        default_export_directory()
    } else {
        normalize_path_str(updated.export_directory.trim())
    };

    let workshop_root = updated
        .workshop_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_path_str);

    let spark_color = if is_hex_color(&updated.spark_color) {
        updated.spark_color
    } else {
        "#7c3aed".to_string()
    };

    let mut fav_seen = HashSet::new();
    let favorite_ids = updated
        .favorite_ids
        .into_iter()
        .filter(|id| !id.trim().is_empty())
        .filter(|id| fav_seen.insert(id.clone()))
        .collect();

    AppSettings {
        workshop_root,
        export_directory: export_dir,
        auto_scan: updated.auto_scan,
        parse_scenes: true,
        high_quality_video_previews: true,
        hover_video_preview: updated.hover_video_preview,
        card_mode: if matches!(updated.card_mode.as_str(), "magnet" | "tilt") {
            updated.card_mode
        } else {
            "tilt".to_string()
        },
        card_drag_mode: if matches!(updated.card_drag_mode.as_str(), "spline" | "slingshot") {
            updated.card_drag_mode
        } else {
            "spline".to_string()
        },
        spark_size_percent: updated.spark_size_percent.max(0),
        spark_color,
        selection_border_mode: if matches!(updated.selection_border_mode.as_str(), "snake" | "orbit")
        {
            updated.selection_border_mode
        } else {
            "snake".to_string()
        },
        hardware_acceleration_mode: if updated.hardware_acceleration_mode == "cpu" {
            "cpu".to_string()
        } else {
            "gpu".to_string()
        },
        theme_mode: if updated.theme_mode == "dark" {
            "dark".to_string()
        } else {
            "light".to_string()
        },
        navigation_style: if updated.navigation_style == "drawer" {
            "drawer".to_string()
        } else {
            "island".to_string()
        },
        toolbox_layout: if matches!(updated.toolbox_layout.as_str(), "sidebar" | "bento" | "dual") {
            updated.toolbox_layout
        } else {
            "bento".to_string()
        },
        close_to_tray: updated.close_to_tray,
        show_archived_badge: updated.show_archived_badge,
        favorite_ids,
        localsend_enabled: updated.localsend_enabled,
        localsend_alias: {
            let trimmed = updated.localsend_alias.trim();
            if trimmed.is_empty() {
                "WallPull PC".to_string()
            } else {
                trimmed.chars().take(48).collect()
            }
        },
        media_filter: if matches!(updated.media_filter.as_str(), "all" | "image" | "video" | "favorite") {
            updated.media_filter
        } else {
            "all".to_string()
        },
        spec_filter: if matches!(updated.spec_filter.as_str(), "all" | "4k" | "landscape" | "portrait" | "audio" | "layered") {
            updated.spec_filter
        } else {
            "all".to_string()
        },
        rating_filter: if matches!(updated.rating_filter.as_str(), "all" | "everyone" | "mature") {
            updated.rating_filter
        } else {
            "all".to_string()
        },
        sort_by: if matches!(updated.sort_by.as_str(), "default" | "size" | "resolution" | "title") {
            updated.sort_by
        } else {
            "default".to_string()
        },
        color_filter: updated.color_filter.filter(|c| {
            matches!(c.as_str(), "dark" | "light" | "blue" | "purple" | "green" | "warm")
        }),
        localsend_device_id: {
            let trimmed = updated.localsend_device_id.trim();
            if trimmed.len() >= 16 && trimmed.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                trimmed.to_string()
            } else {
                generate_lan_device_id()
            }
        },
        localsend_pair_pin: {
            let trimmed = updated.localsend_pair_pin.trim();
            if is_valid_pair_pin(trimmed) {
                trimmed.to_string()
            } else {
                generate_lan_pair_pin()
            }
        },
        localsend_trusted_peers: {
            let mut seen_fp = HashSet::new();
            let mut out = Vec::new();
            for p in updated.localsend_trusted_peers {
                let fp = p.fingerprint.trim().to_string();
                if fp.is_empty() || p.incoming_token.trim().is_empty() || !seen_fp.insert(fp.clone()) {
                    continue;
                }
                out.push(TrustedLanPeer {
                    fingerprint: fp,
                    alias: p.alias.trim().chars().take(48).collect(),
                    incoming_token: p.incoming_token.trim().to_string(),
                    outgoing_token: p.outgoing_token.trim().to_string(),
                    last_ip: p.last_ip.trim().to_string(),
                    last_port: p.last_port,
                });
            }
            out
        },
        custom_ffmpeg_path: updated
            .custom_ffmpeg_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_path_str),
        custom_cache_directory: updated
            .custom_cache_directory
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_path_str),
        gallery_card_layout: if matches!(
            updated.gallery_card_layout.as_str(),
            "square" | "widescreen" | "adaptive"
        ) {
            updated.gallery_card_layout
        } else {
            "square".to_string()
        },
    }
}

pub fn normalize_path_str(input: &str) -> String {
    crate::models::clean_path_str(Path::new(input))
}

pub fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

pub fn calculate_cache_size_bytes() -> i64 {
    let root = cache_root();
    if !root.exists() {
        return 0;
    }
    calculate_directory_bytes(&root) as i64
}

pub fn calculate_directory_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![(dir.to_path_buf(), 0u32)];
    while let Some((cur, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if crate::models::is_reparse_point(&path) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if depth < 16 {
                    stack.push((path, depth + 1));
                }
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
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
        let sub_dir = root.join(sub);
        if sub_dir.exists() && !crate::models::is_reparse_point(&sub_dir) {
            remove_dir_contents(&sub_dir, 0);
        }
    }
    for legacy in ["scene-clips", "scene-streams", "lan-thumbs"] {
        let legacy_dir = root.join(legacy);
        if legacy_dir.exists() && !crate::models::is_reparse_point(&legacy_dir) {
            let _ = fs::remove_dir_all(&legacy_dir);
        }
    }
    let catalog = root.join("wallpaper-catalog.json");
    if catalog.exists() {
        let _ = fs::remove_file(&catalog);
    }
    let after = if root.exists() {
        calculate_directory_bytes(root) as i64
    } else {
        0
    };
    let freed_mb = ((before - after).max(0) as f64) / (1024.0 * 1024.0);
    (freed_mb, after)
}

fn remove_dir_contents(dir: &Path, depth: u32) {
    if depth > 16 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if crate::models::is_reparse_point(&path) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            remove_dir_contents(&path, depth + 1);
            let _ = fs::remove_dir(&path);
        } else if meta.is_file() {
            let _ = fs::remove_file(&path);
        }
    }
}

pub fn get_gpu_adapters() -> Vec<GpuAdapterInfo> {
    let virtual_keywords = [
        "virtual",
        "basic render",
        "gameviewer",
        "parsec",
        "indirect",
        "mirror",
        "remote",
        "sunshine",
    ];
    let mut adapters: Vec<GpuAdapterInfo> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(class_key) = hklm.open_subkey(DISPLAY_CLASS_KEY) else {
        return adapters;
    };

    for sub_name in class_key.enum_keys().flatten() {
        if sub_name.len() != 4 || !sub_name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(adapter_key) = class_key.open_subkey(&sub_name) else {
            continue;
        };
        let Ok(desc): Result<String, _> = adapter_key.get_value("DriverDesc") else {
            continue;
        };
        let trimmed = desc.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if virtual_keywords.iter().any(|kw| lower.contains(kw)) {
            continue;
        }
        if !seen_names.insert(lower) {
            continue;
        }

        let mem = read_adapter_memory_bytes(&adapter_key);
        adapters.push(GpuAdapterInfo {
            name: trimmed.to_string(),
            memory_bytes: mem,
        });
    }

    adapters.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));
    adapters.truncate(1);
    adapters
}

fn read_adapter_memory_bytes(key: &RegKey) -> i64 {
    if let Ok(qw) = key.get_value::<u64, _>("HardwareInformation.qwMemorySize") {
        if qw > 0 {
            return qw as i64;
        }
    }
    if let Ok(dw) = key.get_value::<u32, _>("HardwareInformation.MemorySize") {
        if dw > 0 {
            return dw as i64;
        }
    }
    if let Ok(val) = key.get_raw_value("HardwareInformation.MemorySize") {
        if val.bytes.len() >= 8 {
            let v = u64::from_le_bytes(val.bytes[0..8].try_into().unwrap_or([0; 8]));
            if v > 0 {
                return v as i64;
            }
        } else if val.bytes.len() >= 4 {
            let v = u32::from_le_bytes(val.bytes[0..4].try_into().unwrap_or([0; 4]));
            if v > 0 {
                return v as i64;
            }
        }
    }
    0
}

fn library_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)"path"\s+"([^"]+)""#).expect("valid vdf regex"))
}

pub fn discover_steam_library_roots() -> Vec<PathBuf> {
    collect_steam_library_roots(None)
}

fn collect_steam_library_roots(seed_roots: Option<&[PathBuf]>) -> Vec<PathBuf> {
    let steam_roots = if let Some(seeds) = seed_roots {
        seeds.to_vec()
    } else {
        discover_steam_roots()
    };

    let mut lib_roots: Vec<PathBuf> = Vec::new();
    let mut seen_lib_keys: HashSet<String> = HashSet::new();

    for steam_root in steam_roots {
        add_dir_if_valid(&mut lib_roots, &mut seen_lib_keys, &steam_root);
        let vdf = steam_root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(content) = fs::read_to_string(&vdf) {
            for cap in library_path_regex().captures_iter(&content) {
                if let Some(m) = cap.get(1) {
                    let unescaped = m.as_str().replace(r"\\", r"\");
                    add_dir_if_valid(&mut lib_roots, &mut seen_lib_keys, Path::new(&unescaped));
                }
            }
        }
    }
    lib_roots
}

pub fn locate_workshop_roots(seed_roots: Option<&[PathBuf]>) -> Vec<String> {
    let lib_roots = collect_steam_library_roots(seed_roots);

    let mut seen_ws: HashSet<String> = HashSet::new();
    let mut workshop_roots: Vec<String> = Vec::new();
    for lib in lib_roots {
        let ws = lib
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID);
        if ws.is_dir() {
            let s = ws.to_string_lossy().into_owned();
            if seen_ws.insert(s.to_ascii_lowercase()) {
                workshop_roots.push(s);
            }
        }
    }
    workshop_roots.sort_by_key(|a| a.to_ascii_lowercase());
    workshop_roots
}

pub fn resolve_configured_workshop_roots(configured: Option<&str>) -> Vec<String> {
    let Some(raw) = configured.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let full = Path::new(raw);
    let candidates = [
        full.to_path_buf(),
        full.join("steamapps")
            .join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID),
        full.join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID),
    ];

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for cand in candidates {
        if !cand.is_dir() {
            continue;
        }
        let is_431960 = cand
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case(WALLPAPER_ENGINE_APP_ID))
            .unwrap_or(false);
        if !is_431960 {
            continue;
        }
        let norm = std::path::absolute(&cand)
            .unwrap_or(cand)
            .to_string_lossy()
            .into_owned();
        if seen.insert(norm.to_ascii_lowercase()) {
            out.push(norm);
        }
    }
    out
}

fn discover_steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();

    if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam") {
        if let Ok(path) = hkcu.get_value::<String, _>("SteamPath") {
            add_dir_if_valid(&mut roots, &mut seen, Path::new(&path));
        }
    }
    for key_path in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
        if let Ok(hk) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(key_path) {
            if let Ok(path) = hk.get_value::<String, _>("InstallPath") {
                add_dir_if_valid(&mut roots, &mut seen, Path::new(&path));
            }
        }
    }

    let common_rel = [
        PathBuf::from("Steam"),
        PathBuf::from("SteamLibrary"),
        PathBuf::from(r"Program Files (x86)\Steam"),
        PathBuf::from(r"Program Files\Steam"),
        PathBuf::from(r"Games\Steam"),
        PathBuf::from(r"Games\SteamLibrary"),
    ];

    for drive in fixed_drive_roots() {
        for rel in &common_rel {
            add_dir_if_valid(&mut roots, &mut seen, &drive.join(rel));
        }
        if let Ok(entries) = fs::read_dir(&drive) {
            for entry in entries.flatten() {
                let top = entry.path();
                if !top.is_dir() {
                    continue;
                }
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

    roots
}

pub fn fixed_drive_roots() -> Vec<PathBuf> {
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for i in 0..26u8 {
        if (mask & (1u32 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i) as char;
        let root_str = format!("{letter}:\\");
        let wide: Vec<u16> = root_str.encode_utf16().chain(Some(0)).collect();
        let dtype = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if dtype == DRIVE_FIXED {
            let p = PathBuf::from(&root_str);
            if p.exists() {
                drives.push(p);
            }
        }
    }
    drives
}

fn add_dir_if_valid(roots: &mut Vec<PathBuf>, seen: &mut HashSet<String>, path: &Path) {
    if !path.is_dir() {
        return;
    }
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let key = abs
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    if seen.insert(key) {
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
        let mut s = AppSettings::default();
        s.rating_filter = "everyone".to_string();
        s.spec_filter = "4k".to_string();
        s.sort_by = "resolution".to_string();
        s.media_filter = "image".to_string();
        s.color_filter = Some("blue".to_string());
        save_settings_to(&tmp, &s).unwrap();

        let loaded = load_settings_from(&tmp);
        assert_eq!(loaded.rating_filter, "everyone");
        assert_eq!(loaded.spec_filter, "4k");
        assert_eq!(loaded.sort_by, "resolution");
        assert_eq!(loaded.media_filter, "image");
        assert_eq!(loaded.color_filter.as_deref(), Some("blue"));
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn corrupt_settings_json_is_backed_up_to_bad_file() {
        let dir = std::env::temp_dir().join(format!("wp_settings_bad_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("settings.json");
        fs::write(&cfg, b"{broken json").unwrap();

        let loaded = load_settings_from(&cfg);
        assert!(is_valid_pair_pin(&loaded.localsend_pair_pin));
        let bad_files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("settings.json.bad."))
            .collect();
        assert_eq!(bad_files.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_managed_roots_adds_directory_without_duplicates() {
        let managed = imported_wallpapers_root();
        let _ = fs::create_dir_all(&managed);
        let first = append_managed_roots(vec![r"C:\Temp\Workshop".to_string()]);
        let managed_str = crate::models::clean_path_str(&managed);
        assert!(first.iter().any(|p| p.eq_ignore_ascii_case(&managed_str)));
        let second = append_managed_roots(first.clone());
        assert_eq!(
            second
                .iter()
                .filter(|p| p.eq_ignore_ascii_case(&managed_str))
                .count(),
            1
        );
    }

    #[test]
    fn sanitize_and_persist_v104_gallery_layout_and_ffmpeg_path() {
        let mut s = AppSettings::default();
        s.gallery_card_layout = "portrait".to_string();
        s.custom_ffmpeg_path = Some("   ".to_string());
        let cleaned = sanitize_settings(s);
        assert_eq!(cleaned.gallery_card_layout, "square");
        assert_eq!(cleaned.custom_ffmpeg_path, None);

        let tmp = std::env::temp_dir().join(format!("wp_settings_v104_{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let mut s2 = AppSettings::default();
        s2.gallery_card_layout = "adaptive".to_string();
        s2.custom_ffmpeg_path = Some(r"C:\Tools\ffmpeg.exe".to_string());
        save_settings_to(&tmp, &s2).unwrap();
        let loaded = load_settings_from(&tmp);
        assert_eq!(loaded.gallery_card_layout, "adaptive");
        assert_eq!(loaded.custom_ffmpeg_path.as_deref(), Some(r"C:\Tools\ffmpeg.exe"));
        let _ = fs::remove_file(&tmp);
    }
}
