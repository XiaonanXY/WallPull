use crate::models::{WallpaperItem, clean_path_str};
use crate::settings::{atomic_write_file, local_app_data_root};
use crate::we_bridge::{
    WeMonitorAssignment, apply_desktop_wallpaper_path, apply_wallpaper_item,
    close_running_wallpapers_sync, restore_we_wallpapers, set_protected_live_slot_names,
    snapshot_active_we_wallpapers, we_config_modified_time, we_has_override_wallpaper_enabled,
};
use image::{ImageFormat, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

pub const HOTKEY_ID_BOSS_KEY: i32 = 0x5750;
pub const DEFAULT_BOSS_KEY_SHORTCUT: &str = "Ctrl+Alt+B";

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BossKeyStatus {
    pub enabled: bool,
    pub shortcut: String,
    pub registered: bool,
    pub active: bool,
    pub can_restore: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DesktopWallpaperSnapshot {
    pub win32_wallpaper: Option<PathBuf>,
    #[serde(default)]
    pub was_solid_color: bool,
    #[serde(default)]
    pub wallpaper_style: Option<String>,
    #[serde(default)]
    pub tile_wallpaper: Option<String>,
    #[serde(default)]
    pub we_projects: Vec<WeMonitorAssignment>,
    #[serde(default)]
    pub fallback_item: Option<(WallpaperItem, Option<usize>)>,
}

impl DesktopWallpaperSnapshot {
    pub fn is_restorable(&self) -> bool {
        self.was_solid_color
            || self.win32_wallpaper.as_ref().is_some_and(|p| p.is_file())
            || !self.we_projects.is_empty()
            || self.fallback_item.is_some()
    }

    fn collect_live_slot_names(&self) -> std::collections::HashSet<String> {
        let mut out = std::collections::HashSet::new();
        let mut inspect = |p: &Path| {
            for comp in p.components() {
                if let std::path::Component::Normal(seg) = comp
                    && let Some(s) = seg.to_str()
                    && s.to_ascii_lowercase().starts_with("slot-")
                {
                    out.insert(s.to_ascii_lowercase());
                }
            }
        };
        if let Some(ref w) = self.win32_wallpaper { inspect(w); }
        for e in &self.we_projects { inspect(&e.project_file); }
        if let Some((ref item, _)) = self.fallback_item {
            inspect(Path::new(&item.source_path));
            inspect(Path::new(&item.workshop_directory));
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedBossSession {
    active: bool,
    snapshot: Option<DesktopWallpaperSnapshot>,
}

fn boss_session_file_path() -> PathBuf {
    local_app_data_root().join("AppliedDesktop").join("boss-key-session.json")
}

pub struct BossKeyRuntime {
    registered_on_hwnd: bool,
    registered_spec: Option<(u32, u32)>,
    suspended: bool,
    last_error: Option<String>,
    pub active: bool,
    pub snapshot: Option<DesktopWallpaperSnapshot>,
    pub busy: Arc<AtomicBool>,
}

impl Default for BossKeyRuntime {
    fn default() -> Self {
        Self {
            registered_on_hwnd: false,
            registered_spec: None,
            suspended: false,
            last_error: None,
            active: false,
            snapshot: None,
            busy: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl BossKeyRuntime {
    pub fn load_persisted(self_test: bool) -> Self {
        let mut rt = Self::default();
        if !self_test
            && let Ok(bytes) = fs::read(boss_session_file_path())
            && let Ok(saved) = serde_json::from_slice::<PersistedBossSession>(&bytes)
            && saved.active
        {
            rt.active = true;
            rt.snapshot = saved.snapshot;
            if let Some(ref snap) = rt.snapshot {
                set_protected_live_slot_names(snap.collect_live_slot_names());
            }
        }
        rt
    }

    pub fn persist_state(&self, self_test: bool) {
        if self.active && let Some(ref snap) = self.snapshot {
            set_protected_live_slot_names(snap.collect_live_slot_names());
        } else {
            set_protected_live_slot_names(std::collections::HashSet::new());
        }
        if self_test {
            return;
        }
        let path = boss_session_file_path();
        if !self.active {
            let _ = fs::remove_file(path);
            return;
        }
        let doc = PersistedBossSession {
            active: self.active,
            snapshot: self.snapshot.clone(),
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(&doc) {
            let _ = atomic_write_file(&path, &bytes);
        }
    }

    pub fn unregister(&mut self, hwnd: HWND) {
        if self.registered_on_hwnd && !hwnd.0.is_null() {
            // SAFETY: Unregisters hotkey ID owned by `hwnd` on the STA UI thread.
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_BOSS_KEY);
            }
        }
        self.registered_on_hwnd = false;
        self.registered_spec = None;
    }

    pub fn set_suspended(&mut self, hwnd: HWND, self_test: bool, suspended: bool, enabled: bool, shortcut: &str) -> BossKeyStatus {
        self.suspended = suspended;
        self.sync_registration(hwnd, self_test, enabled, shortcut)
    }

    pub fn sync_registration(&mut self, hwnd: HWND, self_test: bool, enabled: bool, shortcut: &str) -> BossKeyStatus {
        let canon_shortcut = sanitize_boss_key_shortcut(shortcut);
        if self_test {
            self.last_error = None;
            return self.status_snapshot(enabled, &canon_shortcut);
        }
        if !enabled || self.suspended || hwnd.0.is_null() {
            self.unregister(hwnd);
            self.last_error = None;
            return self.status_snapshot(enabled, &canon_shortcut);
        }
        let Some((mods, vk, canon)) = parse_boss_hotkey(&canon_shortcut) else {
            self.unregister(hwnd);
            self.last_error = Some("无效或受系统保护的快捷键组合".to_string());
            return self.status_snapshot(enabled, &canon_shortcut);
        };
        let desired_spec = (mods.0, vk);
        if self.registered_on_hwnd && self.registered_spec == Some(desired_spec) {
            return self.status_snapshot(enabled, &canon);
        }
        self.unregister(hwnd);
        // SAFETY: `hwnd` is our valid top-level window on the current UI thread; `MOD_NOREPEAT` prevents auto-repeat spam.
        let ok = unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID_BOSS_KEY, mods | MOD_NOREPEAT, vk) }.is_ok();
        if ok {
            self.registered_on_hwnd = true;
            self.registered_spec = Some(desired_spec);
            self.last_error = None;
        } else {
            self.registered_on_hwnd = false;
            self.registered_spec = None;
            self.last_error = Some(format!("快捷键 {canon} 已被其他程序占用，请更换组合键"));
        }
        self.status_snapshot(enabled, &canon)
    }

    pub fn clear_active_mode(&mut self, self_test: bool) {
        self.active = false;
        self.snapshot = None;
        self.persist_state(self_test);
    }

    pub fn status_snapshot(&self, enabled: bool, shortcut: &str) -> BossKeyStatus {
        let canon = sanitize_boss_key_shortcut(shortcut);
        BossKeyStatus {
            enabled,
            shortcut: canon,
            registered: enabled && (self.registered_on_hwnd || self.suspended),
            active: self.active,
            can_restore: self.active && self.snapshot.as_ref().is_some_and(DesktopWallpaperSnapshot::is_restorable),
            error: if enabled { self.last_error.clone() } else { None },
        }
    }
}

pub fn sanitize_boss_key_shortcut(raw: &str) -> String {
    parse_boss_hotkey(raw)
        .map(|(_, _, canon)| canon)
        .unwrap_or_else(|| DEFAULT_BOSS_KEY_SHORTCUT.to_string())
}

pub fn is_reserved_system_shortcut(ctrl: bool, alt: bool, shift: bool, win: bool, key_label: &str) -> bool {
    if ctrl && !alt && !shift && !win {
        return matches!(key_label, "A" | "C" | "F" | "S" | "V" | "W" | "X" | "Y" | "Z");
    }
    if alt && !ctrl && !shift && !win {
        return matches!(key_label, "F4" | "Tab" | "Space");
    }
    false
}

pub fn parse_boss_hotkey(raw: &str) -> Option<(HOT_KEY_MODIFIERS, u32, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (mut ctrl, mut alt, mut shift, mut win) = (false, false, false, false);
    let mut main_key: Option<(u32, &'static str)> = None;

    for part in trimmed.split('+') {
        let tok = part.trim();
        if tok.is_empty() {
            return None;
        }
        let low = tok.to_ascii_lowercase();
        match low.as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "menu" => alt = true,
            "shift" => shift = true,
            "win" | "meta" | "super" | "windows" => win = true,
            _ => {
                if main_key.is_some() {
                    return None;
                }
                main_key = Some(parse_virtual_key_token(tok)?);
            }
        }
    }

    let (vk, key_label) = main_key?;
    let has_modifier = ctrl || alt || shift || win;
    let standalone_allowed = (0x70..=0x7B).contains(&vk) || vk == 0x13;
    if (!has_modifier && !standalone_allowed) || is_reserved_system_shortcut(ctrl, alt, shift, win, key_label) {
        return None;
    }

    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if ctrl { mods |= MOD_CONTROL; parts.push("Ctrl"); }
    if alt { mods |= MOD_ALT; parts.push("Alt"); }
    if shift { mods |= MOD_SHIFT; parts.push("Shift"); }
    if win { mods |= MOD_WIN; parts.push("Win"); }
    parts.push(key_label);
    Some((mods, vk, parts.join("+")))
}

fn parse_virtual_key_token(tok: &str) -> Option<(u32, &'static str)> {
    const ALNUM: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    const FKEYS: [&str; 12] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];

    if tok.len() == 1 {
        let b = tok.as_bytes()[0];
        if b.is_ascii_alphabetic() {
            let idx = (b.to_ascii_uppercase() - b'A') as usize;
            return Some((0x41 + idx as u32, &ALNUM[idx..=idx]));
        }
        if b.is_ascii_digit() {
            let idx = (b - b'0') as usize;
            return Some((0x30 + idx as u32, &ALNUM[26 + idx..=26 + idx]));
        }
    }

    let up = tok.to_ascii_uppercase();
    if let Some(num_str) = up.strip_prefix('F')
        && let Ok(n) = num_str.parse::<usize>()
        && (1..=12).contains(&n)
    {
        return Some((0x70 + (n as u32 - 1), FKEYS[n - 1]));
    }

    match up.as_str() {
        "`" | "~" | "BACKQUOTE" | "TILDE" => Some((0xC0, "`")),
        "-" | "MINUS" => Some((0xBD, "-")),
        "=" | "EQUAL" | "PLUS" => Some((0xBB, "=")),
        "[" | "BRACKETLEFT" => Some((0xDB, "[")),
        "]" | "BRACKETRIGHT" => Some((0xDD, "]")),
        "\\" | "BACKSLASH" => Some((0xDC, "\\")),
        ";" | "SEMICOLON" => Some((0xBA, ";")),
        "'" | "QUOTE" => Some((0xDE, "'")),
        "," | "COMMA" => Some((0xBC, ",")),
        "." | "PERIOD" => Some((0xBE, ".")),
        "/" | "SLASH" => Some((0xBF, "/")),
        "SPACE" | "SPACEBAR" => Some((0x20, "Space")),
        "TAB" => Some((0x09, "Tab")),
        "HOME" => Some((0x24, "Home")),
        "END" => Some((0x23, "End")),
        "PAGEUP" | "PGUP" => Some((0x21, "PageUp")),
        "PAGEDOWN" | "PGDN" => Some((0x22, "PageDown")),
        "INSERT" | "INS" => Some((0x2D, "Insert")),
        "DELETE" | "DEL" => Some((0x2E, "Delete")),
        "PAUSE" | "BREAK" => Some((0x13, "Pause")),
        _ => None,
    }
}

fn read_current_win32_wallpaper() -> (Option<PathBuf>, bool, Option<String>, Option<String>) {
    let reg = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Control Panel\Desktop").ok();
    let style = reg.as_ref().and_then(|k| k.get_value::<String, _>("WallpaperStyle").ok());
    let tile = reg.as_ref().and_then(|k| k.get_value::<String, _>("TileWallpaper").ok());

    let mut buf = [0u16; 1024];
    // SAFETY: `buf` has space for 1024 UTF-16 code units passed via `cbParam` / `pvParam`.
    let spi_ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    let classify = |raw: &str| -> Option<(Option<PathBuf>, bool)> {
        let t = raw.trim();
        if t.is_empty() { return Some((None, true)); }
        let p = PathBuf::from(t);
        p.is_file().then_some((Some(p), false))
    };
    if spi_ok {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let raw = OsString::from_wide(&buf[..end]).to_string_lossy().into_owned();
        if let Some((wp, solid)) = classify(&raw) { return (wp, solid, style, tile); }
    }
    if let Some(raw_reg) = reg.and_then(|k| k.get_value::<String, _>("Wallpaper").ok())
        && let Some((wp, solid)) = classify(&raw_reg)
    {
        return (wp, solid, style, tile);
    }
    (None, false, style, tile)
}

pub fn resolve_windows_default_wallpaper() -> Result<PathBuf, String> {
    let sys_root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fallback_dir = local_app_data_root().join("AppliedDesktop");
    resolve_windows_default_wallpaper_with_roots(&sys_root, &fallback_dir)
}

fn resolve_windows_default_wallpaper_with_roots(sys_root: &Path, fallback_dir: &Path) -> Result<PathBuf, String> {
    let preferred = [
        sys_root.join(r"Web\4K\Wallpaper\Windows\img0_3840x2160.jpg"),
        sys_root.join(r"Web\Wallpaper\Windows\img0.jpg"),
        sys_root.join(r"Web\Wallpaper\Windows\img19.jpg"),
    ];
    for cand in &preferred {
        if cand.is_file() {
            return Ok(cand.clone());
        }
    }
    for dir in [
        sys_root.join(r"Web\4K\Wallpaper\Windows"),
        sys_root.join(r"Web\Wallpaper\Windows"),
    ] {
        if let Ok(rd) = fs::read_dir(&dir) {
            let mut found: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png" | "bmp"))
                })
                .collect();
            found.sort_by_key(|p| p.to_string_lossy().to_ascii_lowercase());
            if let Some(first) = found.into_iter().next() {
                return Ok(first);
            }
        }
    }

    fs::create_dir_all(fallback_dir).map_err(|e| format!("创建默认壁纸兜底目录失败：{e}"))?;
    let fallback_png = fallback_dir.join("windows-default-fallback.png");
    if !fallback_png.is_file() {
        let mut img = RgbaImage::new(1920, 1080);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let tx = x as f32 / 1919.0;
            let ty = y as f32 / 1079.0;
            let r = (18.0 + 26.0 * (1.0 - ty) + 12.0 * tx).round().clamp(0.0, 255.0) as u8;
            let g = (68.0 + 64.0 * (1.0 - ty) + 18.0 * tx).round().clamp(0.0, 255.0) as u8;
            let b = (138.0 + 76.0 * (1.0 - ty)).round().clamp(0.0, 255.0) as u8;
            *px = Rgba([r, g, b, 255]);
        }
        img.save(&fallback_png).map_err(|e| format!("生成默认壁纸兜底图片失败：{e}"))?;
    }
    Ok(fallback_png)
}

fn needs_transient_wallpaper_backup(cur: &Path) -> bool {
    let low = cur.to_string_lossy().to_ascii_lowercase();
    let has_ext = cur.extension().is_some();
    !has_ext
        || low.contains(r"\windows\themes\")
        || low.contains(r"\contentdeliverymanager\assets\")
        || low.contains(r"\applieddesktop\static-converted")
}

fn stage_static_wallpaper_backup(cur: &Path) -> Option<PathBuf> {
    let head = fs::read(cur).ok()?;
    let ext = match image::guess_format(&head).ok() {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Jpeg) => "jpg",
        Some(ImageFormat::Bmp) => "bmp",
        _ => {
            let decoded = crate::image_capture::load_oriented_image(cur).ok()?;
            let dir = local_app_data_root().join("AppliedDesktop");
            let _ = fs::create_dir_all(&dir);
            let dst = dir.join("boss-key-prev-static.png");
            decoded.save(&dst).ok()?;
            return Some(dst);
        }
    };
    let dir = local_app_data_root().join("AppliedDesktop");
    let _ = fs::create_dir_all(&dir);
    for old_ext in ["jpg", "png", "bmp"] {
        if old_ext != ext {
            let _ = fs::remove_file(dir.join(format!("boss-key-prev-static.{old_ext}")));
        }
    }
    let dst = dir.join(format!("boss-key-prev-static.{ext}"));
    fs::write(&dst, &head).ok()?;
    Some(dst)
}

pub fn should_prefer_last_applied(
    we_projects_empty: bool,
    we_running: bool,
    applied_at: SystemTime,
    we_cfg_mtime: Option<SystemTime>,
) -> bool {
    we_running && (we_projects_empty || we_cfg_mtime.is_none_or(|mt| mt < applied_at))
}

pub fn capture_desktop_snapshot(
    last_applied: Option<&(WallpaperItem, Option<usize>, SystemTime)>,
    win_default: &Path,
) -> DesktopWallpaperSnapshot {
    let mut we_projects = snapshot_active_we_wallpapers();
    let default_clean = clean_path_str(win_default);
    let (raw_win32, was_solid, wallpaper_style, tile_wallpaper) = read_current_win32_wallpaper();
    let mut win32_wallpaper = raw_win32.filter(|cur| {
        !clean_path_str(cur).eq_ignore_ascii_case(&default_clean)
    });

    if let Some(ref cur) = win32_wallpaper
        && needs_transient_wallpaper_backup(cur)
        && let Some(staged) = stage_static_wallpaper_backup(cur)
    {
        win32_wallpaper = Some(staged);
    }

    let we_running = crate::we_bridge::is_wallpaper_engine_running();
    let cfg_mtime = we_config_modified_time();
    let fallback_item = if let Some((item, idx, applied_at)) = last_applied
        && should_prefer_last_applied(we_projects.is_empty(), we_running, *applied_at, cfg_mtime)
    {
        we_projects.clear();
        Some((item.clone(), *idx))
    } else {
        None
    };

    DesktopWallpaperSnapshot {
        win32_wallpaper,
        was_solid_color: was_solid && we_projects.is_empty() && fallback_item.is_none(),
        wallpaper_style,
        tile_wallpaper,
        we_projects,
        fallback_item,
    }
}

pub fn execute_activate_default_wallpaper(
    existing_snapshot: Option<DesktopWallpaperSnapshot>,
    last_applied: Option<(WallpaperItem, Option<usize>, SystemTime)>,
) -> Result<DesktopWallpaperSnapshot, String> {
    let win_default = resolve_windows_default_wallpaper()?;
    let snapshot = match existing_snapshot {
        Some(prev) if prev.is_restorable() => prev,
        _ => capture_desktop_snapshot(last_applied.as_ref(), &win_default),
    };
    let we_override = we_has_override_wallpaper_enabled();
    let closed_we = close_running_wallpapers_sync();
    apply_desktop_wallpaper_path(&win_default)?;
    if closed_we && we_override {
        std::thread::sleep(Duration::from_millis(160));
        let _ = apply_desktop_wallpaper_path(&win_default);
    }
    Ok(snapshot)
}

pub fn execute_restore_previous_wallpaper(snapshot: &DesktopWallpaperSnapshot) -> Result<bool, String> {
    let mut restored_any = false;
    if snapshot.was_solid_color {
        let empty_wide: [u16; 1] = [0];
        // SAFETY: NUL-terminated empty UTF-16 string clears Windows desktop wallpaper back to solid background color.
        let _ = unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                Some(empty_wide.as_ptr() as *mut _),
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        };
        restored_any = true;
    } else if let Some(ref static_wp) = snapshot.win32_wallpaper
        && static_wp.is_file()
    {
        apply_desktop_wallpaper_path(static_wp)?;
        if (snapshot.wallpaper_style.is_some() || snapshot.tile_wallpaper.is_some())
            && let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Control Panel\Desktop", KEY_SET_VALUE)
        {
            if let Some(ref t) = snapshot.tile_wallpaper { let _ = key.set_value("TileWallpaper", t); }
            if let Some(ref s) = snapshot.wallpaper_style { let _ = key.set_value("WallpaperStyle", s); }
            let full = std::path::absolute(static_wp).unwrap_or_else(|_| static_wp.clone());
            let wide: Vec<u16> = OsStr::new(&full).encode_wide().chain(Some(0)).collect();
            // SAFETY: `wide` is NUL-terminated UTF-16 valid for the call.
            let _ = unsafe {
                SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)
            };
        }
        restored_any = true;
    }
    if !snapshot.we_projects.is_empty() {
        if restore_we_wallpapers(&snapshot.we_projects)? {
            restored_any = true;
        }
    } else if let Some((ref item, idx)) = snapshot.fallback_item {
        match apply_wallpaper_item(item, idx) {
            Ok(_) => restored_any = true,
            Err(e) if !restored_any => return Err(e),
            Err(_) => {}
        }
    }
    Ok(restored_any)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_canonicalizes_valid_boss_key_shortcuts() {
        let (m1, vk1, c1) = parse_boss_hotkey(" alt + ctrl + b ").expect("ctrl+alt+b");
        assert_eq!((m1, vk1, c1.as_str()), (MOD_CONTROL | MOD_ALT, 0x42, "Ctrl+Alt+B"));

        let (m2, vk2, c2) = parse_boss_hotkey("Alt+`").expect("alt+backquote");
        assert_eq!((m2, vk2, c2.as_str()), (MOD_ALT, 0xC0, "Alt+`"));

        let (m3, vk3, c3) = parse_boss_hotkey("f9").expect("standalone f9");
        assert_eq!((m3, vk3, c3.as_str()), (HOT_KEY_MODIFIERS(0), 0x78, "F9"));

        let (m4, vk4, c4) = parse_boss_hotkey("win+shift+0").expect("win+shift+0");
        assert_eq!((m4, vk4, c4.as_str()), (MOD_SHIFT | MOD_WIN, 0x30, "Shift+Win+0"));
    }

    #[test]
    fn rejects_bare_typing_and_reserved_system_shortcuts() {
        for invalid in [
            "", "B", "4", "Space", "Ctrl+", "Ctrl+Alt", "Alt+A+B", "Ctrl+Unknown",
            "Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+A", "Ctrl+Z", "Alt+F4", "Alt+Tab",
        ] {
            assert!(parse_boss_hotkey(invalid).is_none(), "should reject {invalid:?}");
        }
        assert_eq!(sanitize_boss_key_shortcut("B"), DEFAULT_BOSS_KEY_SHORTCUT);
        assert_eq!(sanitize_boss_key_shortcut("Ctrl+V"), DEFAULT_BOSS_KEY_SHORTCUT);
        assert_eq!(sanitize_boss_key_shortcut("alt+q"), "Alt+Q");
    }

    #[test]
    fn resolves_windows_default_wallpaper_and_stages_magic_byte_transcoded_backup() {
        let real = resolve_windows_default_wallpaper().expect("host windows default wallpaper");
        assert!(real.is_file(), "expected existing default wallpaper: {}", real.display());

        let tmp = std::env::temp_dir().join(format!("wp_boss_default_fb_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let empty_sys = tmp.join("EmptyWin");
        let fb_dir = tmp.join("Fallback");
        let generated = resolve_windows_default_wallpaper_with_roots(&empty_sys, &fb_dir).expect("fallback png");
        assert!(generated.is_file() && generated.extension().and_then(|e| e.to_str()) == Some("png"));

        let themes_dir = tmp.join("Windows").join("Themes");
        fs::create_dir_all(&themes_dir).unwrap();
        let transcoded = themes_dir.join("Transcoded_000");
        RgbaImage::from_pixel(16, 16, Rgba([10, 80, 180, 255]))
            .save_with_format(&transcoded, ImageFormat::Png)
            .unwrap();
        assert!(needs_transient_wallpaper_backup(&transcoded));
        let staged = stage_static_wallpaper_backup(&transcoded).expect("staged png");
        assert_eq!(staged.extension().and_then(|e| e.to_str()), Some("png"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn prefers_recent_wallpull_applied_wallpaper_over_unflushed_we_config() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let t1 = t0 + Duration::from_secs(5);
        let t2 = t1 + Duration::from_secs(10);
        assert!(should_prefer_last_applied(false, true, t1, Some(t0)));
        assert!(!should_prefer_last_applied(false, true, t1, Some(t2)));
        assert!(!should_prefer_last_applied(true, false, t1, None));
    }
}
