use crate::tray::{CMD_TRAY_BOSS_KEY, CMD_TRAY_EXIT, CMD_TRAY_OPEN_EXPORT, CMD_TRAY_RANDOM_ALL, CMD_TRAY_RANDOM_FAV, CMD_TRAY_SHOW};
use std::cell::Cell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWM_WINDOW_CORNER_PREFERENCE, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    AddFontMemResourceEx, BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontW, CreatePen, CreateSolidBrush, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, Ellipse, EndPaint, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FillRect,
    GetMonitorInfoW, HBRUSH, HFONT, HPEN, InvalidateRect, LineTo, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, MoveToEx, PAINTSTRUCT, PS_NULL, PS_SOLID, RoundRect, SRCCOPY, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE, VK_LBUTTON,
    VK_RBUTTON, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

static CLASS_INIT: Once = Once::new();
static TRAY_FONT_LOADED: OnceLock<bool> = OnceLock::new();
static MENU_OPEN_GUARD: AtomicBool = AtomicBool::new(false);
static TRAY_FONT_BYTES: &[u8] = include_bytes!("../Assets/tray_misans.ttf");
const MENU_CLASS_NAME: PCWSTR = w!("WallPullModernTrayMenu");

fn ensure_tray_font_loaded() -> bool {
    *TRAY_FONT_LOADED.get_or_init(|| {
        let mut count = 0u32;
        let h = unsafe { AddFontMemResourceEx(TRAY_FONT_BYTES.as_ptr().cast(), TRAY_FONT_BYTES.len() as u32, None, std::ptr::from_mut(&mut count).cast_const()) };
        !h.is_invalid() && count > 0
    })
}

enum MenuEntryKind {
    Action { cmd: u32, label_w: Vec<u16>, enabled: bool, primary_dot: bool, danger: bool },
    Separator,
}
struct MenuRowRect { kind: MenuEntryKind, rect: RECT }

struct GdiResources {
    font: HFONT, null_pen: HPEN, sep_pen: HPEN, bg_brush: HBRUSH, hover_brush: HBRUSH,
    danger_hover_brush: HBRUSH, dot_brush: HBRUSH, fg_col: COLORREF, muted_col: COLORREF, danger_col: COLORREF,
}

impl GdiResources {
    unsafe fn new(is_dark: bool, accent: (u8, u8, u8), scale: f32) -> Self {
        let (bg, fg, muted, sep, danger) = if is_dark {
            ((32, 32, 38), (244, 244, 248), (110, 110, 124), (52, 52, 62), (248, 113, 113))
        } else {
            ((255, 255, 255), (24, 24, 28), (156, 156, 168), (232, 232, 238), (220, 38, 38))
        };
        let hover = blend_rgb(bg, accent, if is_dark { 0.22 } else { 0.10 });
        let danger_hover = blend_rgb(bg, (239, 68, 68), if is_dark { 0.20 } else { 0.10 });
        let family = if ensure_tray_font_loaded() { "WallPullMiSans" } else { "Microsoft YaHei UI" };
        let font_w: Vec<u16> = OsStr::new(family).encode_wide().chain(Some(0)).collect();
        unsafe {
            Self {
                font: CreateFontW(-scale_px(16, scale), 0, 0, 0, 500, 0, 0, 0, FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), CLEARTYPE_QUALITY, 0, PCWSTR(font_w.as_ptr())),
                null_pen: CreatePen(PS_NULL, 0, COLORREF(0)),
                sep_pen: CreatePen(PS_SOLID, 1, rgb_to_colorref(sep.0, sep.1, sep.2)),
                bg_brush: CreateSolidBrush(rgb_to_colorref(bg.0, bg.1, bg.2)),
                hover_brush: CreateSolidBrush(rgb_to_colorref(hover.0, hover.1, hover.2)),
                danger_hover_brush: CreateSolidBrush(rgb_to_colorref(danger_hover.0, danger_hover.1, danger_hover.2)),
                dot_brush: CreateSolidBrush(rgb_to_colorref(accent.0, accent.1, accent.2)),
                fg_col: rgb_to_colorref(fg.0, fg.1, fg.2),
                muted_col: rgb_to_colorref(muted.0, muted.1, muted.2),
                danger_col: rgb_to_colorref(danger.0, danger.1, danger.2),
            }
        }
    }
}

impl Drop for GdiResources {
    fn drop(&mut self) {
        unsafe {
            for obj in [self.font.into(), self.null_pen.into(), self.sep_pen.into(), self.bg_brush.into(), self.hover_brush.into(), self.danger_hover_brush.into(), self.dot_brush.into()] {
                let _ = DeleteObject(obj);
            }
        }
    }
}

struct PopupState {
    rows: Vec<MenuRowRect>,
    hovered: Cell<Option<usize>>,
    selected_cmd: Cell<Option<u32>>,
    done: Cell<bool>,
    ready: Cell<bool>,
    mouse_was_up: Cell<bool>,
    tracking_mouse: Cell<bool>,
    scale: f32,
    gdi: GdiResources,
}

pub fn parse_hex_rgb(hex: &str) -> (u8, u8, u8) {
    let t = hex.trim().trim_start_matches('#');
    if t.is_ascii()
        && t.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&t[0..2], 16),
            u8::from_str_radix(&t[2..4], 16),
            u8::from_str_radix(&t[4..6], 16),
        )
    {
        return (r, g, b);
    }
    (124, 58, 237)
}

#[inline]
const fn rgb_to_colorref(r: u8, g: u8, b: u8) -> COLORREF { COLORREF(((b as u32) << 16) | ((g as u32) << 8) | (r as u32)) }

#[inline]
fn blend_rgb(bg: (u8, u8, u8), fg: (u8, u8, u8), alpha: f32) -> (u8, u8, u8) {
    let a = alpha.clamp(0.0, 1.0);
    ((bg.0 as f32 * (1.0 - a) + fg.0 as f32 * a).round() as u8, (bg.1 as f32 * (1.0 - a) + fg.1 as f32 * a).round() as u8, (bg.2 as f32 * (1.0 - a) + fg.2 as f32 * a).round() as u8)
}

#[inline]
fn scale_px(base: i32, scale: f32) -> i32 { ((base as f32) * scale).round().max(1.0) as i32 }

fn ensure_class_registered() {
    CLASS_INIT.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(tray_menu_wnd_proc), hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: MENU_CLASS_NAME, ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

fn action_row(cmd: u32, label: &str, enabled: bool, primary_dot: bool, danger: bool) -> MenuEntryKind {
    MenuEntryKind::Action { cmd, label_w: OsStr::new(label).encode_wide().collect(), enabled, primary_dot, danger }
}

pub fn show_tray_popup_menu(
    owner_hwnd: HWND,
    is_dark: bool,
    spark_color_hex: &str,
    has_favorites: bool,
    has_wallpapers: bool,
    boss_mode_active: bool,
) -> Option<u32> {
    if MENU_OPEN_GUARD.swap(true, Ordering::AcqRel) { return None; }
    struct ResetGuard;
    impl Drop for ResetGuard { fn drop(&mut self) { MENU_OPEN_GUARD.store(false, Ordering::Release); } }
    let _guard = ResetGuard;
    ensure_class_registered();

    unsafe {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
        let dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x >= 96 { dpi_x }
            else if !owner_hwnd.0.is_null() { GetDpiForWindow(owner_hwnd) } else { 96 };
        let scale = (dpi.max(96) as f32) / 96.0;
        let (pad, menu_w, row_h, sep_h) = (scale_px(8, scale), scale_px(268, scale), scale_px(38, scale), scale_px(11, scale));

        let boss_label = if boss_mode_active { "老板键：恢复原桌面壁纸" } else { "老板键：切回系统默认壁纸" };
        let entries = [
            action_row(CMD_TRAY_SHOW, "显示 WallPull 主窗口", true, true, false), MenuEntryKind::Separator,
            action_row(CMD_TRAY_BOSS_KEY, boss_label, true, boss_mode_active, false),
            action_row(CMD_TRAY_RANDOM_FAV, "随机设为桌面（收藏壁纸）", has_favorites, false, false),
            action_row(CMD_TRAY_RANDOM_ALL, "随机设为桌面（全库抽取）", has_wallpapers, false, false),
            action_row(CMD_TRAY_OPEN_EXPORT, "打开默认导出目录", true, false, false), MenuEntryKind::Separator,
            action_row(CMD_TRAY_EXIT, "彻底退出 WallPull", true, false, true),
        ];
        let (mut y, mut rows) = (pad, Vec::with_capacity(entries.len()));
        for kind in entries {
            let h = if matches!(kind, MenuEntryKind::Separator) { sep_h } else { row_h };
            rows.push(MenuRowRect { kind, rect: RECT { left: pad, top: y, right: menu_w - pad, bottom: y + h } });
            y += h;
        }
        let menu_h = y + pad;

        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (x, pos_y) = if GetMonitorInfoW(monitor, &mut mi).as_bool() {
            let (w, m) = (mi.rcWork, scale_px(8, scale));
            (
                (if cursor.x + menu_w <= w.right - m { cursor.x } else { cursor.x - menu_w }).clamp(w.left + m, (w.right - menu_w - m).max(w.left + m)),
                (if cursor.y - menu_h >= w.top + m { cursor.y - menu_h } else { cursor.y }).clamp(w.top + m, (w.bottom - menu_h - m).max(w.top + m)),
            )
        } else { (cursor.x, cursor.y - menu_h) };

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let Ok(popup_hwnd) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, MENU_CLASS_NAME, w!(""), WS_POPUP, x, pos_y, menu_w, menu_h, Some(owner_hwnd), None, Some(hinst.into()), None) else { return None };

        let state_ptr = Box::into_raw(Box::new(PopupState {
            rows,
            hovered: Cell::new(None),
            selected_cmd: Cell::new(None),
            done: Cell::new(false),
            ready: Cell::new(false),
            mouse_was_up: Cell::new(false),
            tracking_mouse: Cell::new(false),
            scale,
            gdi: GdiResources::new(is_dark, parse_hex_rgb(spark_color_hex), scale),
        }));
        SetWindowLongPtrW(popup_hwnd, GWLP_USERDATA, state_ptr as isize);

        let (dark_val, corner, border) = (i32::from(is_dark), DWMWCP_ROUND, if is_dark { rgb_to_colorref(58, 58, 68) } else { rgb_to_colorref(228, 228, 234) });
        let _ = DwmSetWindowAttribute(popup_hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark_val).cast(), size_of::<i32>() as u32);
        let _ = DwmSetWindowAttribute(popup_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corner).cast(), size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32);
        let _ = DwmSetWindowAttribute(popup_hwnd, DWMWA_BORDER_COLOR, (&raw const border).cast(), size_of::<COLORREF>() as u32);

        let _ = ShowWindow(popup_hwnd, SW_SHOW);
        let _ = SetForegroundWindow(popup_hwnd);
        let state = &*state_ptr;
        state.ready.set(true);
        let timer_id = SetTimer(Some(popup_hwnd), 1, 80, None);

        let mut msg = MSG::default();
        while !state.done.get() {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    state.done.set(true);
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if state.done.get() { break; }
            }
            if !state.done.get() { let _ = WaitMessage(); }
        }
        if timer_id != 0 { let _ = KillTimer(Some(popup_hwnd), 1); }
        SetWindowLongPtrW(popup_hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(popup_hwnd);
        let result = Box::from_raw(state_ptr).selected_cmd.get();
        if !owner_hwnd.0.is_null() { let _ = PostMessageW(Some(owner_hwnd), WM_NULL, WPARAM(0), LPARAM(0)); }
        result
    }
}

fn hit_test_row(state: &PopupState, x: i32, y: i32) -> Option<usize> {
    state.rows.iter().enumerate().find_map(|(i, r)| match r.kind {
        MenuEntryKind::Action { enabled: true, .. } if x >= r.rect.left && x < r.rect.right && y >= r.rect.top && y < r.rect.bottom => Some(i),
        _ => None,
    })
}

fn step_focus_row(state: &PopupState, dir: isize) -> Option<usize> {
    let enabled: Vec<usize> = state.rows.iter().enumerate().filter_map(|(i, r)| matches!(r.kind, MenuEntryKind::Action { enabled: true, .. }).then_some(i)).collect();
    if enabled.is_empty() { return None; }
    let Some(cur) = state.hovered.get() else { return Some(if dir >= 0 { enabled[0] } else { *enabled.last()? }) };
    let pos = enabled.iter().position(|&i| i == cur).unwrap_or(0) as isize;
    Some(enabled[(pos + dir).rem_euclid(enabled.len() as isize) as usize])
}

unsafe fn paint_menu(hwnd: HWND, state: &PopupState) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    if hdc.0.is_null() { return; }
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    let (w, h) = ((client.right - client.left).max(1), (client.bottom - client.top).max(1));

    unsafe {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let bmp = if !mem_dc.0.is_null() { CreateCompatibleBitmap(hdc, w, h) } else { Default::default() };
        if mem_dc.0.is_null() || bmp.0.is_null() {
            if !bmp.0.is_null() { let _ = DeleteObject(bmp.into()); }
            if !mem_dc.0.is_null() { let _ = DeleteDC(mem_dc); }
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        let (old_bmp, g) = (SelectObject(mem_dc, bmp.into()), &state.gdi);
        let _ = FillRect(mem_dc, &client, g.bg_brush);
        let _ = SetBkMode(mem_dc, TRANSPARENT);
        let old_f = SelectObject(mem_dc, g.font.into());
        let (pill_r, dot_sz, inset, dot_gap, sep_m) = (scale_px(10, state.scale) * 2, scale_px(7, state.scale), scale_px(14, state.scale), scale_px(10, state.scale), scale_px(12, state.scale));

        for (idx, row) in state.rows.iter().enumerate() {
            match &row.kind {
                MenuEntryKind::Separator => {
                    let mid_y = (row.rect.top + row.rect.bottom) / 2;
                    let old_p = SelectObject(mem_dc, g.sep_pen.into());
                    let _ = MoveToEx(mem_dc, row.rect.left + sep_m, mid_y, None);
                    let _ = LineTo(mem_dc, row.rect.right - sep_m, mid_y);
                    SelectObject(mem_dc, old_p);
                }
                MenuEntryKind::Action { label_w, enabled, primary_dot, danger, .. } => {
                    let is_hovered = state.hovered.get() == Some(idx) && *enabled;
                    if is_hovered {
                        let (old_p, old_b) = (SelectObject(mem_dc, g.null_pen.into()), SelectObject(mem_dc, (if *danger { g.danger_hover_brush } else { g.hover_brush }).into()));
                        let _ = RoundRect(mem_dc, row.rect.left, row.rect.top, row.rect.right, row.rect.bottom, pill_r, pill_r);
                        SelectObject(mem_dc, old_b); SelectObject(mem_dc, old_p);
                    }
                    let _ = SetTextColor(mem_dc, if !*enabled { g.muted_col } else if *danger && is_hovered { g.danger_col } else { g.fg_col });
                    let mut text_left = row.rect.left + inset;
                    if *primary_dot {
                        let (old_p, old_b) = (SelectObject(mem_dc, g.null_pen.into()), SelectObject(mem_dc, g.dot_brush.into()));
                        let (cy, r0) = ((row.rect.top + row.rect.bottom) / 2, dot_sz / 2);
                        let cx = text_left + r0;
                        let _ = Ellipse(mem_dc, cx - r0, cy - r0, cx + r0 + (dot_sz & 1), cy + r0 + (dot_sz & 1));
                        SelectObject(mem_dc, old_b); SelectObject(mem_dc, old_p);
                        text_left += dot_sz + dot_gap;
                    }
                    let mut tr = RECT { left: text_left, top: row.rect.top, right: row.rect.right - inset, bottom: row.rect.bottom };
                    let mut text_buf = label_w.clone();
                    let _ = DrawTextW(mem_dc, &mut text_buf, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                }
            }
        }
        SelectObject(mem_dc, old_f);
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn tray_menu_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const PopupState;
    if ptr.is_null() { return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }; }
    let state = unsafe { &*ptr };
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => { unsafe { paint_menu(hwnd, state) }; LRESULT(0) }
        WM_MOUSEMOVE => {
            if !state.tracking_mouse.get() {
                state.tracking_mouse.set(true);
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = unsafe { TrackMouseEvent(&mut tme) };
            }
            let hit = hit_test_row(state, (lparam.0 & 0xFFFF) as i16 as i32, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32);
            if hit != state.hovered.get() {
                state.hovered.set(hit);
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse.set(false);
            if state.hovered.take().is_some() { let _ = unsafe { InvalidateRect(Some(hwnd), None, false) }; }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(idx) = hit_test_row(state, (lparam.0 & 0xFFFF) as i16 as i32, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32)
                && let MenuEntryKind::Action { cmd, enabled: true, .. } = state.rows[idx].kind
            {
                state.selected_cmd.set(Some(cmd));
            }
            state.done.set(true);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                state.selected_cmd.set(None);
                state.done.set(true);
            } else if vk == VK_DOWN.0 || vk == VK_UP.0 {
                state.hovered.set(step_focus_row(state, if vk == VK_DOWN.0 { 1 } else { -1 }));
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            } else if vk == VK_RETURN.0
                && let Some(idx) = state.hovered.get()
                && let MenuEntryKind::Action { cmd, enabled: true, .. } = state.rows[idx].kind
            {
                state.selected_cmd.set(Some(cmd));
                state.done.set(true);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if state.ready.get() && (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE { state.done.set(true); }
            LRESULT(0)
        }
        WM_TIMER => {
            if state.ready.get() {
                if (unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) } as u16 & 0x8000) != 0 {
                    state.selected_cmd.set(None);
                    state.done.set(true);
                } else {
                    let l_down = (unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } as u16 & 0x8000) != 0;
                    let r_down = (unsafe { GetAsyncKeyState(i32::from(VK_RBUTTON.0)) } as u16 & 0x8000) != 0;
                    if !l_down && !r_down {
                        state.mouse_was_up.set(true);
                    } else if state.mouse_was_up.get() {
                        let (mut pt, mut wr) = (POINT::default(), RECT::default());
                        if unsafe { GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok() }
                            && (pt.x < wr.left || pt.x >= wr.right || pt.y < wr.top || pt.y >= wr.bottom)
                        {
                            state.done.set(true);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_RBUTTONUP | WM_DESTROY => { state.done.set(true); LRESULT(0) }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_hex_and_converts_bgr_colorref() {
        assert_eq!((parse_hex_rgb("#2563eb"), parse_hex_rgb("invalid"), rgb_to_colorref(37, 99, 235).0, blend_rgb((255, 255, 255), (0, 0, 0), 0.10)), ((37, 99, 235), (124, 58, 237), 0x00EB6325, (230, 230, 230)));
    }

    #[test]
    fn parse_hex_rgb_rejects_multibyte_utf8_without_panicking() {
        assert_eq!(parse_hex_rgb("#汉字"), (124, 58, 237));
        assert_eq!(parse_hex_rgb("颜色"), (124, 58, 237));
    }
}
