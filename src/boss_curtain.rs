//! Instant Win32 desktop curtain for Boss Key (Scheme A).
//! Uses `WS_EX_LAYERED` + `SetLayeredWindowAttributes(LWA_ALPHA = 255)` + `WM_PAINT` `BitBlt`,
//! verified on Windows 11 `10.0.28000` to composite opaquely above Wallpaper Engine's
//! `WPEDesktopDX11Window` while remaining click-through and strictly below `SHELLDLL_DefView`.

use crate::boss_key::resolve_windows_default_wallpaper;
use crate::image_capture::load_oriented_image;
use image::{RgbImage, imageops::FilterType};
use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection,
    CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, EnumDisplayMonitors,
    FillRect, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR, InvalidateRect, MONITORINFO,
    PAINTSTRUCT, SRCCOPY, ScreenToClient, SelectObject, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, FindWindowExW, FindWindowW,
    GWLP_USERDATA, GetSystemMetrics, GetWindowLongPtrW, HWND_BOTTOM, HTTRANSPARENT, LWA_ALPHA,
    RegisterClassW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_CHILD,
    WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

const CURTAIN_CLASS: PCWSTR = w!("WallPullBossCurtainClass");
const FALLBACK_BG_COLORREF: u32 = 0x008A_4412; // #12448A in BGR

type ScreenRect = (i32, i32, i32, i32);

#[derive(Clone, Copy, PartialEq, Eq)]
enum CurtainMode {
    ProgmanChild,
    TopLevelAfterIcons,
    BottomFallback,
}

#[derive(Clone, Copy)]
struct CurtainPlacement {
    mode: CurtainMode,
    parent: HWND,
    insert_after: HWND,
}

#[derive(Default)]
struct DibSurface {
    hbmp: HBITMAP,
    width: i32,
    height: i32,
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        if !self.hbmp.0.is_null() {
            // SAFETY: `hbmp` is uniquely owned and never selected into a live DC when dropped.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.hbmp.0));
            }
            self.hbmp = HBITMAP::default();
        }
    }
}

pub struct BossCurtain {
    hwnd: HWND,
    mode: Option<CurtainMode>,
    visible: bool,
    monitors_key: Vec<ScreenRect>,
    virtual_rect: ScreenRect,
    has_wallpaper_dib: bool,
    decoded_image: Arc<Mutex<Option<RgbImage>>>,
    decode_in_flight: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for BossCurtain {
    fn default() -> Self {
        Self {
            hwnd: HWND::default(),
            mode: None,
            visible: false,
            monitors_key: Vec::new(),
            virtual_rect: (0, 0, 0, 0),
            has_wallpaper_dib: false,
            decoded_image: Arc::new(Mutex::new(None)),
            decode_in_flight: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }
}

impl Drop for BossCurtain {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn ensure_class_registered() -> bool {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        // SAFETY: Registers a static window class owned by this module; `CURTAIN_CLASS` is `'static`.
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(curtain_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: CURTAIN_CLASS,
                ..Default::default()
            };
            RegisterClassW(&wc) != 0
        }
    })
}

struct EnumWorkerCtx {
    icons_host: HWND,
}

unsafe extern "system" fn enum_find_worker_with_icons(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to the live stack `EnumWorkerCtx` during `EnumWindows`.
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumWorkerCtx) };
    let child = unsafe { FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) };
    if let Ok(def_view) = child
        && !def_view.0.is_null()
    {
        ctx.icons_host = hwnd;
        return BOOL(0);
    }
    BOOL(1)
}

fn resolve_curtain_placement() -> CurtainPlacement {
    // SAFETY: Read-only Win32 window-hierarchy queries on the UI thread.
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None)
            && !progman.0.is_null()
            && let Ok(def_view) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None)
            && !def_view.0.is_null()
        {
            return CurtainPlacement {
                mode: CurtainMode::ProgmanChild,
                parent: progman,
                insert_after: def_view,
            };
        }
        let mut ctx = EnumWorkerCtx { icons_host: HWND::default() };
        let _ = EnumWindows(Some(enum_find_worker_with_icons), LPARAM(&mut ctx as *mut _ as isize));
        if !ctx.icons_host.0.is_null() {
            return CurtainPlacement {
                mode: CurtainMode::TopLevelAfterIcons,
                parent: HWND::default(),
                insert_after: ctx.icons_host,
            };
        }
    }
    CurtainPlacement {
        mode: CurtainMode::BottomFallback,
        parent: HWND::default(),
        insert_after: HWND_BOTTOM,
    }
}

unsafe extern "system" fn enum_collect_monitors(
    hmon: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    // SAFETY: `lparam` points to the live stack `Vec<ScreenRect>` during `EnumDisplayMonitors`.
    let out = unsafe { &mut *(lparam.0 as *mut Vec<ScreenRect>) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
        let r = info.rcMonitor;
        out.push((r.left, r.top, r.right, r.bottom));
    }
    BOOL(1)
}

fn current_virtual_geometry() -> (ScreenRect, Vec<ScreenRect>) {
    let mut monitors: Vec<ScreenRect> = Vec::new();
    // SAFETY: Collects current display monitor rects in virtual screen coordinates.
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_collect_monitors),
            LPARAM(&mut monitors as *mut _ as isize),
        );
        if monitors.is_empty() {
            monitors.push((vx, vy, vx + vw, vy + vh));
        }
        monitors.sort_unstable();
        ((vx, vy, vw, vh), monitors)
    }
}

fn build_virtual_dib(
    src: &RgbImage,
    virtual_rect: ScreenRect,
    monitors: &[ScreenRect],
) -> Option<DibSurface> {
    let (vx, vy, vw, vh) = virtual_rect;
    if vw <= 0 || vh <= 0 || src.width() == 0 || src.height() == 0 {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: vw,
            biHeight: -vh, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    // SAFETY: Creates a top-down 32-bit BGRX DIB section; caller wraps `hbmp` in `DibSurface`.
    let hbmp = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) }.ok()?;
    if hbmp.0.is_null() || bits_ptr.is_null() {
        return None;
    }
    let total_px = (vw as usize).checked_mul(vh as usize)?;
    // SAFETY: `bits_ptr` points to `total_px * 4` writable bytes allocated by `CreateDIBSection`.
    let dst = unsafe { std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), total_px * 4) };
    dst.fill(0);

    let (sw, sh) = (src.width() as f64, src.height() as f64);
    for &(ml, mt, mr, mb) in monitors {
        let mw = (mr - ml).max(1) as u32;
        let mh = (mb - mt).max(1) as u32;
        let scale = (mw as f64 / sw).max(mh as f64 / sh);
        let scaled_w = (sw * scale).round().max(mw as f64) as u32;
        let scaled_h = (sh * scale).round().max(mh as f64) as u32;
        let resized = image::imageops::resize(src, scaled_w, scaled_h, FilterType::Triangle);
        let off_x = (scaled_w.saturating_sub(mw)) / 2;
        let off_y = (scaled_h.saturating_sub(mh)) / 2;

        let dx0 = (ml - vx).max(0);
        let dy0 = (mt - vy).max(0);
        let copy_w = (mr - vx).min(vw) - dx0;
        let copy_h = (mb - vy).min(vh) - dy0;
        if copy_w <= 0 || copy_h <= 0 {
            continue;
        }
        let r_raw = resized.as_raw();
        let r_stride = (resized.width() as usize) * 3;
        for row in 0..copy_h {
            let sy = (off_y + row as u32).min(resized.height() - 1) as usize;
            let dy = (dy0 + row) as usize;
            let start = (dy * vw as usize + dx0 as usize) * 4;
            let dst_row = &mut dst[start..start + (copy_w as usize) * 4];
            let src_row_off = sy * r_stride + (off_x as usize) * 3;
            for col in 0..copy_w as usize {
                let si = src_row_off + col * 3;
                let di = col * 4;
                dst_row[di] = r_raw[si + 2];
                dst_row[di + 1] = r_raw[si + 1];
                dst_row[di + 2] = r_raw[si];
                dst_row[di + 3] = 255;
            }
        }
    }
    Some(DibSurface { hbmp, width: vw, height: vh })
}

unsafe extern "system" fn curtain_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: Standard BeginPaint/EndPaint cycle reading owned `DibSurface` on the UI thread.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const DibSurface;
                let mut painted = false;
                if !ptr.is_null() {
                    let st = &*ptr;
                    if !st.hbmp.0.is_null() && st.width > 0 && st.height > 0 {
                        let mem_dc = CreateCompatibleDC(Some(hdc));
                        if !mem_dc.0.is_null() {
                            let old = SelectObject(mem_dc, HGDIOBJ(st.hbmp.0));
                            let _ = BitBlt(hdc, 0, 0, st.width, st.height, Some(mem_dc), 0, 0, SRCCOPY);
                            let _ = SelectObject(mem_dc, old);
                            let _ = DeleteDC(mem_dc);
                            painted = true;
                        }
                    }
                }
                if !painted {
                    let brush = CreateSolidBrush(COLORREF(FALLBACK_BG_COLORREF));
                    let _ = FillRect(hdc, &ps.rcPaint, brush);
                    let _ = DeleteObject(HGDIOBJ(brush.0));
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl BossCurtain {
    pub fn show(&mut self, on_image_ready: impl Fn() + Send + 'static) {
        if !ensure_class_registered() {
            return;
        }
        let placement = resolve_curtain_placement();
        if self.mode != Some(placement.mode) || self.hwnd.0.is_null() {
            self.destroy_hwnd_only();
            let style = match placement.mode {
                CurtainMode::ProgmanChild => WS_CHILD | WS_CLIPSIBLINGS,
                CurtainMode::TopLevelAfterIcons | CurtainMode::BottomFallback => WS_POPUP,
            };
            let ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            // SAFETY: Creates our layered click-through curtain HWND owned by the UI thread.
            let hwnd = unsafe {
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                CreateWindowExW(
                    ex_style,
                    CURTAIN_CLASS,
                    w!("WallPullBossCurtain"),
                    style,
                    0,
                    0,
                    1,
                    1,
                    if placement.parent.0.is_null() { None } else { Some(placement.parent) },
                    None,
                    Some(hinst.into()),
                    None,
                )
            };
            let Ok(hwnd) = hwnd else { return };
            let state = Box::new(DibSurface::default());
            // SAFETY: Uses `SetLayeredWindowAttributes(LWA_ALPHA = 255)` exclusively so DWM
            // composites `WM_PAINT` `BitBlt` opaquely above `WPEDesktopDX11Window`.
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            }
            self.hwnd = hwnd;
            self.mode = Some(placement.mode);
            self.has_wallpaper_dib = false;
        }

        let (vrect, monitors) = current_virtual_geometry();
        let geom_changed = self.virtual_rect != vrect || self.monitors_key != monitors;
        self.virtual_rect = vrect;
        self.monitors_key = monitors;
        if geom_changed || !self.has_wallpaper_dib {
            self.rebuild_bitmap_if_decoded();
        }
        if !self.has_wallpaper_dib {
            self.spawn_decode_if_needed(on_image_ready);
        }

        let (mut wx, mut wy, vw, vh) = vrect;
        if placement.mode == CurtainMode::ProgmanChild {
            let mut pt = POINT { x: wx, y: wy };
            // SAFETY: Maps virtual desktop origin into `Progman` client coordinates.
            unsafe {
                let _ = ScreenToClient(placement.parent, &mut pt);
            }
            wx = pt.x;
            wy = pt.y;
        }
        // SAFETY: Places curtain strictly behind `SHELLDLL_DefView` (or bottom fallback) and paints immediately.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(placement.insert_after),
                wx,
                wy,
                vw,
                vh,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = UpdateWindow(self.hwnd);
        }
        self.visible = true;
    }

    pub fn hide(&mut self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: Hides our own UI-thread curtain window immediately.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.visible = false;
    }

    pub fn on_decoded_image_ready(&mut self) {
        self.rebuild_bitmap_if_decoded();
        if self.visible && !self.hwnd.0.is_null() {
            // SAFETY: Repaints the curtain immediately with the newly decoded default wallpaper DIB.
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
                let _ = UpdateWindow(self.hwnd);
            }
        }
    }

    pub fn prewarm_image(&self, on_image_ready: impl Fn() + Send + 'static) {
        self.spawn_decode_if_needed(on_image_ready);
    }

    fn spawn_decode_if_needed(&self, on_image_ready: impl Fn() + Send + 'static) {
        if self.decoded_image.lock().ok().is_some_and(|g| g.is_some()) {
            return;
        }
        if self
            .decode_in_flight
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let slot = Arc::clone(&self.decoded_image);
        let flag = Arc::clone(&self.decode_in_flight);
        std::thread::spawn(move || {
            let decoded = resolve_windows_default_wallpaper()
                .ok()
                .and_then(|p| load_oriented_image(&p).ok())
                .map(|img| img.to_rgb8());
            if let Some(rgb) = decoded
                && let Ok(mut g) = slot.lock()
            {
                *g = Some(rgb);
                drop(g);
                flag.store(false, std::sync::atomic::Ordering::SeqCst);
                on_image_ready();
            } else {
                flag.store(false, std::sync::atomic::Ordering::SeqCst);
            }
        });
    }

    fn rebuild_bitmap_if_decoded(&mut self) {
        if self.hwnd.0.is_null() || self.virtual_rect.2 <= 0 || self.virtual_rect.3 <= 0 {
            return;
        }
        let built = self
            .decoded_image
            .lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|img| build_virtual_dib(img, self.virtual_rect, &self.monitors_key)));
        let Some(mut next_surface) = built else { return };
        // SAFETY: Swaps the owned `DibSurface` on the UI thread; the previous bitmap drops cleanly.
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut DibSurface;
            if !ptr.is_null() {
                std::ptr::swap(ptr, &mut next_surface);
                self.has_wallpaper_dib = true;
            }
        }
    }

    fn destroy_hwnd_only(&mut self) {
        if !self.hwnd.0.is_null() {
            let hwnd = self.hwnd;
            self.hwnd = HWND::default();
            self.mode = None;
            self.visible = false;
            self.has_wallpaper_dib = false;
            // SAFETY: Frees `DibSurface` before destroying our curtain HWND on the UI thread.
            unsafe {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DibSurface;
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    pub fn destroy(&mut self) {
        self.destroy_hwnd_only();
    }
}
