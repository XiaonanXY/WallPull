use crate::bridge::{AppController, UiCommand, WM_UI_COMMAND};
use crate::tray::{CMD_TRAY_BOSS_KEY, CMD_TRAY_EXIT, CMD_TRAY_OPEN_EXPORT, CMD_TRAY_RANDOM_ALL, CMD_TRAY_RANDOM_FAV, CMD_TRAY_SHOW, TrayManager, WM_TRAY_CALLBACK, load_resource_icon};
use serde_json::json;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, UpdateWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

static WM_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static WM_ACTIVATE_EXISTING: AtomicU32 = AtomicU32::new(0);
static SINGLE_INSTANCE_MUTEX: AtomicIsize = AtomicIsize::new(0);
static PENDING_UI_DRAIN: AtomicBool = AtomicBool::new(false);
static PENDING_RESIZE: AtomicBool = AtomicBool::new(false);
static PENDING_TASKBAR_RECREATE: AtomicBool = AtomicBool::new(false);
static PENDING_CLOSE: AtomicBool = AtomicBool::new(false);
static PENDING_BOSS_KEY: AtomicBool = AtomicBool::new(false);
static PENDING_ACTIVATE: AtomicBool = AtomicBool::new(false);

struct WindowState {
    app: Box<AppController>,
    tray: TrayManager,
    shutdown_done: bool,
}

impl WindowState {
    fn shutdown_once(&mut self) {
        if self.shutdown_done { return; }
        self.shutdown_done = true;
        self.app.shutdown_background_tasks();
        self.app.close_studio_internal();
        self.tray.remove();
    }
}

fn with_state<R>(hwnd: HWND, f: impl FnOnce(&mut WindowState) -> R) -> Option<R> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<WindowState>;
    if ptr.is_null() { return None; }
    let res = {
        let mut guard = unsafe { &*ptr }.try_borrow_mut().ok()?;
        f(&mut guard)
    };
    if PENDING_UI_DRAIN.swap(false, Ordering::AcqRel) {
        unsafe { let _ = PostMessageW(Some(hwnd), WM_UI_COMMAND, WPARAM(0), LPARAM(0)); }
    }
    if PENDING_RESIZE.swap(false, Ordering::AcqRel) {
        unsafe { let _ = PostMessageW(Some(hwnd), WM_SIZE, WPARAM(0), LPARAM(0)); }
    }
    if PENDING_TASKBAR_RECREATE.swap(false, Ordering::AcqRel) {
        let wm_tb = WM_TASKBAR_CREATED.load(Ordering::Relaxed);
        if wm_tb != 0 { unsafe { let _ = PostMessageW(Some(hwnd), wm_tb, WPARAM(0), LPARAM(0)); } }
    }
    if PENDING_CLOSE.swap(false, Ordering::AcqRel) {
        unsafe { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }
    if PENDING_BOSS_KEY.swap(false, Ordering::AcqRel) {
        unsafe { let _ = PostMessageW(Some(hwnd), WM_HOTKEY, WPARAM(crate::boss_key::HOTKEY_ID_BOSS_KEY as usize), LPARAM(0)); }
    }
    if PENDING_ACTIVATE.swap(false, Ordering::AcqRel) {
        let wm_act = WM_ACTIVATE_EXISTING.load(Ordering::Relaxed);
        if wm_act != 0 { unsafe { let _ = PostMessageW(Some(hwnd), wm_act, WPARAM(0), LPARAM(0)); } }
    }
    Some(res)
}

struct WindowCleanupGuard(HWND);
impl Drop for WindowCleanupGuard {
    fn drop(&mut self) {
        if self.0.0.is_null() || !unsafe { IsWindow(Some(self.0)).as_bool() } { return; }
        unsafe {
            let ptr = GetWindowLongPtrW(self.0, GWLP_USERDATA) as *mut RefCell<WindowState>;
            if !ptr.is_null() {
                SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
                let mut st = Box::from_raw(ptr).into_inner();
                st.shutdown_once();
            }
            let _ = DestroyWindow(self.0);
        }
    }
}

pub fn release_single_instance_mutex() {
    let raw = SINGLE_INSTANCE_MUTEX.swap(0, Ordering::SeqCst);
    if raw != 0 { unsafe { let _ = CloseHandle(HANDLE(raw as *mut core::ffi::c_void)); } }
}

struct MutexGuardHandle;
impl Drop for MutexGuardHandle { fn drop(&mut self) { release_single_instance_mutex(); } }

unsafe fn restore_and_activate_window(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
    }
    if with_state(hwnd, |st| {
        st.app.set_window_hidden_to_tray(false);
        st.app.focus_webview();
    })
    .is_none()
    {
        PENDING_ACTIVATE.store(true, Ordering::Release);
    }
}

pub fn run_app(self_test: bool) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        WM_TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let wm_activate = RegisterWindowMessageW(w!("WallPull_ActivateExistingInstance"));
        WM_ACTIVATE_EXISTING.store(wm_activate, Ordering::Relaxed);

        let class_name = w!("WallPullMainWindowClass");
        let _single_instance_guard = if !self_test {
            match CreateMutexW(None, false, w!("Local\\WallPull_SingleInstance_Mutex_v1")) {
                Ok(h_mutex) if GetLastError() == ERROR_ALREADY_EXISTS => {
                    let _ = CloseHandle(h_mutex);
                    for _ in 0..5 {
                        if let Ok(existing) = FindWindowW(class_name, PCWSTR::null()) && !existing.0.is_null() {
                            let mut pid = 0u32;
                            GetWindowThreadProcessId(existing, Some(&mut pid));
                            if pid != 0 { let _ = AllowSetForegroundWindow(pid); }
                            let _ = PostMessageW(Some(existing), wm_activate, WPARAM(0), LPARAM(0));
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(80));
                    }
                    return Ok(());
                }
                Ok(h_mutex) => { SINGLE_INSTANCE_MUTEX.store(h_mutex.0 as isize, Ordering::SeqCst); MutexGuardHandle }
                Err(_) => MutexGuardHandle,
            }
        } else { MutexGuardHandle };

        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW 失败：{e}"))?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(), hIcon: load_resource_icon(hinstance.into(), 1, 48, 48),
            hIconSm: load_resource_icon(hinstance.into(), 1, 16, 16), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), lpszClassName: class_name, ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(), class_name, w!("WallPull"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT, 1280, 860, None, None, Some(hinstance.into()), None,
        ).map_err(|e| format!("创建主窗口失败：{e}"))?;
        let _cleanup = WindowCleanupGuard(hwnd);

        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let _ = SetWindowPos(hwnd, None, 0, 0, (1280 * dpi) / 96, (860 * dpi) / 96, SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED);
        let corner_pref = DWMWCP_ROUND.0 as u32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corner_pref).cast(), size_of::<u32>() as u32);
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });

        let state = Box::new(RefCell::new(WindowState {
            app: AppController::new(hwnd, self_test),
            tray: TrayManager::new(hwnd),
            shutdown_done: false,
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);

        with_state(hwnd, |st| st.app.apply_window_theme(st.app.settings.theme_mode == "dark"));
        let _ = ShowWindow(hwnd, if self_test { SW_SHOWMINNOACTIVE } else { SW_SHOWNORMAL });
        if !self_test && IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = UpdateWindow(hwnd);
        if !self_test { let _ = SetForegroundWindow(hwnd); }

        if let Some(Err(err)) = with_state(hwnd, |st| st.app.init_webview()) {
            if self_test {
                if let Ok(out) = std::env::var("WALLPULL_SELFTEST_OUT") { let _ = std::fs::write(out, format!("SELF_TEST_INIT_ERR: {err}")); }
            } else {
                let text: Vec<u16> = err.encode_utf16().chain(Some(0)).collect();
                let _ = MessageBoxW(Some(hwnd), PCWSTR(text.as_ptr()), w!("WallPull 启动失败"), MB_OK | MB_ICONERROR);
            }
            return Err(err);
        }
        with_state(hwnd, |st| st.app.resize_webview());
        // Periodic idle-scene reaper: frees warm render workers even when no open/close IPC arrives.
        let _ = SetTimer(Some(hwnd), 1, 1000, None);

        let mut msg = MSG::default();
        loop {
            let res = GetMessageW(&mut msg, None, 0, 0).0;
            if res == -1 { return Err(format!("消息循环异常：{}", windows::core::Error::from_thread())); }
            if res == 0 { break; }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCCALCSIZE if wparam.0 != 0 => unsafe {
            let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
            let dpi = GetDpiForWindow(hwnd).max(96);
            let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let (fx, fy) = (GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad, GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad);
            if IsZoomed(hwnd).as_bool() {
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
                    params.rgrc[0] = mi.rcWork;
                }
            } else {
                params.rgrc[0].left += fx; params.rgrc[0].right -= fx; params.rgrc[0].bottom -= fy;
            }
            LRESULT(0)
        },
        WM_NCHITTEST => unsafe {
            let res = DefWindowProcW(hwnd, msg, wparam, lparam);
            if res.0 == HTCLIENT as isize && !IsZoomed(hwnd).as_bool() {
                let mut wr = RECT::default();
                if GetWindowRect(hwnd, &mut wr).is_ok() {
                    let pt = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                    let dpi = GetDpiForWindow(hwnd).max(96);
                    let b = (GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)).max(6);
                    let row = if pt.y >= wr.top && pt.y < wr.top + b { 0 } else if pt.y <= wr.bottom && pt.y > wr.bottom - b { 2 } else { 1 };
                    let col = if pt.x >= wr.left && pt.x < wr.left + b { 0 } else if pt.x <= wr.right && pt.x > wr.right - b { 2 } else { 1 };
                    const GRID: [[u32; 3]; 3] = [[HTTOPLEFT, HTTOP, HTTOPRIGHT], [HTLEFT, HTCLIENT, HTRIGHT], [HTBOTTOMLEFT, HTBOTTOM, HTBOTTOMRIGHT]];
                    return LRESULT(GRID[row][col] as isize);
                }
            }
            res
        },
        WM_GETMINMAXINFO => unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            (mmi.ptMinTrackSize.x, mmi.ptMinTrackSize.y) = ((960 * dpi) / 96, (640 * dpi) / 96);
            LRESULT(0)
        },
        WM_DPICHANGED => unsafe {
            let r = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            if with_state(hwnd, |st| st.app.resize_webview()).is_none() {
                PENDING_RESIZE.store(true, Ordering::Release);
            }
            LRESULT(0)
        },
        WM_SIZE => {
            if with_state(hwnd, |st| {
                st.app.resize_webview();
                st.app.post_json("window.state", json!({ "maximized": unsafe { IsZoomed(hwnd).as_bool() } }), None);
            }).is_none() {
                PENDING_RESIZE.store(true, Ordering::Release);
            }
            LRESULT(0)
        }
        WM_MOVE => { with_state(hwnd, |st| st.app.notify_parent_moved()); LRESULT(0) }
        WM_SETFOCUS => { with_state(hwnd, |st| st.app.focus_webview()); LRESULT(0) }
        WM_TIMER if wparam.0 == 1 => {
            with_state(hwnd, |st| st.app.reap_live_scenes());
            LRESULT(0)
        }
        WM_UI_COMMAND => {
            if with_state(hwnd, |st| st.app.drain_commands()).is_none() {
                PENDING_UI_DRAIN.store(true, Ordering::Release);
            }
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 == crate::boss_key::HOTKEY_ID_BOSS_KEY as usize => {
            if with_state(hwnd, |st| st.app.trigger_boss_key(true, None)).is_none() {
                PENDING_BOSS_KEY.store(true, Ordering::Release);
            }
            LRESULT(0)
        }
        WM_TRAY_CALLBACK => {
            let evt = (lparam.0 & 0xFFFF) as u32;
            if evt == WM_LBUTTONUP || evt == WM_LBUTTONDBLCLK {
                unsafe { restore_and_activate_window(hwnd) };
            } else if evt == WM_RBUTTONUP || evt == WM_CONTEXTMENU {
                let args = with_state(hwnd, |st| {
                    let has_fav = st.app.settings.favorite_ids.iter().any(|id| st.app.wallpapers.contains_key(id));
                    (
                        st.app.settings.theme_mode == "dark",
                        st.app.settings.spark_color.clone(),
                        has_fav,
                        !st.app.wallpapers.is_empty(),
                        st.app.is_boss_mode_active(),
                    )
                });
                if let Some((dark, spark, fav, wp, boss_active)) = args
                    && let Some(cmd) = crate::tray_menu::show_tray_popup_menu(hwnd, dark, &spark, fav, wp, boss_active)
                {
                    match cmd {
                        CMD_TRAY_SHOW => unsafe { restore_and_activate_window(hwnd) },
                        CMD_TRAY_BOSS_KEY => { with_state(hwnd, |st| st.app.trigger_boss_key(false, None)); }
                        CMD_TRAY_RANDOM_FAV => { with_state(hwnd, |st| st.app.apply_random_desktop_from_tray(true)); }
                        CMD_TRAY_RANDOM_ALL => { with_state(hwnd, |st| st.app.apply_random_desktop_from_tray(false)); }
                        CMD_TRAY_OPEN_EXPORT => { with_state(hwnd, |st| st.app.open_export_directory()); }
                        CMD_TRAY_EXIT => { with_state(hwnd, |st| st.app.notify_ui(UiCommand::ExitExplicit)); }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            match with_state(hwnd, |st| {
                if st.app.settings.close_to_tray && !st.app.exiting_explicitly { return true; }
                st.shutdown_once();
                false
            }) {
                Some(true) => {
                    unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
                    let _ = with_state(hwnd, |st| st.app.set_window_hidden_to_tray(true));
                }
                Some(false) => unsafe { let _ = DestroyWindow(hwnd); },
                None => PENDING_CLOSE.store(true, Ordering::Release),
            }
            LRESULT(0)
        }
        WM_DESTROY => { unsafe { let _ = KillTimer(Some(hwnd), 1); PostQuitMessage(0) }; LRESULT(0) }
        WM_NCDESTROY => {
            unsafe {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<WindowState>;
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let mut st = Box::from_raw(ptr).into_inner();
                    st.shutdown_once();
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        other => {
            let (wm_tb, wm_act) = (WM_TASKBAR_CREATED.load(Ordering::Relaxed), WM_ACTIVATE_EXISTING.load(Ordering::Relaxed));
            if wm_tb != 0 && other == wm_tb {
                if with_state(hwnd, |st| st.tray.recreate()).is_none() {
                    PENDING_TASKBAR_RECREATE.store(true, Ordering::Release);
                }
                return LRESULT(0);
            }
            if wm_act != 0 && other == wm_act { unsafe { restore_and_activate_window(hwnd) }; return LRESULT(0); }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
