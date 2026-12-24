use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW, SM_CXSMICON,
    SM_CYSMICON, WM_APP,
};
use windows::core::PCWSTR;

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 101;
pub const CMD_TRAY_SHOW: u32 = 1001;
pub const CMD_TRAY_RANDOM_FAV: u32 = 1002;
pub const CMD_TRAY_RANDOM_ALL: u32 = 1003;
pub const CMD_TRAY_EXIT: u32 = 1004;
pub const CMD_TRAY_OPEN_EXPORT: u32 = 1005;
pub const CMD_TRAY_BOSS_KEY: u32 = 1006;

pub(crate) fn load_resource_icon(hinst: HINSTANCE, res_id: usize, cx: i32, cy: i32) -> HICON {
    // SAFETY: integer resource IDs (`MAKEINTRESOURCEW`) with `LR_SHARED` require no cleanup.
    unsafe { LoadImageW(Some(hinst), PCWSTR(std::ptr::without_provenance(res_id)), IMAGE_ICON, cx, cy, LR_SHARED) }
        .ok()
        .map(|h| HICON(h.0))
        .unwrap_or_default()
}

pub struct TrayManager {
    hwnd: HWND,
    added: bool,
}

impl TrayManager {
    pub fn new(hwnd: HWND) -> Self {
        let mut mgr = Self { hwnd, added: false };
        mgr.ensure_added();
        mgr
    }

    pub fn ensure_added(&mut self) {
        if self.added || self.hwnd.0.is_null() {
            return;
        }
        let hinst = HINSTANCE(unsafe { GetModuleHandleW(None) }.unwrap_or_default().0);
        let (cx, cy) = (unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16), unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16));
        let mut hicon = load_resource_icon(hinst, 2, cx, cy);
        if hicon.0.is_null() {
            hicon = unsafe { LoadImageW(Some(hinst), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, cx, cy, LR_SHARED | LR_DEFAULTSIZE) }
                .ok()
                .map(|h| HICON(h.0))
                .unwrap_or_default();
        }
        let mut tip = [0u16; 128];
        let encoded: Vec<u16> = OsStr::new("WallPull · 壁纸库").encode_wide().collect();
        let len = encoded.len().min(tip.len() - 1);
        tip[..len].copy_from_slice(&encoded[..len]);

        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: hicon,
            szTip: tip,
            ..Default::default()
        };
        if unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() } {
            self.added = true;
        }
    }

    pub fn recreate(&mut self) {
        self.remove();
        self.ensure_added();
    }

    pub fn remove(&mut self) {
        if self.added && !self.hwnd.0.is_null() {
            let nid = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() };
            unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &nid); }
            self.added = false;
        }
    }
}

impl Drop for TrayManager {
    fn drop(&mut self) {
        self.remove();
    }
}
