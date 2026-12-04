use crate::actions::{
    LegacyArchiveMigrationReport, SceneRecordOptions, archive_wallpapers_offline,
    capture_scene_snapshot_png, clean_track_title,
    collect_archived_workshop_ids, convert_toolbox_media, decode_base64_bytes,
    export_wallpaper_audio, export_wallpapers, format_byte_size, get_migration_status,
    get_safe_file_name, get_unique_destination_path, import_local_wallpaper_bytes,
    import_local_wallpaper_file, is_archived_offline, migrate_legacy_we_archives,
    migrate_workshop_with_junction, open_explorer_path, open_external_url,
    open_steam_workshop_page, open_wallpaper_folder, pick_local_wallpaper_files,
    pick_save_mp4_path, pick_toolbox_media_files, record_scene_to_video,
    recycle_workshop_wallpapers, resolve_archive_directory, resolve_primary_workshop_root,
    resolve_target_items, slim_workshop_videos, unpack_external_packages,
};
use crate::clipboard::{copy_media_to_clipboard, copy_text_to_clipboard};
use crate::duplicates::analyze_duplicates;
use crate::image_capture::{
    copy_png_bytes_to_clipboard, crop_image_file_normalized, crop_png_bytes_normalized,
    decode_base64_png_data_url, sanitize_png_stem, save_png_bytes_to_dir,
};
use crate::live_scene::LiveScenes;
use crate::localsend::{
    LocalSendEvent, LocalSendHub, OutgoingTransferFile, SendProgressInfo, SendTransferError,
    TransferSource, ensure_ios_compatible_mp4, mime_for_path,
};
use crate::media::{detect_ffmpeg_status, set_custom_ffmpeg_override};
use crate::models::{
    AppSettings, AudioTrackPayload, GpuAdapterInfo, ItemPrecomputedMeta, TrustedLanPeer,
    WallpaperItem, WallpaperPayloadItem, WallpaperScanReport, WorkshopExtraMetadata,
    canonical_path_key, clean_path_str, is_metadata_reparse, strip_verbatim_prefix,
};
use crate::process_runner::CANCELLED_ERR;
use crate::scanner::{
    compute_items_meta, compute_items_meta_with_cache, inspect_workshop_extra,
    scan_single_imported_dir, scan_wallpapers, scan_wallpapers_with_progress,
};
use crate::scene_studio::{SceneStudioSession, has_inspectable_2d_scene, open_studio_session};
use crate::settings::{
    append_managed_roots, cache_root, calculate_cache_size_bytes, clear_media_cache,
    clear_media_cache_at, default_cache_root, get_gpu_adapters, imported_wallpapers_root,
    load_settings_from, locate_workshop_roots, preferred_tools_dir,
    resolve_configured_workshop_roots, sanitize_settings, save_settings_to,
    set_custom_cache_override, settings_file_path,
};
use crate::tray_actions::{next_random_seed, pick_random_wallpaper};
use crate::we_bridge::{
    apply_custom_image, apply_wallpaper_item, apply_wallpaper_properties,
    find_process_ids_by_names, resolve_wallpaper_asset_path,
};
use include_dir::{Dir, include_dir};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoTaskMemPWSTR, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};
use windows::Win32::Foundation::{
    E_POINTER, HANDLE, HWND, LPARAM, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW,
    FindNextChangeNotification,
};
use windows::Win32::System::Threading::WaitForMultipleObjects;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GetForegroundWindow, IsZoomed,
    PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, ShowWindowAsync, WM_APP, WM_CLOSE,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

static DIST_DIR: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/frontend/dist");
pub const WM_UI_COMMAND: u32 = WM_APP + 1;
static NEXT_WEB_DEFERRAL_ID: AtomicU64 = AtomicU64::new(1);

type StudioMemSlot = Arc<Mutex<Option<(u64, Arc<Vec<u8>>)>>>;
type CatalogQueue = Arc<(Mutex<Option<Vec<WallpaperItem>>>, Condvar)>;

thread_local! {
    static PENDING_WEB_DEFERRALS: RefCell<HashMap<u64, ICoreWebView2Deferral>> = RefCell::new(HashMap::new());
}

#[derive(Clone)]
struct UiSender {
    tx: mpsc::Sender<UiCommand>,
    hwnd: isize,
    wake_posted: Arc<AtomicBool>,
}

impl UiSender {
    fn send(&self, cmd: UiCommand) {
        let _ = self.tx.send(cmd);
        if !self.wake_posted.swap(true, Ordering::SeqCst) {
            let hwnd = HWND(self.hwnd as *mut core::ffi::c_void);
            // SAFETY: PostMessageW is thread-safe and safely ignored if HWND is already closed.
            unsafe { let _ = PostMessageW(Some(hwnd), WM_UI_COMMAND, WPARAM(0), LPARAM(0)); }
        }
    }
    fn post(&self, msg_type: &str, payload: Value, request_id: Option<String>) {
        self.send(UiCommand::PostJson { msg_type: msg_type.to_string(), payload, request_id });
    }
    fn action(&self, message: impl Into<String>, request_id: Option<String>) {
        self.post("wallpapers.action.result", json!({ "message": message.into() }), request_id);
    }
    fn error(&self, message: impl Into<String>, request_id: Option<String>) {
        self.post("error", json!({ "message": message.into() }), request_id);
    }
}

pub enum UiCommand {
    PostJson { msg_type: String, payload: Value, request_id: Option<String> },
    PostRawJson(String),
    SceneLiveChanged(u64),
    ScanBatch { request_id: Option<String>, scan_gen: u64, items: Vec<WallpaperItem>, metas: HashMap<String, ItemPrecomputedMeta> },
    ScanCompleted { request_id: Option<String>, scan_gen: u64, items: Vec<WallpaperItem>, metas: HashMap<String, ItemPrecomputedMeta>, report: WallpaperScanReport, detected_roots: Vec<String> },
    WatcherSyncCompleted { scan_gen: u64, items: Vec<WallpaperItem>, metas: HashMap<String, ItemPrecomputedMeta>, report: WallpaperScanReport, detected_roots: Vec<String> },
    ArchiveOfflineCompleted { request_id: Option<String>, items: Vec<WallpaperItem>, archived_ids: Vec<String>, dest_dir: String },
    LegacyArchiveMigrated(LegacyArchiveMigrationReport),
    StudioExportCompleted { request_id: Option<String>, result: Result<String, String> },
    RefreshScanRequested { request_id: Option<String>, force: bool },
    DeleteCompleted { request_id: Option<String>, deleted_dirs: HashSet<String>, recycled_count: usize, total_targets: usize, freed_bytes: i64 },
    PickedWorkshopRoot { request_id: Option<String>, path: Option<String> },
    PickedExportDir { request_id: Option<String>, path: Option<String> },
    PickedFfmpegPath { request_id: Option<String>, path: Option<String> },
    PickedCacheDir { request_id: Option<String>, path: Option<String> },
    CompleteWebResourceDeferral(u64),
    ExportWithPicker { request_id: Option<String>, ids: Vec<String>, format: Option<String>, asset_index: Option<usize> },
    StartPickedExport { request_id: Option<String>, ids: Vec<String>, dest: PathBuf, format: Option<String>, asset_index: Option<usize> },
    ExecuteJunctionMigration { request_id: Option<String>, primary_root: String, dest_dir: PathBuf },
    StudioOpened { request_id: Option<String>, studio_gen: u64, wallpaper_id: String, title: String, session: Arc<SceneStudioSession>, preview_url: String, baseline_url: String, width: i32, height: i32, has_pixels: bool },
    StudioPreviewReady { request_id: Option<String>, studio_gen: u64, wallpaper_id: String, preview_url: String, width: i32, height: i32, has_pixels: bool },
    ApplyCacheSize(i64),
    ClearCacheCompleted { request_id: Option<String>, freed_mb: f64, after_bytes: i64 },
    DetectWorkshopCompleted { request_id: Option<String>, detected: Vec<String> },
    SetDesktopCompleted { request_id: Option<String>, title: String, result: Result<bool, String> },
    LanTrustUpdated(Vec<TrustedLanPeer>),
    WallpaperImported { items: Vec<WallpaperItem>, metas: HashMap<String, ItemPrecomputedMeta>, title: String, sender_alias: String, apply_desktop: bool },
    RemoteApplyRequested { item_id: String, asset_index: Option<usize>, sender_alias: String },
    LocalWallpapersImported { request_id: Option<String>, items: Vec<WallpaperItem>, metas: HashMap<String, ItemPrecomputedMeta> },
    ApplyCloudUpdateRestart { exe_path: PathBuf },
    SelfTestTimeout,
    ExitExplicit,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BridgeEnvelope<T: Serialize> {
    version: i32,
    #[serde(rename = "type")]
    msg_type: String,
    request_id: Option<String>,
    payload: T,
}

pub struct AppController {
    pub hwnd: HWND,
    pub environment: Option<ICoreWebView2Environment>,
    pub controller: Option<ICoreWebView2Controller>,
    pub webview: Option<ICoreWebView2>,
    tx: mpsc::Sender<UiCommand>,
    rx: mpsc::Receiver<UiCommand>,
    ui_wake_posted: Arc<AtomicBool>,
    pub settings: AppSettings,
    pub wallpapers: HashMap<String, WallpaperItem>,
    precomputed_meta: HashMap<String, ItemPrecomputedMeta>,
    streamed_scan_stamps: HashMap<String, WallpaperSyncStamp>,
    detected_roots: Vec<String>,
    scene_pkg_map: Arc<RwLock<HashMap<String, PathBuf>>>,
    gpu_adapters: Vec<GpuAdapterInfo>,
    active_hw_accel: String,
    mapped_hosts: HashMap<String, String>,
    watcher_roots: Arc<Mutex<Vec<String>>>,
    watcher_export_dir: Arc<Mutex<String>>,
    scan_busy: Arc<AtomicBool>,
    scan_gen: Arc<AtomicU64>,
    scan_cancel: Arc<AtomicBool>,
    watcher_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    watcher_stop: Arc<AtomicBool>,
    export_cancel: Arc<AtomicBool>,
    export_gen: Arc<AtomicU64>,
    export_busy: Arc<AtomicBool>,
    toolbox_busy: Arc<AtomicBool>,
    toolbox_cancel: Arc<AtomicBool>,
    update_busy: Arc<AtomicBool>,
    update_cancel: Arc<AtomicBool>,
    upscaler_dl_busy: Arc<AtomicBool>,
    upscaler_dl_cancel: Arc<AtomicBool>,
    studio_session: Option<(String, Arc<SceneStudioSession>)>,
    studio_gen: Arc<AtomicU64>,
    studio_preview_bytes: StudioMemSlot,
    studio_baseline_bytes: StudioMemSlot,
    live_scenes: LiveScenes,
    localsend: Arc<LocalSendHub>,
    localsend_catalog_queue: CatalogQueue,
    last_random_desktop_id: Option<String>,
    pub exiting_explicitly: bool,
    pub self_test: bool,
}

impl AppController {
    fn ui(&self) -> UiSender {
        UiSender { tx: self.tx.clone(), hwnd: self.hwnd.0 as isize, wake_posted: self.ui_wake_posted.clone() }
    }

    pub fn new(hwnd: HWND, self_test: bool) -> Box<Self> {
        let (tx, rx) = mpsc::channel();
        let ui_wake_posted = Arc::new(AtomicBool::new(false));
        let settings = load_settings_from(&settings_file_path());
        set_custom_cache_override(settings.custom_cache_directory.as_deref());
        set_custom_ffmpeg_override(settings.custom_ffmpeg_path.as_deref());
        let active_hw_accel = if settings.hardware_acceleration_mode == "cpu" { "cpu" } else { "gpu" }.to_string();
        let (gpu_adapters, detected_roots) = (get_gpu_adapters(), locate_workshop_roots(None));

        let watcher_roots = Arc::new(Mutex::new(Vec::new()));
        let watcher_export_dir = Arc::new(Mutex::new(settings.export_directory.clone()));
        let (scan_busy, scan_gen, watcher_cancel, watcher_stop) = (
            Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)),
            Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)),
        );
        let ls_ui = UiSender { tx: tx.clone(), hwnd: hwnd.0 as isize, wake_posted: ui_wake_posted.clone() };
        let (ls_use_hw, ls_export_dir) = (active_hw_accel == "gpu", settings.export_directory.clone());

        let localsend = LocalSendHub::start_with_identity(
            settings.localsend_enabled, &settings.localsend_alias, &settings.export_directory,
            &settings.localsend_device_id, &settings.localsend_pair_pin, &settings.localsend_trusted_peers,
            !self_test,
            move |ev| match ev {
                LocalSendEvent::PeersChanged => ls_ui.post("localsend.peers.dirty", json!({}), None),
                LocalSendEvent::TrustUpdated(t) => ls_ui.send(UiCommand::LanTrustUpdated(t)),
                LocalSendEvent::FileReceived { message, destination } => ls_ui.post("wallpapers.action.result", json!({ "message": message, "destination": destination }), None),
                LocalSendEvent::WallpaperImported { project_dir, title, sender_alias, apply_desktop } => {
                    let (ui, export_inner) = (ls_ui.clone(), ls_export_dir.clone());
                    std::thread::spawn(move || {
                        let items = scan_single_imported_dir(Path::new(&project_dir), ls_use_hw);
                        let metas = compute_items_meta(&items, &export_inner);
                        ui.send(UiCommand::WallpaperImported { items, metas, title, sender_alias, apply_desktop });
                    });
                }
                LocalSendEvent::RemoteApplyRequested { item_id, asset_index, sender_alias } => {
                    ls_ui.send(UiCommand::RemoteApplyRequested { item_id, asset_index, sender_alias });
                }
            },
        );
        localsend.set_favorite_ids(&settings.favorite_ids);
        let localsend_catalog_queue: CatalogQueue = Arc::new((Mutex::new(None), Condvar::new()));

        if !self_test {
            let (q, ls, stop) = (localsend_catalog_queue.clone(), localsend.clone(), watcher_stop.clone());
            std::thread::spawn(move || {
                let (lock, cvar) = &*q;
                loop {
                    let pending = {
                        let Ok(mut g) = lock.lock() else { break };
                        while g.is_none() && !stop.load(Ordering::SeqCst) {
                            let Ok(next) = cvar.wait(g) else { return };
                            g = next;
                        }
                        if stop.load(Ordering::SeqCst) { break; }
                        g.take()
                    };
                    if let Some(list) = pending { ls.update_catalog(&list); }
                }
            });
            start_watcher_thread(
                UiSender { tx: tx.clone(), hwnd: hwnd.0 as isize, wake_posted: ui_wake_posted.clone() },
                watcher_roots.clone(), watcher_export_dir.clone(), active_hw_accel == "gpu",
                scan_busy.clone(), scan_gen.clone(), watcher_cancel.clone(), watcher_stop.clone(),
            );
        }

        let app = Box::new(Self {
            hwnd, environment: None, controller: None, webview: None, tx, rx, ui_wake_posted, settings,
            wallpapers: HashMap::new(), precomputed_meta: HashMap::new(), streamed_scan_stamps: HashMap::new(), detected_roots,
            scene_pkg_map: Arc::new(RwLock::new(HashMap::new())), gpu_adapters, active_hw_accel,
            mapped_hosts: HashMap::new(), watcher_roots, watcher_export_dir, scan_busy, scan_gen,
            scan_cancel: Arc::new(AtomicBool::new(false)), watcher_cancel, watcher_stop,
            export_cancel: Arc::new(AtomicBool::new(false)), export_gen: Arc::new(AtomicU64::new(0)),
            export_busy: Arc::new(AtomicBool::new(false)), toolbox_busy: Arc::new(AtomicBool::new(false)),
            toolbox_cancel: Arc::new(AtomicBool::new(false)), update_busy: Arc::new(AtomicBool::new(false)),
            update_cancel: Arc::new(AtomicBool::new(false)),
            upscaler_dl_busy: Arc::new(AtomicBool::new(false)),
            upscaler_dl_cancel: Arc::new(AtomicBool::new(false)),
            studio_session: None,
            studio_gen: Arc::new(AtomicU64::new(0)), studio_preview_bytes: Arc::new(Mutex::new(None)),
            studio_baseline_bytes: Arc::new(Mutex::new(None)), live_scenes: LiveScenes::default(),
            localsend, localsend_catalog_queue, last_random_desktop_id: None, exiting_explicitly: false, self_test,
        });
        app.sync_watcher_roots();
        app
    }

    pub fn apply_random_desktop_from_tray(&mut self, favorites_only: bool) {
        let Some(picked) = pick_random_wallpaper(&self.wallpapers, &self.settings.favorite_ids, favorites_only, self.last_random_desktop_id.as_deref(), next_random_seed()).cloned() else {
            let msg = if favorites_only { "当前没有可用的收藏壁纸用于随机切换。" } else { "当前壁纸库为空，请先在主窗口扫描壁纸。" };
            self.post_json("app.toast", json!({ "message": msg }), None);
            return;
        };
        self.last_random_desktop_id = Some(picked.id.clone());
        let (title, ui) = (picked.title.clone(), self.ui());
        std::thread::spawn(move || {
            crate::pkg::ensure_wallpaper_materialized(&picked);
            ui.send(UiCommand::SetDesktopCompleted { request_id: None, title, result: apply_wallpaper_item(&picked, None) });
        });
    }

    pub fn open_export_directory(&self) {
        let dir = PathBuf::from(&self.settings.export_directory);
        let _ = fs::create_dir_all(&dir);
        let _ = open_explorer_path(&dir.to_string_lossy());
    }

    pub fn shutdown_background_tasks(&mut self) {
        self.live_scenes.shutdown();
        self.scan_cancel.store(true, Ordering::SeqCst);
        self.export_cancel.store(true, Ordering::SeqCst);
        self.toolbox_cancel.store(true, Ordering::SeqCst);
        self.update_cancel.store(true, Ordering::SeqCst);
        self.watcher_stop.store(true, Ordering::SeqCst);
        self.localsend_catalog_queue.1.notify_all();
        self.localsend.stop();
        PENDING_WEB_DEFERRALS.with(|m| {
            for (_, def) in m.borrow_mut().drain() { unsafe { let _ = def.Complete(); } }
        });
        if let Ok(g) = self.watcher_cancel.lock() && let Some(c) = g.as_ref() {
            c.store(true, Ordering::SeqCst);
        }
    }

    pub fn notify_ui(&self, cmd: UiCommand) { self.ui().send(cmd); }

    pub fn apply_window_theme(&self, is_dark: bool) {
        let dark_val: BOOL = is_dark.into();
        unsafe { let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark_val).cast(), size_of::<BOOL>() as u32); }
        set_window_class_background(self.hwnd, is_dark);
        if let Some(ctrl) = &self.controller && let Ok(ctrl2) = ctrl.cast::<ICoreWebView2Controller2>() {
            let color = if is_dark {
                COREWEBVIEW2_COLOR { A: 255, R: 0x11, G: 0x11, B: 0x14 }
            } else {
                COREWEBVIEW2_COLOR { A: 255, R: 255, G: 255, B: 255 }
            };
            unsafe { let _ = ctrl2.SetDefaultBackgroundColor(color); }
        }
    }

    pub fn resize_webview(&self) {
        let Some(ctrl) = &self.controller else { return };
        let mut rect = RECT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(self.hwnd, &mut rect);
            let _ = ctrl.SetBounds(rect);
            let _ = ctrl.SetIsVisible(true);
        }
    }

    pub fn notify_parent_moved(&self) {
        if let Some(ctrl) = &self.controller { unsafe { let _ = ctrl.NotifyParentWindowPositionChanged(); } }
    }

    fn flash_taskbar_if_inactive(&self) {
        if self.self_test { return; }
        // SAFETY: GetForegroundWindow and FlashWindowEx are standard Win32 UI calls on the main window HWND.
        unsafe {
            if GetForegroundWindow() != self.hwnd {
                let info = FLASHWINFO {
                    cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                    hwnd: self.hwnd,
                    dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                    uCount: 3,
                    dwTimeout: 0,
                };
                let _ = FlashWindowEx(&info);
            }
        }
    }

    pub fn post_json<T: Serialize>(&self, msg_type: &str, payload: T, request_id: Option<&str>) {
        if matches!(msg_type, "upscaler.run.result" | "wallpapers.scene.record-video.result") {
            self.flash_taskbar_if_inactive();
        }
        let Some(webview) = &self.webview else { return };
        let env = BridgeEnvelope { version: 1, msg_type: msg_type.to_string(), request_id: request_id.map(String::from), payload };
        if let Ok(json_str) = serde_json::to_string(&env) {
            let hstr = HSTRING::from(json_str);
            unsafe { let _ = webview.PostWebMessageAsJson(&hstr); }
        }
    }

    pub fn init_webview(&mut self) -> Result<(), String> {
        let wv_root = crate::settings::local_app_data_root().join("WebView2");
        cleanup_stale_webview_sessions(&wv_root);
        let folder = if self.self_test || has_other_running_instance() { format!("session-{}", std::process::id()) } else { self.active_hw_accel.clone() };
        let user_data_dir = wv_root.join(folder);
        let _ = fs::create_dir_all(&user_data_dir);
        let browser_args = if self.active_hw_accel == "cpu" {
            "--disable-gpu --disable-gpu-compositing --disable-gpu-vsync"
        } else {
            "--force_high_performance_gpu --enable-gpu-rasterization --ignore-gpu-blocklist"
        };
        let env = create_wv_environment(&user_data_dir, browser_args).or_else(|_| {
            let fb = wv_root.join(format!("session-{}", std::process::id()));
            let _ = fs::create_dir_all(&fb);
            create_wv_environment(&fb, browser_args)
        })?;
        let ctrl = create_wv_controller(&env, self.hwnd)?;
        let webview = unsafe { ctrl.CoreWebView2() }.map_err(|e| format!("获取 CoreWebView2 失败：{e}"))?;

        unsafe {
            if let Ok(c4) = ctrl.cast::<ICoreWebView2Controller4>() { let _ = c4.SetAllowExternalDrop(false); }
            if let Ok(s) = webview.Settings() {
                let _ = s.SetAreDefaultContextMenusEnabled(false);
                let _ = s.SetAreDevToolsEnabled(cfg!(debug_assertions));
                let _ = s.SetIsZoomControlEnabled(false);
                if let Ok(s9) = s.cast::<ICoreWebView2Settings9>() { let _ = s9.SetIsNonClientRegionSupportEnabled(true); }
            }
        }
        let web_assets_dir = ensure_embedded_web_assets()?;
        let wv3 = webview.cast::<ICoreWebView2_3>().map_err(|e| format!("WebView2 版本过旧，不支持虚拟主机映射：{e}"))?;
        unsafe {
            wv3.SetVirtualHostNameToFolderMapping(w!("app.wallpapervault"), &HSTRING::from(web_assets_dir.to_string_lossy().as_ref()), COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS)
                .map_err(|e| format!("映射内置前端资源失败：{e}"))?;
        }

        self.environment = Some(env.clone());
        self.controller = Some(ctrl.clone());
        self.webview = Some(webview.clone());
        self.apply_window_theme(self.settings.theme_mode == "dark");
        self.resize_webview();
        unsafe { let _ = ctrl.SetIsVisible(true); }
        if !self.self_test { self.focus_webview(); }
        self.map_initial_media_roots();

        let (studio_mem, studio_base, live_frames, env_mem, scene_pkgs, ui_wrr) = (
            self.studio_preview_bytes.clone(), self.studio_baseline_bytes.clone(),
            self.live_scenes.frames.clone(), env.clone(), self.scene_pkg_map.clone(), self.ui(),
        );
        let (mut wrr_tok, mut nav_tok, mut nw_tok, mut msg_tok) = (0i64, 0i64, 0i64, 0i64);
        let ui_msg = self.ui();
        unsafe {
            for pat in [w!("https://studio-mem.wallpapervault/*"), w!("https://scenes.wallpapervault/*"), w!("https://live-scene.wallpapervault/*")] {
                let _ = webview.AddWebResourceRequestedFilter(pat, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
            }
            let _ = webview.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let Ok(req) = args.Request() else { return Ok(()) };
                let mut uri_pw = PWSTR::null();
                if req.Uri(&mut uri_pw).is_err() { return Ok(()); }
                let uri = CoTaskMemPWSTR::from(uri_pw).to_string();
                if live_frames.respond(&uri, &env_mem, &args) { return Ok(()); }
                if let Some(rest) = uri.strip_prefix("https://scenes.wallpapervault/") {
                    handle_scene_virtual_host_request(rest, &scene_pkgs, &args, &ui_wrr);
                    return Ok(());
                }
                if let Some(rest) = uri.strip_prefix("https://studio-mem.wallpapervault/") {
                    let clean = rest.split(['?', '#']).next().unwrap_or("");
                    let (slot, req_gen) = if let Some(g) = clean.strip_prefix("baseline-").and_then(|s| s.strip_suffix(".png")).and_then(|s| s.parse::<u64>().ok()) {
                        (&studio_base, Some(g))
                    } else if let Some(g) = clean.strip_prefix("preview-").and_then(|s| s.strip_suffix(".png")).and_then(|s| s.parse::<u64>().ok()) {
                        (&studio_mem, Some(g))
                    } else {
                        (&studio_mem, None)
                    };
                    if let Some(bytes) = slot.lock().ok().and_then(|g| g.as_ref().filter(|(sg, _)| req_gen.is_none_or(|rg| rg == *sg)).map(|(_, b)| b.clone()))
                        && let Some(stream) = SHCreateMemStream(Some(bytes.as_slice()))
                        && let Ok(resp) = env_mem.CreateWebResourceResponse(&stream, 200, w!("OK"), w!("Content-Type: image/png\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: https://app.wallpapervault"))
                    {
                        let _ = args.SetResponse(Some(&resp));
                    } else if let Ok(resp) = env_mem.CreateWebResourceResponse(None, 404, w!("Not Found"), w!("Cache-Control: no-store\r\nAccess-Control-Allow-Origin: https://app.wallpapervault")) {
                        // Never let WebView2 fall through to external DNS for the virtual `studio-mem.wallpapervault` host.
                        let _ = args.SetResponse(Some(&resp));
                    }
                }
                Ok(())
            })), &mut wrr_tok);

            let _ = webview.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri_pw = PWSTR::null();
                    if args.Uri(&mut uri_pw).is_ok() {
                        let lower = CoTaskMemPWSTR::from(uri_pw).to_string().to_ascii_lowercase();
                        if !lower.starts_with("https://app.wallpapervault/") && lower != "about:blank" { let _ = args.SetCancel(true); }
                    }
                }
                Ok(())
            })), &mut nav_tok);
            let _ = webview.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args { let _ = args.SetHandled(true); }
                Ok(())
            })), &mut nw_tok);
            webview.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut src_pw = PWSTR::null();
                if args.Source(&mut src_pw).is_err() || !CoTaskMemPWSTR::from(src_pw).to_string().to_ascii_lowercase().starts_with("https://app.wallpapervault/") {
                    return Ok(());
                }
                let mut msg_pw = PWSTR::null();
                if args.WebMessageAsJson(&mut msg_pw).is_ok() {
                    ui_msg.send(UiCommand::PostRawJson(CoTaskMemPWSTR::from(msg_pw).to_string()));
                }
                Ok(())
            })), &mut msg_tok).map_err(|e| format!("add_WebMessageReceived 失败：{e}"))?;
            webview.Navigate(w!("https://app.wallpapervault/index.html")).map_err(|e| format!("WebView2 导航到内置页面失败：{e}"))?;
        }

        if self.self_test {
            let ui = self.ui();
            std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(12)); ui.send(UiCommand::SelfTestTimeout); });
        }
        Ok(())
    }

    fn publish_live_scene(&mut self, key: u64) {
        if let Some((id, poster)) = self.live_scenes.take_saved_poster(key) {
            if let Some(w) = self.wallpapers.get(&id)
                && let Some(m) = self.precomputed_meta.get_mut(&canonical_path_key(&w.workshop_directory))
            {
                m.live_poster_path = Some(poster.clone());
            }
            if let Some(preview_url) = self.try_build_media_url(&poster, false) {
                self.post_json("wallpapers.preview-updated", json!({ "id": id, "previewUrl": preview_url }), None);
            }
        }
        for reply in self.live_scenes.replies(key) {
            self.post_json("wallpapers.scene-live.result", reply.payload, reply.request_id.as_deref());
        }
    }

    fn rebuild_payloads(&mut self, items: &[WallpaperItem], replace_map: bool, trust_exists: bool) -> (Vec<WallpaperPayloadItem>, usize, usize) {
        if replace_map { self.wallpapers.clear(); }
        let mut payloads = Vec::with_capacity(items.len());
        let (mut imgs, mut vids) = (0usize, 0usize);
        for item in items {
            if let Some(p) = self.build_payload_item(item, trust_exists) {
                if item.item_type == "video" { vids += 1; } else { imgs += 1; }
                self.wallpapers.insert(item.id.clone(), item.clone());
                payloads.push(p);
            }
        }
        (payloads, imgs, vids)
    }

    pub fn drain_commands(&mut self) {
        self.ui_wake_posted.store(false, Ordering::SeqCst);
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                UiCommand::PostRawJson(raw) => self.handle_web_message(&raw),
                UiCommand::SceneLiveChanged(key) => self.publish_live_scene(key),
                UiCommand::PostJson { msg_type, payload, request_id } => self.post_json(&msg_type, payload, request_id.as_deref()),
                UiCommand::ScanBatch { request_id, scan_gen, items, metas } => {
                    if self.scan_gen.load(Ordering::SeqCst) != scan_gen { continue; }
                    self.register_scene_pkg_items(&items, false);
                    self.precomputed_meta.extend(metas);
                    let mut payloads = Vec::with_capacity(items.len());
                    for item in &items {
                        if let Some(p) = self.build_payload_item(item, true) {
                            self.streamed_scan_stamps.insert(item.id.clone(), wallpaper_sync_stamp(item));
                            self.wallpapers.insert(item.id.clone(), item.clone());
                            payloads.push(p);
                        }
                    }
                    if !payloads.is_empty() {
                        self.post_json("wallpapers.item", json!({ "items": payloads }), request_id.as_deref());
                    }
                }
                UiCommand::ScanCompleted { request_id, scan_gen, items, metas, report, detected_roots } => {
                    if self.scan_gen.load(Ordering::SeqCst) != scan_gen { continue; }
                    self.scan_busy.store(false, Ordering::SeqCst);
                    self.detected_roots = detected_roots;
                    let streamed = std::mem::take(&mut self.streamed_scan_stamps);
                    self.wallpapers.clear();
                    self.register_scene_pkg_items(&items, true);
                    self.precomputed_meta = metas;
                    self.map_initial_media_roots();
                    let (mut upserted, mut ordered_ids) = (Vec::new(), Vec::with_capacity(items.len()));
                    let (mut img_cnt, mut vid_cnt) = (0usize, 0usize);
                    for item in &items {
                        let already = streamed.get(&item.id) == Some(&wallpaper_sync_stamp(item));
                        let included = if already { true } else if let Some(p) = self.build_payload_item(item, true) {
                            upserted.push(p); true
                        } else { false };
                        if included {
                            if item.item_type == "video" { vid_cnt += 1; } else { img_cnt += 1; }
                            self.wallpapers.insert(item.id.clone(), item.clone());
                            ordered_ids.push(item.id.clone());
                        }
                    }
                    let disk = calculate_distinct_workshop_bytes(&items);
                    self.sync_watcher_roots();
                    self.update_localsend_catalog();
                    self.post_json("wallpapers.list", json!({
                        "upserted": upserted, "orderedIds": ordered_ids,
                        "status": format!("解析完成 · {img_cnt} 张图片，{vid_cnt} 个视频 · 共占 {}", format_byte_size(disk)),
                        "report": report, "detectedWorkshopRoots": self.detected_roots,
                    }), request_id.as_deref());
                    self.spawn_cache_size_refresh();
                }
                UiCommand::WatcherSyncCompleted { scan_gen, items, metas, report, detected_roots } => {
                    if self.scan_gen.load(Ordering::SeqCst) != scan_gen { continue; }
                    self.scan_busy.store(false, Ordering::SeqCst);
                    let mut incoming_ids = HashSet::with_capacity(items.len());
                    let (mut added_idx, mut updated_idx) = (Vec::new(), Vec::new());
                    for (idx, item) in items.iter().enumerate() {
                        incoming_ids.insert(item.id.as_str());
                        match self.wallpapers.get(&item.id) {
                            None => added_idx.push(idx),
                            Some(prev) if wallpaper_sync_stamp(prev) != wallpaper_sync_stamp(item) => updated_idx.push(idx),
                            _ => {}
                        }
                    }
                    let has_removed = self.wallpapers.keys().any(|id| !incoming_ids.contains(id.as_str()));
                    if added_idx.is_empty() && updated_idx.is_empty() && !has_removed { continue; }
                    let changed: HashSet<usize> = added_idx.iter().chain(updated_idx.iter()).copied().collect();
                    self.detected_roots = detected_roots;
                    self.register_scene_pkg_items(&items, true);
                    self.precomputed_meta = metas;
                    self.map_initial_media_roots();
                    let (mut new_map, mut upserted, mut ordered_ids) = (HashMap::with_capacity(items.len()), Vec::with_capacity(changed.len()), Vec::with_capacity(items.len()));
                    let (mut added_titles, mut updated_cnt, mut img_cnt, mut vid_cnt) = (Vec::new(), 0usize, 0usize, 0usize);
                    for (idx, item) in items.iter().enumerate() {
                        let included = if changed.contains(&idx) {
                            if let Some(p) = self.build_payload_item(item, true) {
                                if !self.wallpapers.contains_key(&item.id) { added_titles.push(item.title.clone()); } else { updated_cnt += 1; }
                                upserted.push(p); true
                            } else { false }
                        } else { true };
                        if included {
                            if item.item_type == "video" { vid_cnt += 1; } else { img_cnt += 1; }
                            new_map.insert(item.id.clone(), item.clone());
                            ordered_ids.push(item.id.clone());
                        }
                    }
                    let removed_ids: Vec<String> = self.wallpapers.keys().filter(|id| !new_map.contains_key(*id)).cloned().collect();
                    if added_titles.is_empty() && removed_ids.is_empty() && updated_cnt == 0 { continue; }
                    self.wallpapers = new_map;
                    let disk = calculate_distinct_workshop_bytes(&items);
                    self.sync_watcher_roots();
                    self.update_localsend_catalog();
                    self.post_json("wallpapers.sync", json!({
                        "upserted": upserted, "removedIds": removed_ids, "orderedIds": ordered_ids,
                        "status": format!("解析完成 · {img_cnt} 张图片，{vid_cnt} 个视频 · 共占 {}", format_byte_size(disk)),
                        "report": report, "detectedWorkshopRoots": self.detected_roots,
                        "addedCount": added_titles.len(), "removedCount": removed_ids.len(), "updatedCount": updated_cnt,
                        "firstAddedTitle": added_titles.first().map(String::as_str),
                    }), None);
                    self.spawn_cache_size_refresh();
                }
                UiCommand::ArchiveOfflineCompleted { request_id, items, archived_ids, dest_dir } => {
                    let id_set: HashSet<String> = archived_ids.iter().cloned().collect();
                    for w in items.iter().filter(|w| id_set.contains(&w.id)) {
                        if let Some(m) = self.precomputed_meta.get_mut(&canonical_path_key(&w.workshop_directory)) {
                            m.is_archived_offline = true;
                        }
                    }
                    let mut all_items: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                    all_items.sort_by_cached_key(|a| (a.title.to_lowercase(), a.id.clone()));
                    let (updated, _, _) = self.rebuild_payloads(&all_items, false, true);
                    let vec_ids: Vec<String> = id_set.into_iter().collect();
                    self.post_json("wallpapers.sync-meta", json!({ "archivedIds": vec_ids }), None);
                    self.post_json("wallpapers.action.result", json!({
                        "message": format!("已将 {} 款壁纸备份至独立「离线永久保险箱」（不会在 Wallpaper Engine 中重复显示）", archived_ids.len()),
                        "destination": dest_dir, "archivedIds": vec_ids, "items": updated,
                    }), request_id.as_deref());
                }
                UiCommand::LegacyArchiveMigrated(report) => {
                    if !report.had_activity() { continue; }
                    let all: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                    let mut val = serde_json::to_value(get_migration_status(&self.settings, &self.detected_roots, &all)).unwrap_or_else(|_| json!({}));
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("archiveDirectory".into(), json!(clean_path_str(&resolve_archive_directory(&self.settings))));
                    }
                    self.post_json("toolbox.migration.status", val, None);
                    let moved = report.moved_total();
                    let msg = match (moved > 0, report.skipped_locked > 0) {
                        (true, false) => format!("已自动将 {moved} 份旧典藏迁出 Wallpaper Engine 项目库至「离线永久保险箱」，避免重复识别"),
                        (true, true) => format!("已迁出 {moved} 份旧典藏至「离线永久保险箱」；另有 {} 份正被 Wallpaper Engine 占用，切换桌面壁纸后重启即可自动清理", report.skipped_locked),
                        (false, true) => format!("检测到 {} 份旧典藏仍在 Wallpaper Engine 项目库中且正被占用，切换桌面壁纸后重启 WallPull 即可自动迁出", report.skipped_locked),
                        (false, false) => continue,
                    };
                    self.post_json("wallpapers.action.result", json!({ "message": msg, "destination": report.vault_dir }), None);
                }
                UiCommand::StudioExportCompleted { request_id, result } => match result {
                    Ok(msg) => self.post_json("wallpapers.action.result", json!({ "message": msg }), request_id.as_deref()),
                    Err(msg) => self.post_json("error", json!({ "message": msg }), request_id.as_deref()),
                },
                UiCommand::RefreshScanRequested { request_id, force } => self.start_scan(request_id, force),
                UiCommand::WallpaperImported { items, metas, title, sender_alias, apply_desktop } => {
                    let root = clean_path_str(&imported_wallpapers_root());
                    self.map_media_root("imported-vault.wallpapervault", &root);
                    self.register_scene_pkg_items(&items, false);
                    self.precomputed_meta.extend(metas);
                    let first_item = items.first().cloned();
                    let (payloads, _, _) = self.rebuild_payloads(&items, false, false);
                    if !payloads.is_empty() {
                        self.sync_watcher_roots();
                        self.update_localsend_catalog();
                        self.post_json("wallpapers.item", json!({ "items": payloads, "prepend": true }), None);
                    }
                    if apply_desktop && let Some(item) = first_item {
                        let ui = self.ui();
                        let display_title = title.clone();
                        std::thread::spawn(move || {
                            let res = apply_wallpaper_item(&item, None);
                            match res {
                                Ok(_) => ui.post("app.toast", json!({
                                    "message": format!("已接收来自「{sender_alias}」的壁纸「{display_title}」并设为电脑桌面"),
                                }), None),
                                Err(e) => ui.post("app.toast", json!({
                                    "message": format!("已接收壁纸「{display_title}」，但设为桌面失败：{e}"),
                                    "status": "error",
                                }), None),
                            }
                        });
                    } else {
                        self.post_json("wallpapers.action.result", json!({
                            "message": format!("已接收来自「{sender_alias}」的壁纸：{title}，已收入本机壁纸库"),
                        }), None);
                    }
                }
                UiCommand::RemoteApplyRequested { item_id, asset_index, sender_alias } => {
                    let found = self.wallpapers.get(&item_id).cloned().or_else(|| {
                        self.wallpapers.values().find(|w| w.workshop_id == item_id).cloned()
                    });
                    if let Some(item) = found {
                        let ui = self.ui();
                        let title = self.settings.custom_titles.get(&item.id).cloned().unwrap_or_else(|| item.title.clone());
                        std::thread::spawn(move || match apply_wallpaper_item(&item, asset_index) {
                            Ok(_) => ui.post("app.toast", json!({
                                "message": format!("已响应「{sender_alias}」隔空设为电脑桌面：{title}"),
                            }), None),
                            Err(e) => ui.post("app.toast", json!({
                                "message": format!("隔空切换桌面失败：{e}"),
                                "status": "error",
                            }), None),
                        });
                    } else {
                        self.post_json("app.toast", json!({
                            "message": format!("「{sender_alias}」请求的壁纸在电脑库中未找到"),
                            "status": "error",
                        }), None);
                    }
                }
                UiCommand::LocalWallpapersImported { request_id, items, metas } => {
                    let root = clean_path_str(&imported_wallpapers_root());
                    self.map_media_root("imported-vault.wallpapervault", &root);
                    self.register_scene_pkg_items(&items, false);
                    self.precomputed_meta.extend(metas);
                    let (payloads, _, _) = self.rebuild_payloads(&items, false, false);
                    if !payloads.is_empty() {
                        self.sync_watcher_roots();
                        self.update_localsend_catalog();
                        self.post_json("wallpapers.item", json!({ "items": payloads, "prepend": true }), None);
                    }
                    self.post_json("wallpapers.import-local.result", json!({
                        "items": payloads,
                        "count": payloads.len(),
                    }), request_id.as_deref());
                }
                UiCommand::DeleteCompleted { request_id, deleted_dirs, recycled_count, total_targets, freed_bytes } => {
                    let deleted_ids: HashSet<String> = self.wallpapers.values()
                        .filter(|w| {
                            let abs = std::path::absolute(Path::new(&w.workshop_directory)).unwrap_or_else(|_| PathBuf::from(&w.workshop_directory));
                            deleted_dirs.contains(&canonical_path_key(&abs.to_string_lossy()))
                        })
                        .map(|w| w.id.clone()).collect();
                    for id in &deleted_ids { self.live_scenes.invalidate(id); }
                    let mut remaining: Vec<WallpaperItem> = self.wallpapers.values().filter(|w| !deleted_ids.contains(&w.id)).cloned().collect();
                    remaining.sort_by_cached_key(|a| (a.title.to_lowercase(), a.id.clone()));
                    if !deleted_ids.is_empty() && !self.settings.favorite_ids.is_empty() {
                        let next_favs: Vec<String> = self.settings.favorite_ids.iter().filter(|id| !deleted_ids.contains(*id)).cloned().collect();
                        if next_favs.len() != self.settings.favorite_ids.len() {
                            self.settings.favorite_ids = next_favs;
                            let _ = save_settings_to(&settings_file_path(), &self.settings);
                        }
                    }
                    for dir in &deleted_dirs { self.precomputed_meta.remove(dir); }
                    let (payloads, img_cnt, vid_cnt) = self.rebuild_payloads(&remaining, true, true);
                    let disk = calculate_distinct_workshop_bytes(&remaining);
                    let failed = total_targets.saturating_sub(recycled_count);
                    let summary = if failed > 0 {
                        format!("已将 {recycled_count} 组壁纸移入 Windows 回收站（另有 {failed} 组被占用跳过）")
                    } else {
                        format!("已将 {recycled_count} 组壁纸移入 Windows 回收站（可释放 {}）", format_byte_size(freed_bytes))
                    };
                    self.update_localsend_catalog();
                    self.post_json("wallpapers.deleted", json!({
                        "deletedIds": deleted_ids.into_iter().collect::<Vec<_>>(), "items": payloads,
                        "status": format!("解析完成 · {img_cnt} 张图片，{vid_cnt} 个视频 · 共占 {}", format_byte_size(disk)),
                        "detectedWorkshopRoots": self.detected_roots, "settings": self.settings,
                    }), request_id.as_deref());
                    self.spawn_cache_size_refresh();
                    self.post_json("wallpapers.action.result", json!({ "message": summary, "recycled": recycled_count }), request_id.as_deref());
                }
                UiCommand::PickedWorkshopRoot { request_id, path } => {
                    if let Some(p) = path {
                        self.clear_dynamic_media_hosts();
                        self.settings.workshop_root = Some(p);
                        let _ = save_settings_to(&settings_file_path(), &self.settings);
                        self.map_initial_media_roots();
                        self.sync_watcher_roots();
                        self.post_json("settings.value", &self.settings, request_id.as_deref());
                    }
                }
                UiCommand::PickedExportDir { request_id, path } => {
                    if let Some(p) = path {
                        self.settings.export_directory = p;
                        let _ = save_settings_to(&settings_file_path(), &self.settings);
                        self.sync_watcher_roots();
                        self.localsend.update_config(self.settings.localsend_enabled, &self.settings.localsend_alias, &self.settings.export_directory);
                        self.post_json("settings.value", &self.settings, request_id.as_deref());
                    }
                }
                UiCommand::PickedFfmpegPath { request_id, path } => {
                    if let Some(p) = path {
                        let probe = detect_ffmpeg_status(Some(&p));
                        if probe.source == "custom" && probe.available {
                            self.settings.custom_ffmpeg_path = Some(p);
                            self.settings = sanitize_settings(self.settings.clone());
                            set_custom_ffmpeg_override(self.settings.custom_ffmpeg_path.as_deref());
                            let _ = save_settings_to(&settings_file_path(), &self.settings);
                            let st = detect_ffmpeg_status(self.settings.custom_ffmpeg_path.as_deref());
                            self.post_json("settings.value", &self.settings, request_id.as_deref());
                            self.post_json("ffmpeg.status", &st, request_id.as_deref());
                            self.post_json("wallpapers.action.result", json!({ "message": "已启用自定义 FFmpeg 组件" }), request_id.as_deref());
                        } else {
                            let st = detect_ffmpeg_status(self.settings.custom_ffmpeg_path.as_deref());
                            self.post_json("ffmpeg.status", &st, request_id.as_deref());
                            self.post_json("wallpapers.action.result", json!({ "message": "所选文件不可用，请确认选择正确的 ffmpeg.exe" }), request_id.as_deref());
                        }
                    }
                }
                UiCommand::CompleteWebResourceDeferral(def_id) => {
                    if let Some(def) = PENDING_WEB_DEFERRALS.with(|m| m.borrow_mut().remove(&def_id)) {
                        unsafe { let _ = def.Complete(); }
                    }
                }
                UiCommand::PickedCacheDir { request_id, path } => {
                    if let Some(p) = path && let Err(err) = self.apply_cache_directory_change(Some(p), request_id.clone()) {
                        self.post_json("error", json!({ "message": err }), request_id.as_deref());
                    }
                }
                UiCommand::ExportWithPicker { request_id, ids, format, asset_index } => {
                    let ui = self.ui();
                    std::thread::spawn(move || match rfd::FileDialog::new().pick_folder() {
                        Some(dest) => ui.send(UiCommand::StartPickedExport { request_id, ids, dest, format, asset_index }),
                        None => ui.action("已取消导出", request_id),
                    });
                }
                UiCommand::StartPickedExport { request_id, ids, dest, format, asset_index } => {
                    if let Err(err) = self.start_export_job(ids, dest, format, asset_index, request_id.clone()) {
                        self.post_json("error", json!({ "message": err }), request_id.as_deref());
                    }
                }
                UiCommand::ExecuteJunctionMigration { request_id, primary_root, dest_dir } => {
                    let (ui, busy) = (self.ui(), self.toolbox_busy.clone());
                    std::thread::spawn(move || {
                        let res = migrate_workshop_with_junction(&primary_root, &dest_dir, |msg| {
                            ui.post("toolbox.progress", json!({ "taskKind": "migration", "message": msg, "cancellable": false }), None);
                        });
                        busy.store(false, Ordering::SeqCst);
                        match res {
                            Ok((target_ws, bytes, recycled, kept)) => {
                                ui.post("toolbox.migration.status", json!({ "workshopRoot": primary_root, "isJunction": true, "linkTarget": target_ws, "totalBytes": bytes as i64 }), request_id.clone());
                                let msg = if recycled {
                                    format!("跨盘搬家成功！已将 {} 无感迁移至 {target_ws}（原备份已在回收站）", format_byte_size(bytes as i64))
                                } else {
                                    format!("跨盘搬家成功！已将 {} 迁移至 {target_ws}（原备份未进回收站，暂保留于 {}）", format_byte_size(bytes as i64), kept.unwrap_or_default())
                                };
                                ui.post("wallpapers.action.result", json!({ "message": msg, "destination": target_ws }), request_id);
                            }
                            Err(msg) => ui.error(msg, request_id),
                        }
                    });
                }
                UiCommand::StudioOpened { request_id, studio_gen, wallpaper_id, title, session, preview_url, baseline_url, width, height, has_pixels } => {
                    if self.studio_gen.load(Ordering::SeqCst) != studio_gen { continue; }
                    self.cleanup_studio_session_keep_mem();
                    self.studio_session = Some((wallpaper_id.clone(), session.clone()));
                    self.post_json("wallpapers.scene-studio.opened", json!({
                        "wallpaperId": wallpaper_id, "title": title, "manifest": session.manifest,
                        "previewUrl": preview_url, "baselinePreviewUrl": baseline_url,
                        "previewWidth": width, "previewHeight": height, "hasPixels": has_pixels,
                    }), request_id.as_deref());
                }
                UiCommand::StudioPreviewReady { request_id, studio_gen, wallpaper_id, preview_url, width, height, has_pixels } => {
                    if self.studio_gen.load(Ordering::SeqCst) != studio_gen { continue; }
                    self.post_json("wallpapers.scene-studio.preview", json!({
                        "wallpaperId": wallpaper_id, "previewUrl": preview_url,
                        "previewWidth": width, "previewHeight": height, "hasPixels": has_pixels,
                    }), request_id.as_deref());
                }
                UiCommand::ApplyCacheSize(bytes) => {
                    self.post_json("app.state", json!({ "native": true, "cacheSizeBytes": bytes }), None);
                }
                UiCommand::ClearCacheCompleted { request_id, freed_mb, after_bytes } => {
                    self.precomputed_meta.clear();
                    self.post_json("app.state", json!({
                        "native": true, "customCaptionButtons": true, "settings": self.settings,
                        "detectedWorkshopRoots": self.detected_roots, "gpuAdapters": self.gpu_adapters,
                        "activeHardwareAccelerationMode": self.active_hw_accel, "cacheSizeBytes": after_bytes,
                        "defaultCacheDirectory": clean_path_str(&default_cache_root()),
                    }), request_id.as_deref());
                    self.post_json("wallpapers.action.result", json!({ "message": format!("已清理壁纸引擎缓存（释放 {freed_mb:.1} MB 空间），正在重新构建缩略图…") }), request_id.as_deref());
                    self.start_scan(request_id, false);
                }
                UiCommand::DetectWorkshopCompleted { request_id, detected } => {
                    self.detected_roots = detected.clone();
                    for (i, root_path) in detected.iter().enumerate() {
                        self.map_media_root(&format!("workshop-{i}.wallpapervault"), root_path);
                    }
                    if let Some(first) = detected.first() {
                        self.settings.workshop_root = Some(first.clone());
                        let _ = save_settings_to(&settings_file_path(), &self.settings);
                        self.sync_watcher_roots();
                        self.post_json("settings.value", &self.settings, request_id.as_deref());
                    }
                    self.post_json("app.state", json!({ "native": true, "settings": self.settings, "detectedWorkshopRoots": self.detected_roots }), request_id.as_deref());
                    let msg = detected.first().map(|f| format!("已自动检测到创意工坊目录：{f}"))
                        .unwrap_or_else(|| "未在本机磁盘检测到 Wallpaper Engine 创意工坊目录，请手动选择".to_string());
                    self.post_json("wallpapers.action.result", json!({ "message": msg }), request_id.as_deref());
                }
                UiCommand::SetDesktopCompleted { request_id, title, result } => match result {
                    Ok(synced) => {
                        let msg = if synced { format!("已联动 Wallpaper Engine 切换壁纸：{title}") } else { format!("已将「{title}」设为桌面壁纸") };
                        self.post_json("wallpapers.action.result", json!({ "message": msg }), request_id.as_deref());
                    }
                    Err(msg) => self.post_json("error", json!({ "message": msg }), request_id.as_deref()),
                },
                UiCommand::LanTrustUpdated(trusted) => {
                    self.settings.localsend_trusted_peers = trusted;
                    let _ = save_settings_to(&settings_file_path(), &self.settings);
                    self.post_json("localsend.status", self.localsend.status_snapshot(), None);
                }
                UiCommand::ApplyCloudUpdateRestart { exe_path } => {
                    crate::window::release_single_instance_mutex();
                    self.shutdown_background_tasks();
                    let _ = std::process::Command::new(&exe_path).spawn();
                    self.exiting_explicitly = true;
                    unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                }
                UiCommand::SelfTestTimeout => {
                    if self.self_test {
                        if let Ok(out_path) = std::env::var("WALLPULL_SELFTEST_OUT") { let _ = fs::write(out_path, "SELF_TEST_TIMEOUT"); }
                        self.exiting_explicitly = true;
                        self.shutdown_background_tasks();
                        self.close_studio_internal();
                        unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                    }
                }
                UiCommand::ExitExplicit => {
                    self.exiting_explicitly = true;
                    unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                }
            }
        }
    }

    fn handle_web_message(&mut self, raw: &str) {
        let Ok(root) = serde_json::from_str::<Value>(raw) else { return };
        if root.get("version").and_then(|v| v.as_i64()) != Some(1) { return; }
        let Some(msg_type) = root.get("type").and_then(|v| v.as_str()) else { return };
        let req_id = root.get("requestId").and_then(|v| v.as_str()).map(String::from);
        if let Err(err) = self.dispatch_web_message(msg_type, root.get("payload"), req_id.as_deref()) {
            self.post_json("error", json!({ "message": err }), req_id.as_deref());
        }
    }

    fn try_acquire_toolbox(&self) -> Result<(Arc<AtomicBool>, Arc<AtomicBool>), String> {
        if self.toolbox_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return Err("已有后台工具箱任务正在运行，请等待当前任务完成。".to_string());
        }
        self.toolbox_cancel.store(false, Ordering::SeqCst);
        Ok((self.toolbox_busy.clone(), self.toolbox_cancel.clone()))
    }

    fn dispatch_web_message(&mut self, msg_type: &str, payload: Option<&Value>, req_id_ref: Option<&str>) -> Result<(), String> {
        let req_id = req_id_ref.map(String::from);
        match msg_type {
            "app.ready" => {
                if self.self_test {
                    if let Ok(out) = std::env::var("WALLPULL_SELFTEST_OUT") { let _ = fs::write(out, "SELF_TEST_APP_READY_OK"); }
                    self.exiting_explicitly = true;
                    unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                    return Ok(());
                }
                let maximized = unsafe { IsZoomed(self.hwnd).as_bool() };
                self.post_json("app.state", json!({
                    "native": true, "customCaptionButtons": true, "settings": self.settings,
                    "detectedWorkshopRoots": self.detected_roots, "gpuAdapters": self.gpu_adapters,
                    "activeHardwareAccelerationMode": self.active_hw_accel, "cacheSizeBytes": 0,
                    "defaultCacheDirectory": clean_path_str(&default_cache_root()),
                    "maximized": maximized, "appVersion": env!("CARGO_PKG_VERSION"), "ffmpegStatus": Value::Null,
                }), req_id.as_deref());
                // Probe FFmpeg off the UI thread so offline/sleeping drives in PATH never stall startup.
                let (ui_ff, custom_ff) = (self.ui(), self.settings.custom_ffmpeg_path.clone());
                std::thread::spawn(move || {
                    let st = detect_ffmpeg_status(custom_ff.as_deref());
                    ui_ff.post("ffmpeg.status", serde_json::to_value(st).unwrap_or_default(), None);
                });
                // Non-intrusive background migration of legacy WE `projects/myprojects/WallPull_*` backups into isolated vault.
                if !self.self_test {
                    let (ui_mig, export_dir, hint) = (
                        self.ui(),
                        self.settings.export_directory.clone(),
                        self.settings.workshop_root.clone().or_else(|| self.detected_roots.first().cloned()),
                    );
                    std::thread::spawn(move || {
                        let report = migrate_legacy_we_archives(hint.as_deref(), &export_dir);
                        if report.had_activity() { ui_mig.send(UiCommand::LegacyArchiveMigrated(report)); }
                    });
                }
                // Non-intrusive background GitHub release check (notifies only when a newer version exists).
                let ui_upd = self.ui();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(4));
                    if let Ok(info) = crate::updater::fetch_latest_release(env!("CARGO_PKG_VERSION")) && info.has_update {
                        ui_upd.post("app.update.info", json!({ "info": info, "silent": true }), None);
                    }
                });
                self.spawn_cache_size_refresh();
                self.focus_webview();
                Ok(())
            }
            "window.minimize" => { unsafe { let _ = ShowWindowAsync(self.hwnd, SW_MINIMIZE); } Ok(()) }
            "window.toggle-maximize" => {
                unsafe { let _ = ShowWindowAsync(self.hwnd, if IsZoomed(self.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); }
                Ok(())
            }
            "window.close" => { unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); } Ok(()) }
            "app.restart.request" => {
                crate::window::release_single_instance_mutex();
                self.shutdown_background_tasks();
                if let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).spawn(); }
                self.exiting_explicitly = true;
                unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                Ok(())
            }
            "wallpapers.scan.request" => { if !self.self_test { self.start_scan(req_id, p_bool(payload, "force", false)); } Ok(()) }
            "wallpapers.scene-live.open.request" => {
                let p = payload.ok_or("缺少场景预览请求。")?;
                let id = read_id(Some(p)).ok_or("缺少壁纸标识。")?;
                let ui = self.ui();
                let started = if self.self_test { Err("自检模式无法播放场景。".into()) } else {
                    self.find_wallpaper(Some(&id)).and_then(|item| self.live_scenes.open(item, p, req_id.clone(), move |k| ui.send(UiCommand::SceneLiveChanged(k))))
                };
                match started {
                    Ok(key) => self.publish_live_scene(key),
                    Err(e) => self.post_json("wallpapers.scene-live.result", json!({ "id": id, "lease": p["lease"], "status": "error", "message": e }), req_id.as_deref()),
                }
                Ok(())
            }
            "wallpapers.scene-live.resize.request" => self.live_scenes.resize(payload.ok_or("缺少场景预览尺寸。")?),
            "wallpapers.scene-live.pointer.request" => self.live_scenes.pointer(payload.ok_or("缺少场景预览指针位置。")?),
            "wallpapers.scene-live.close.request" => self.live_scenes.close(payload.ok_or("缺少场景预览标识。")?),
            "wallpapers.open-folder.request" => {
                let (w, ui) = (self.find_wallpaper(read_id(payload).as_deref())?, self.ui());
                std::thread::spawn(move || {
                    crate::pkg::ensure_wallpaper_materialized(&w);
                    match open_wallpaper_folder(Path::new(&w.source_path)) {
                        Ok(()) => ui.action("已在资源管理器中定位解析后的原文件", req_id),
                        Err(msg) => ui.error(msg, req_id),
                    }
                });
                Ok(())
            }
            "wallpapers.open-workshop-dir.request" => {
                let raw_path = p_str(payload, "path").map(str::trim).filter(|s| !s.is_empty());
                let ws_id = p_str(payload, "workshopId").map(str::trim).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
                let allowed = self.all_allowed_workshop_roots(true);
                let mut resolved = raw_path.and_then(|p| {
                    let cand = fs::canonicalize(p).ok()?;
                    (cand.is_dir() && allowed.iter().any(|r| fs::canonicalize(r).is_ok_and(|rc| cand.starts_with(&rc)))).then_some(cand)
                });
                if resolved.is_none() && let Some(id) = ws_id {
                    resolved = allowed.iter().map(|r| Path::new(r).join(id)).find(|p| p.is_dir());
                }
                open_explorer_path(&clean_path_str(&resolved.ok_or_else(|| "未能定位该工坊壁纸的本地文件夹。".to_string())?))?;
                self.post_json("wallpapers.action.result", json!({ "message": "已打开该工坊项目的原文件夹" }), req_id.as_deref());
                Ok(())
            }
            "wallpapers.open-workshop.request" => {
                let w = self.find_wallpaper(read_id(payload).as_deref())?;
                open_steam_workshop_page(&w.workshop_id)?;
                self.post_json("wallpapers.action.result", json!({ "message": "已在 Steam 打开创意工坊详情页" }), req_id.as_deref());
                Ok(())
            }
            "wallpapers.copy.request" => {
                let (idx, w, ui) = (p_usize(payload, "assetIndex"), self.find_wallpaper(read_id(payload).as_deref())?, self.ui());
                let is_img = w.item_type == "image";
                std::thread::spawn(move || {
                    crate::pkg::ensure_wallpaper_materialized(&w);
                    match copy_media_to_clipboard(Path::new(&resolve_wallpaper_asset_path(&w, idx)), is_img) {
                        Ok(()) => ui.action(if is_img { "已复制原图到剪贴板，可直接 Ctrl+V 发送" } else { "已复制原视频到剪贴板，可直接 Ctrl+V 发送" }, req_id),
                        Err(msg) => ui.error(msg, req_id),
                    }
                });
                Ok(())
            }
            "wallpapers.set-desktop.request" => {
                let (idx, w, ui) = (p_usize(payload, "assetIndex"), self.find_wallpaper(read_id(payload).as_deref())?, self.ui());
                let title = w.title.clone();
                std::thread::spawn(move || {
                    crate::pkg::ensure_wallpaper_materialized(&w);
                    ui.send(UiCommand::SetDesktopCompleted { request_id: req_id, title, result: apply_wallpaper_item(&w, idx) });
                });
                Ok(())
            }
            "wallpapers.export.request" => self.start_export_job(read_ids(payload), PathBuf::from(&self.settings.export_directory), p_str(payload, "format").map(String::from), p_usize(payload, "assetIndex"), req_id),
            "wallpapers.export-as.request" => {
                self.notify_ui(UiCommand::ExportWithPicker { request_id: req_id, ids: read_ids(payload), format: p_str(payload, "format").map(String::from), asset_index: p_usize(payload, "assetIndex") });
                Ok(())
            }
            "wallpapers.export-audio.request" => {
                let (track_idx, w, export_dir, ui) = (p_usize(payload, "trackIndex"), self.find_wallpaper(read_id(payload).as_deref())?, self.settings.export_directory.clone(), self.ui());
                let audio_dest = Path::new(&export_dir).join("音频").to_string_lossy().into_owned();
                std::thread::spawn(move || match export_wallpaper_audio(&w, track_idx, &export_dir) {
                    Ok((count, last)) => {
                        let msg = if count == 1 { format!("已导出原声音乐：{}", last.unwrap_or_default()) } else { format!("已导出 {count} 首壁纸原声到 音频 文件夹") };
                        ui.post("wallpapers.action.result", json!({ "message": msg, "destination": audio_dest }), req_id);
                    }
                    Err(msg) => ui.error(msg, req_id),
                });
                Ok(())
            }
            "wallpapers.scene-studio.open" => self.start_studio_open(read_id(payload), req_id),
            "wallpapers.scene-studio.preview" => { self.start_studio_preview(payload, req_id); Ok(()) }
            "wallpapers.scene-studio.export" => self.handle_studio_export(payload, req_id),
            "wallpapers.scene-studio.close" => { self.close_studio_internal(); Ok(()) }
            "wallpapers.duplicates.scan" => {
                let snap: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let (payloads, _, _) = self.rebuild_payloads(&snap, false, true);
                let map: HashMap<String, WallpaperPayloadItem> = payloads.into_iter().map(|p| (p.id.clone(), p)).collect();
                let ui = self.ui();
                std::thread::spawn(move || {
                    let res = analyze_duplicates(&snap, |w| map.get(&w.id).cloned());
                    ui.post("wallpapers.duplicates.result", json!({ "groups": res.groups, "totalReclaimableBytes": res.total_reclaimable_bytes, "scannedCount": res.scanned_count }), req_id);
                });
                Ok(())
            }
            "wallpapers.recycle-workshop.request" => {
                let ids = read_ids(payload);
                if ids.is_empty() { return Err("请先选择要清理的冗余壁纸。".to_string()); }
                let (allowed, targets, also_vault, export_dir, ui) = (
                    self.all_allowed_workshop_roots(true),
                    ids.iter().filter_map(|id| self.wallpapers.get(id).cloned()).collect::<Vec<_>>(),
                    p_bool(payload, "alsoDeleteVault", false), self.settings.export_directory.clone(), self.ui(),
                );
                std::thread::spawn(move || match recycle_workshop_wallpapers(&targets, &allowed, &export_dir, also_vault) {
                    Ok((deleted_dirs, recycled_count, total_targets, freed_bytes)) => ui.send(UiCommand::DeleteCompleted { request_id: req_id, deleted_dirs, recycled_count, total_targets, freed_bytes }),
                    Err(msg) => ui.error(msg, req_id),
                });
                Ok(())
            }
            "toolbox.task.cancel" => {
                if self.toolbox_busy.load(Ordering::SeqCst) {
                    self.toolbox_cancel.store(true, Ordering::SeqCst);
            self.upscaler_dl_cancel.store(true, Ordering::SeqCst);
                    self.post_json("toolbox.progress", json!({ "taskKind": "cancelling", "message": "正在安全停止当前任务并清理临时文件…", "currentIndex": 0, "totalCount": 0, "cancellable": false }), None);
                }
                Ok(())
            }
            "wallpapers.archive-offline.request" => {
                let (busy, cancel) = self.try_acquire_toolbox()?;
                let raw = read_ids(payload);
                let items = resolve_target_items(if raw.is_empty() { &self.settings.favorite_ids } else { &raw }, &self.wallpapers);
                let (export_dir, hint, ui) = (
                    self.settings.export_directory.clone(),
                    items.first().map(|w| w.workshop_directory.clone()).or_else(|| self.settings.workshop_root.clone()),
                    self.ui(),
                );
                std::thread::spawn(move || {
                    let mig = migrate_legacy_we_archives(hint.as_deref(), &export_dir);
                    if mig.had_activity() { ui.send(UiCommand::LegacyArchiveMigrated(mig)); }
                    let res = archive_wallpapers_offline(&items, &export_dir, Some(&cancel), |p| ui.post("toolbox.progress", serde_json::to_value(p).unwrap_or_default(), None));
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok((archived_ids, dest_dir)) => ui.send(UiCommand::ArchiveOfflineCompleted { request_id: req_id, items, archived_ids, dest_dir }),
                        Err(m) if m == CANCELLED_ERR => ui.post("toolbox.cancelled", json!({ "message": "已安全停止离线典藏任务" }), req_id),
                        Err(m) => ui.error(m, req_id),
                    }
                });
                Ok(())
            }
            "wallpapers.slim-videos.request" => {
                let (busy, cancel) = self.try_acquire_toolbox()?;
                let ids = read_ids(payload);
                let mut seen = HashSet::new();
                let targets: Vec<WallpaperItem> = self.wallpapers.values().filter(|w| {
                    (ids.is_empty() || ids.contains(&w.id))
                        && w.item_type == "video" && !w.original_type.eq_ignore_ascii_case("scene")
                        && w.source_path.to_ascii_lowercase().ends_with(".mp4")
                        && (if ids.is_empty() { w.file_size >= 35 * 1024 * 1024 } else { w.file_size >= 0 })
                        && Path::new(&w.source_path).is_file() && seen.insert(canonical_path_key(&w.source_path))
                }).cloned().collect();
                let ui = self.ui();
                std::thread::spawn(move || {
                    let res = slim_workshop_videos(&targets, Some(&cancel), |p| ui.post("toolbox.progress", serde_json::to_value(p).unwrap_or_default(), None));
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok((slimmed, saved)) => {
                            let msg = if slimmed > 0 { format!("已无损感瘦身 {slimmed} 个视频，共节省 {}（原文件已在回收站）", format_byte_size(saved)) } else { "所选视频本身已高度压缩，未继续二次压制以保护画质".to_string() };
                            ui.action(msg, req_id);
                            if slimmed > 0 { ui.send(UiCommand::RefreshScanRequested { request_id: None, force: false }); }
                        }
                        Err(m) if m == CANCELLED_ERR => {
                            ui.post("toolbox.cancelled", json!({ "message": "已安全停止视频压缩，临时文件已清理" }), req_id);
                            ui.send(UiCommand::RefreshScanRequested { request_id: None, force: false });
                        }
                        Err(m) => ui.error(m, req_id),
                    }
                });
                Ok(())
            }
            "toolbox.migration.status" => {
                let all: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let mut val = serde_json::to_value(get_migration_status(&self.settings, &self.detected_roots, &all)).unwrap_or_else(|_| json!({}));
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("archiveDirectory".into(), json!(clean_path_str(&resolve_archive_directory(&self.settings))));
                }
                self.post_json("toolbox.migration.status", val, req_id.as_deref());
                Ok(())
            }
            "wallpapers.open-archive-dir.request" => {
                let dir = resolve_archive_directory(&self.settings);
                fs::create_dir_all(&dir).map_err(|e| format!("无法创建典藏目录：{e}"))?;
                open_explorer_path(&dir.to_string_lossy())?;
                self.post_json("wallpapers.action.result", json!({ "message": "已打开典藏壁纸目录" }), req_id.as_deref());
                Ok(())
            }
            "toolbox.migration.execute" => {
                let primary_root = resolve_primary_workshop_root(&self.settings, &self.detected_roots).ok_or_else(|| "未检测到可迁移的 Steam 创意工坊 431960 目录。".to_string())?;
                let (busy, _) = self.try_acquire_toolbox()?;
                let ui = self.ui();
                std::thread::spawn(move || match rfd::FileDialog::new().pick_folder() {
                    Some(dest_dir) => ui.send(UiCommand::ExecuteJunctionMigration { request_id: req_id, primary_root, dest_dir }),
                    None => { busy.store(false, Ordering::SeqCst); ui.post("toolbox.idle", json!({}), req_id); }
                });
                Ok(())
            }
            "wallpapers.we-properties.get" => {
                let w = self.find_wallpaper(read_id(payload).as_deref())?;
                let mut extra = self.get_cached_extra(&w);
                if let Some(saved) = crate::live_scene::load_scene_properties(&w.workshop_id) {
                    for prop in &mut extra.properties {
                        if let Some(val) = saved.get(&prop.key) { prop.default_value = val.clone(); }
                    }
                }
                self.post_json("wallpapers.we-properties.value", json!({ "id": w.id, "properties": extra.properties }), req_id.as_deref());
                Ok(())
            }
            "wallpapers.we-properties.preview" => {
                let props = payload.and_then(|p| p.get("properties")).filter(|v| v.is_object()).ok_or_else(|| "缺少要应用的壁纸属性参数。".to_string())?;
                let w = self.find_wallpaper(read_id(payload).as_deref())?;
                crate::live_scene::save_scene_properties(&w.workshop_id, props)?;
                self.live_scenes.invalidate(&w.id);
                self.post_json("wallpapers.scene-live.invalidate", json!({ "ids": [w.id] }), req_id.as_deref());
                Ok(())
            }
            "wallpapers.we-properties.apply" => {
                let props = payload.and_then(|p| p.get("properties")).filter(|v| v.is_object()).ok_or_else(|| "缺少要同步的壁纸属性参数。".to_string())?;
                let w = self.find_wallpaper(read_id(payload).as_deref())?;
                let _ = crate::live_scene::save_scene_properties(&w.workshop_id, props);
                self.live_scenes.invalidate(&w.id);
                self.post_json("wallpapers.scene-live.invalidate", json!({ "ids": [w.id] }), None);
                let synced = apply_wallpaper_properties(&w, &props.to_string())?;
                let msg = if synced { format!("已实时生效并同步「{}」的隐藏开关到 Wallpaper Engine", w.title) } else { format!("已在软件内保存并实时生效（「{}」当前未设为桌面，未更改桌面壁纸）", w.title) };
                self.post_json("wallpapers.action.result", json!({ "message": msg }), req_id.as_deref());
                Ok(())
            }
            "shell.open-path.request" => {
                let path = p_str(payload, "path").unwrap_or("").trim();
                if !is_safe_local_open_path(path) { return Err("仅允许打开本机存在的本地路径。".to_string()); }
                open_explorer_path(path)
            }
            "shell.open-url.request" => {
                let url = p_str(payload, "url").unwrap_or("");
                let copy_text = p_str(payload, "copyText").map(str::trim).filter(|s| !s.is_empty());
                let toast_msg = p_str(payload, "toastMessage").map(str::trim).filter(|s| !s.is_empty());
                open_external_url(url)?;
                let copied = copy_text.is_none_or(|t| copy_text_to_clipboard(t).is_ok());
                if let Some(msg) = toast_msg {
                    let final_msg = if let (Some(t), false) = (copy_text, copied) { format!("已打开交流反馈链接（剪贴板暂被占用，群号：{t}）") } else { msg.to_string() };
                    self.post_json("app.toast", json!({ "message": final_msg }), req_id.as_deref());
                }
                Ok(())
            }
            "app.check-update.request" => {
                let cur = p_str(payload, "currentVersion").map(str::trim).filter(|s| !s.is_empty()).unwrap_or(env!("CARGO_PKG_VERSION")).to_string();
                let silent = p_bool(payload, "silent", false);
                let ui = self.ui();
                std::thread::spawn(move || match crate::updater::fetch_latest_release(&cur) {
                    Ok(info) => ui.post("app.update.info", json!({ "info": info, "silent": silent }), req_id),
                    Err(m) => if !silent { ui.error(m, req_id); },
                });
                Ok(())
            }
            "app.update.download.request" => {
                let download_url = p_str(payload, "downloadUrl").map(str::trim).filter(|s| !s.is_empty())
                    .ok_or_else(|| "当前版本未附带 Windows 可执行安装包，请前往 GitHub 发布页手动下载。".to_string())?.to_string();
                let sha256_url = p_str(payload, "sha256Url").map(str::trim).filter(|s| !s.is_empty()).map(String::from);
                let asset_size = payload.and_then(|p| p.get("assetSize")).and_then(|v| v.as_u64());
                if self.update_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                    return Err("已有云更新正在下载中，请稍候。".to_string());
                }
                self.update_cancel.store(false, Ordering::SeqCst);
                let (busy, cancel, ui) = (self.update_busy.clone(), self.update_cancel.clone(), self.ui());
                std::thread::spawn(move || {
                    let res = crate::updater::download_and_apply_update(&download_url, sha256_url.as_deref(), asset_size, &cancel, |p| {
                        ui.post("app.update.progress", serde_json::to_value(p).unwrap_or_default(), None);
                    });
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok(exe_path) => ui.send(UiCommand::ApplyCloudUpdateRestart { exe_path }),
                        Err(m) if m == CANCELLED_ERR => ui.post("app.update.cancelled", json!({ "message": "已取消云更新下载" }), req_id),
                        Err(m) => ui.post("app.update.error", json!({ "message": m }), req_id),
                    }
                });
                Ok(())
            }
            "app.update.cancel.request" => {
                if self.update_busy.load(Ordering::SeqCst) { self.update_cancel.store(true, Ordering::SeqCst); }
                Ok(())
            }
            "wallpapers.import-local.pick" => {
                let (ui, use_hw, export_dir) = (self.ui(), self.active_hw_accel == "gpu", self.settings.export_directory.clone());
                std::thread::spawn(move || {
                    let paths = pick_local_wallpaper_files();
                    if paths.is_empty() {
                        ui.post("wallpapers.import-local.idle", json!({}), req_id);
                        return;
                    }
                    let total = paths.len();
                    let mut imported_items = Vec::new();
                    let mut all_metas = HashMap::new();
                    let mut first_err: Option<String> = None;
                    for (idx, p) in paths.iter().enumerate() {
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("wallpaper").to_string();
                        let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_uppercase).unwrap_or_default();
                        let media_type = if crate::media::detect_media_type(p) == Some("video") { "video" } else { "image" };
                        ui.post("wallpapers.import-local.progress", json!({
                            "current": idx + 1, "total": total, "fileName": name, "ext": ext,
                            "mediaType": media_type, "percent": ((idx as f64) / (total as f64) * 100.0).round(),
                        }), None);
                        match import_local_wallpaper_file(p) {
                            Ok((dir, _)) => {
                                let scanned = scan_single_imported_dir(&dir, use_hw);
                                let metas = compute_items_meta(&scanned, &export_dir);
                                imported_items.extend(scanned);
                                all_metas.extend(metas);
                            }
                            Err(err) => { if first_err.is_none() { first_err = Some(err); } }
                        }
                    }
                    if imported_items.is_empty() {
                        ui.error(first_err.unwrap_or_else(|| "未导入任何有效壁纸文件。".to_string()), req_id);
                    } else {
                        ui.send(UiCommand::LocalWallpapersImported { request_id: req_id, items: imported_items, metas: all_metas });
                    }
                });
                Ok(())
            }
            "wallpapers.import-local.drop" => {
                let entries: Vec<(String, String)> = payload.and_then(|p| p.get("files")).and_then(|v| v.as_array())
                    .map(|arr| arr.iter().filter_map(|it| {
                        Some((it.get("name")?.as_str()?.to_string(), it.get("dataBase64")?.as_str()?.to_string()))
                    }).collect())
                    .unwrap_or_default();
                if entries.is_empty() { return Err("未检测到可导入的文件内容。".to_string()); }
                let (ui, use_hw, export_dir) = (self.ui(), self.active_hw_accel == "gpu", self.settings.export_directory.clone());
                std::thread::spawn(move || {
                    let total = entries.len();
                    let mut imported_items = Vec::new();
                    let mut all_metas = HashMap::new();
                    let mut first_err: Option<String> = None;
                    for (idx, (name, b64)) in entries.into_iter().enumerate() {
                        let ext = Path::new(&name).extension().and_then(|e| e.to_str()).map(str::to_ascii_uppercase).unwrap_or_default();
                        let is_vid = matches!(ext.as_str(), "MP4" | "WEBM" | "MKV" | "MOV" | "AVI" | "M4V");
                        ui.post("wallpapers.import-local.progress", json!({
                            "current": idx + 1, "total": total, "fileName": name, "ext": ext,
                            "mediaType": if is_vid { "video" } else { "image" },
                            "percent": ((idx as f64) / (total as f64) * 100.0).round(),
                        }), None);
                        match decode_base64_bytes(&b64).and_then(|bytes| import_local_wallpaper_bytes(&name, &bytes)) {
                            Ok((dir, _)) => {
                                let scanned = scan_single_imported_dir(&dir, use_hw);
                                let metas = compute_items_meta(&scanned, &export_dir);
                                imported_items.extend(scanned);
                                all_metas.extend(metas);
                            }
                            Err(err) => { if first_err.is_none() { first_err = Some(err); } }
                        }
                    }
                    if imported_items.is_empty() {
                        ui.error(first_err.unwrap_or_else(|| "未导入任何有效壁纸文件。".to_string()), req_id);
                    } else {
                        ui.send(UiCommand::LocalWallpapersImported { request_id: req_id, items: imported_items, metas: all_metas });
                    }
                });
                Ok(())
            }
            "wallpapers.scene.record-video" => {
                let id = p_str(payload, "id").ok_or_else(|| "缺少壁纸 ID。".to_string())?;
                let item = self.wallpapers.get(id).cloned().ok_or_else(|| "找不到该 2D 场景壁纸。".to_string())?;
                if !crate::live_scene::is_runnable_scene_project(&item) {
                    return Err("该壁纸不是可实时渲染的 2D 动态场景，无法录制动态视频。".to_string());
                }
                let destination = p_str(payload, "destination").unwrap_or("save-as").to_string();
                let peer_for_ipad = if destination == "send-ipad" {
                    let Some(peer) = self.localsend.find_peer(p_str(payload, "peerFingerprint")) else {
                        self.localsend.refresh_discovery();
                        return Err("未在局域网发现已打开的 WallPull iPad 设备，请先打开 iPad 端或改选导出到本机。".to_string());
                    };
                    Some(peer)
                } else {
                    None
                };
                let (busy, cancel) = self.try_acquire_toolbox()?;
                let opts = SceneRecordOptions {
                    duration_secs: payload.and_then(|p| p.get("durationSecs")).and_then(Value::as_u64).unwrap_or(8) as u32,
                    fps: payload.and_then(|p| p.get("fps")).and_then(Value::as_u64).unwrap_or(60) as u32,
                    resolution: p_str(payload, "resolution").unwrap_or("1080p").to_string(),
                    include_audio: p_bool(payload, "includeAudio", true),
                };
                let (export_dir, use_hw, ls, ui) = (
                    self.settings.export_directory.clone(),
                    self.active_hw_accel == "gpu",
                    self.localsend.clone(),
                    self.ui(),
                );
                std::thread::spawn(move || {
                    let out_path = if destination == "save-as" {
                        let Some(chosen) = pick_save_mp4_path(&format!("{} ({}fps)", item.title, opts.fps), &export_dir) else {
                            busy.store(false, Ordering::SeqCst);
                            ui.post("toolbox.idle", json!({}), req_id);
                            return;
                        };
                        chosen
                    } else {
                        let safe = get_safe_file_name(&format!("{}-{}fps", item.title, opts.fps), "scene-live");
                        cache_root().join("scene_recordings").join(format!("{safe}.mp4"))
                    };
                    let rec = record_scene_to_video(&item, &opts, &out_path, &cancel, |p| {
                        ui.post("toolbox.progress", serde_json::to_value(p).unwrap_or_default(), None);
                    });
                    busy.store(false, Ordering::SeqCst);
                    match rec {
                        Ok((w, h, bytes)) => {
                            if destination == "import-library" {
                                match import_local_wallpaper_file(&out_path) {
                                    Ok((dir, _)) => {
                                        let _ = fs::remove_file(&out_path);
                                        let scanned = scan_single_imported_dir(&dir, use_hw);
                                        let metas = compute_items_meta(&scanned, &export_dir);
                                        ui.send(UiCommand::LocalWallpapersImported { request_id: None, items: scanned, metas });
                                        let msg = format!("已录制 {w}×{h} {}fps 动态视频并收入本机壁纸库（{}）", opts.fps, format_byte_size(bytes as i64));
                                        ui.post("wallpapers.scene.record-video.result", json!({
                                            "wallpaperId": item.id,
                                            "title": item.title,
                                            "width": w,
                                            "height": h,
                                            "fps": opts.fps,
                                            "fileSize": bytes,
                                            "destination": "import-library",
                                            "outputPath": dir.to_string_lossy(),
                                            "message": msg,
                                        }), req_id.clone());
                                        ui.post("wallpapers.action.result", json!({
                                            "message": msg,
                                            "destination": dir.to_string_lossy(),
                                        }), req_id);
                                    }
                                    Err(err) => ui.error(err, req_id),
                                }
                            } else if destination == "send-ipad" && let Some(peer) = peer_for_ipad {
                                let transfer_file = OutgoingTransferFile {
                                    id: format!("scene-rec-{}", item.workshop_id),
                                    file_name: out_path.file_name().and_then(|n| n.to_str()).unwrap_or("scene.mp4").to_string(),
                                    mime_type: "video/mp4".to_string(),
                                    source: TransferSource::File(out_path.clone()),
                                    wallpull_target: "vault".to_string(),
                                    wallpull_kind: "video".to_string(),
                                    wallpull_title: format!("{}（动态）", item.title),
                                    wallpull_resolution: Some(format!("{w} × {h}")),
                                    wallpull_item_id: None,
                                    wallpull_has_scene_layers: false,
                                    wallpull_content_rating: None,
                                };
                                let ui_prog = ui.clone();
                                let send_res = ls.send_files_to_peer_with_progress(&peer, &[transfer_file], move |p: SendProgressInfo| {
                                    ui_prog.post("localsend.progress", serde_json::to_value(p).unwrap_or_default(), None);
                                });
                                ui.post("localsend.progress", Value::Null, None);
                                let _ = fs::remove_file(&out_path);
                                match send_res {
                                    Ok(_) => {
                                        let msg = format!("已录制 {w}×{h} {}fps 动态视频并推送到 {}", opts.fps, peer.alias);
                                        ui.post("wallpapers.scene.record-video.result", json!({
                                            "wallpaperId": item.id,
                                            "title": item.title,
                                            "width": w,
                                            "height": h,
                                            "fps": opts.fps,
                                            "fileSize": bytes,
                                            "destination": "send-ipad",
                                            "peerAlias": peer.alias,
                                            "message": msg,
                                        }), req_id.clone());
                                        ui.post("wallpapers.action.result", json!({
                                            "message": msg,
                                        }), req_id);
                                    }
                                    Err(SendTransferError::PairingRequired) => {
                                        ui.error(format!("设备「{}」尚未完成配对，请先在局域网传图完成配对后再直传动态场景。", peer.alias), req_id);
                                    }
                                    Err(SendTransferError::Message(m)) => ui.error(m, req_id),
                                }
                            } else {
                                let msg = format!("动态场景视频已保存：{w}×{h} {}fps（{}）", opts.fps, format_byte_size(bytes as i64));
                                ui.post("wallpapers.scene.record-video.result", json!({
                                    "wallpaperId": item.id,
                                    "title": item.title,
                                    "width": w,
                                    "height": h,
                                    "fps": opts.fps,
                                    "fileSize": bytes,
                                    "destination": "save-as",
                                    "outputPath": out_path.to_string_lossy(),
                                    "message": msg,
                                }), req_id.clone());
                                ui.post("wallpapers.action.result", json!({
                                    "message": msg,
                                    "destination": out_path.to_string_lossy(),
                                }), req_id);
                            }
                        }
                        Err(m) if m == CANCELLED_ERR => {
                            let _ = fs::remove_file(&out_path);
                            ui.post("toolbox.cancelled", json!({ "message": "已停止 2D 场景视频录制" }), req_id);
                        }
                        Err(m) => {
                            let _ = fs::remove_file(&out_path);
                            ui.error(m, req_id);
                        }
                    }
                });
                Ok(())
            }
            "upscaler.status.request" => {
                let ui = self.ui();
                std::thread::spawn(move || {
                    ui.post("upscaler.status", serde_json::to_value(crate::upscaler::get_upscaler_status()).unwrap_or_default(), req_id);
                });
                Ok(())
            }
            "upscaler.open-dir.request" => {
                let d = crate::upscaler::upscaler_root();
                fs::create_dir_all(&d).map_err(|e| format!("创建超分模型目录失败：{e}"))?;
                open_explorer_path(&d.to_string_lossy())
            }
            "upscaler.import-custom.request" => {
                let ui = self.ui();
                std::thread::spawn(move || match crate::upscaler::import_custom_upscaler_models() {
                    Ok((n, status)) => {
                        ui.post("upscaler.status", serde_json::to_value(status).unwrap_or_default(), req_id);
                        if n > 0 { ui.post("app.toast", json!({ "message": format!("已导入 {n} 个自定义超分模型文件") }), None); }
                    }
                    Err(e) => ui.error(e, req_id),
                });
                Ok(())
            }
            "upscaler.download.request" => {
                let targets: Vec<String> = payload.and_then(|p| p.get("targets")).and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                if targets.is_empty() { return Err("请先选择要下载的超分引擎或模型。".to_string()); }
                if self.upscaler_dl_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                    return Err("正在下载超分引擎/模型，请等待当前任务完成或先取消。".to_string());
                }
                self.upscaler_dl_cancel.store(false, Ordering::SeqCst);
                let (busy, cancel, ui) = (self.upscaler_dl_busy.clone(), self.upscaler_dl_cancel.clone(), self.ui());
                std::thread::spawn(move || {
                    let res = crate::upscaler::download_upscaler_targets(&targets, &cancel, |p| {
                        ui.post("upscaler.download.progress", serde_json::to_value(p).unwrap_or_default(), None);
                    });
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok(status) => ui.post("upscaler.download.result", json!({ "status": status }), req_id),
                        Err(m) if m == CANCELLED_ERR => ui.post("upscaler.download.cancelled", json!({ "message": "已取消模型下载" }), req_id),
                        Err(m) => ui.post("upscaler.download.error", json!({ "message": m }), req_id),
                    }
                });
                Ok(())
            }
            "upscaler.download.cancel" => {
                if self.upscaler_dl_busy.load(Ordering::SeqCst) { self.upscaler_dl_cancel.store(true, Ordering::SeqCst); }
                Ok(())
            }
            "upscaler.run.request" => {
                let id = p_str(payload, "id").ok_or_else(|| "缺少壁纸 ID。".to_string())?;
                let item = self.wallpapers.get(id).cloned().ok_or_else(|| "找不到该壁纸。".to_string())?;
                let asset_idx = p_usize(payload, "assetIndex");
                let is_video = item.item_type == "video";
                let default_model = if is_video { "video2x:anime4k-fast" } else { "vulkan:realcugan-pro" };
                let model_id = p_str(payload, "modelId").unwrap_or(default_model).to_string();
                let scale = payload.and_then(|p| p.get("scale")).and_then(Value::as_u64).unwrap_or(if is_video { 2 } else { 4 }) as u32;
                let denoise = payload.and_then(|p| p.get("denoise")).and_then(Value::as_i64).unwrap_or(if is_video { 0 } else { -1 }) as i32;

                // Ensure the upscaled output cache directory is mapped to its virtual host
                let upscaled_dir = cache_root().join("upscaled");
                let _ = fs::create_dir_all(&upscaled_dir);
                self.map_media_root("upscaled.wallpapervault", &upscaled_dir.to_string_lossy());

                if is_video {
                    let src_path = PathBuf::from(&item.source_path);
                    if !src_path.is_file() {
                        return Err("找不到可超分修复的视频源文件。".to_string());
                    }
                    let (busy, cancel) = self.try_acquire_toolbox()?;
                    let ui = self.ui();
                    std::thread::spawn(move || {
                        let res = crate::upscaler::run_ai_video_upscale(&src_path, &model_id, scale, denoise, &cancel, |p| {
                            ui.post("toolbox.progress", serde_json::to_value(p).unwrap_or_default(), None);
                        });
                        busy.store(false, Ordering::SeqCst);
                        match res {
                            Ok(info) => {
                                let preview_url = format!("https://upscaled.wallpapervault/{}", encode_url_path(&info.cache_rel));
                                let before_frame_url = info.before_frame_rel.as_deref()
                                    .map(|r| format!("https://upscaled.wallpapervault/{}", encode_url_path(r)));
                                let after_frame_url = info.after_frame_rel.as_deref()
                                    .map(|r| format!("https://upscaled.wallpapervault/{}", encode_url_path(r)));
                                ui.post("upscaler.run.result", json!({
                                    "wallpaperId": item.id,
                                    "outputPath": info.output_path,
                                    "previewUrl": preview_url,
                                    "isVideo": true,
                                    "beforeFrameUrl": before_frame_url,
                                    "afterFrameUrl": after_frame_url,
                                    "width": info.width,
                                    "height": info.height,
                                    "origWidth": info.orig_width,
                                    "origHeight": info.orig_height,
                                    "fileSize": info.file_size,
                                    "elapsedMs": info.elapsed_ms,
                                    "engineLabel": info.engine_label,
                                    "modelName": info.model_name,
                                    "fps": info.fps,
                                    "frameCount": info.frame_count,
                                }), req_id);
                            }
                            Err(m) if m == CANCELLED_ERR => ui.post("toolbox.cancelled", json!({ "message": "已停止视频 AI 超分" }), req_id),
                            Err(m) => ui.error(m, req_id),
                        }
                    });
                    return Ok(());
                }

                let is_live_scene_target = asset_idx.is_none() && crate::live_scene::is_runnable_scene_project(&item);
                let is_scene_wallpaper = asset_idx.is_none() && item.original_type.eq_ignore_ascii_case("scene");
                let resolved = crate::we_bridge::resolve_wallpaper_asset_path(&item, asset_idx);
                let live_poster = is_scene_wallpaper
                    .then(|| crate::live_scene::existing_scene_live_poster(&item.workshop_id, Path::new(&item.workshop_directory)))
                    .flatten();

                let fallback_src = if let Some(ref lp) = live_poster && Path::new(lp).is_file() {
                    PathBuf::from(lp)
                } else if is_scene_wallpaper && !item.preview_path.is_empty() && Path::new(&item.preview_path).is_file() {
                    PathBuf::from(&item.preview_path)
                } else if !resolved.is_empty() && Path::new(&resolved).is_file() {
                    PathBuf::from(&resolved)
                } else {
                    PathBuf::from(&item.preview_path)
                };
                if !is_live_scene_target && !fallback_src.is_file() {
                    return Err("找不到可超分修复的图片文件。".to_string());
                }
                let fallback_orig_url = self.try_build_media_url(&fallback_src.to_string_lossy(), false);
                let (busy, cancel) = self.try_acquire_toolbox()?;
                let ui = self.ui();
                std::thread::spawn(move || {
                    let mut orig_preview_url = fallback_orig_url;
                    let src_path = if is_live_scene_target {
                        ui.post("toolbox.progress", serde_json::to_value(crate::models::ToolboxProgressPayload {
                            task_kind: "upscale".into(),
                            message: "正在合成 2D 动态场景高清帧…".into(),
                            current_index: 0, total_count: 100,
                            file_percent: Some(2.0), overall_percent: Some(2.0),
                            saved_bytes: None, eta_seconds: None, cancellable: true,
                        }).unwrap_or_default(), None);
                        let snap_name = format!(
                            "scene_src_{}_{}.png",
                            get_safe_file_name(&item.workshop_id, "scene"),
                            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
                        );
                        let snap_path = upscaled_dir.join(&snap_name);
                        // Square 2560x2560 bounding box preserves exact native dimensions & ratio
                        // for every aspect ratio (16:9, 16:10, 21:9, 1:1, 9:16 portrait).
                        match capture_scene_snapshot_png(&item, 2560, 2560, &snap_path, &cancel) {
                            Ok(_) => {
                                orig_preview_url = Some(format!("https://upscaled.wallpapervault/{}", encode_url_path(&snap_name)));
                                snap_path
                            }
                            Err(e) if e == CANCELLED_ERR => {
                                busy.store(false, Ordering::SeqCst);
                                ui.post("toolbox.cancelled", json!({ "message": "已停止 AI 超分修复" }), req_id);
                                return;
                            }
                            Err(_) => fallback_src,
                        }
                    } else {
                        fallback_src
                    };
                    let res = crate::upscaler::run_ai_upscale(&src_path, &model_id, scale, denoise, &cancel, |p| {
                        ui.post("toolbox.progress", serde_json::to_value(p).unwrap_or_default(), None);
                    });
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok(info) => {
                            let preview_url = format!("https://upscaled.wallpapervault/{}", encode_url_path(&info.cache_rel));
                            ui.post("upscaler.run.result", json!({
                                "wallpaperId": item.id,
                                "outputPath": info.output_path,
                                "previewUrl": preview_url,
                                "origPreviewUrl": orig_preview_url,
                                "isVideo": false,
                                "width": info.width,
                                "height": info.height,
                                "origWidth": info.orig_width,
                                "origHeight": info.orig_height,
                                "fileSize": info.file_size,
                                "elapsedMs": info.elapsed_ms,
                                "engineLabel": info.engine_label,
                                "modelName": info.model_name,
                            }), req_id);
                        }
                        Err(m) if m == CANCELLED_ERR => ui.post("toolbox.cancelled", json!({ "message": "已停止 AI 超分修复" }), req_id),
                        Err(m) => ui.error(m, req_id),
                    }
                });
                Ok(())
            }
            "upscaler.save-result.request" => {
                let out_path = PathBuf::from(p_str(payload, "outputPath").ok_or_else(|| "缺少超分结果路径。".to_string())?);
                if !out_path.is_file() { return Err("超分结果文件已失效，请重新运行超分。".to_string()); }
                let mode = p_str(payload, "mode").unwrap_or("save-as").to_string();
                let title = p_str(payload, "title").unwrap_or("壁纸超分").to_string();
                let is_video = out_path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
                let ext = if is_video { "mp4" } else { "png" };
                let (export_dir, use_hw, ui) = (self.settings.export_directory.clone(), self.active_hw_accel == "gpu", self.ui());
                std::thread::spawn(move || {
                    match mode.as_str() {
                        "open-folder" => match open_explorer_path(&out_path.to_string_lossy()) {
                            Ok(()) => {}
                            Err(e) => ui.error(e, req_id),
                        },
                        "copy" => match copy_media_to_clipboard(&out_path, !is_video) {
                            Ok(()) => ui.post("app.toast", json!({ "message": if is_video { "已复制超分视频文件到剪贴板" } else { "已复制 4K 超分高清图到剪贴板" } }), req_id),
                            Err(e) => ui.error(e, req_id),
                        },
                        "set-desktop" => match apply_custom_image(&out_path, &format!("{title} (AI 超分)")) {
                            Ok(_) => ui.post("app.toast", json!({ "message": "已将 AI 超分高清壁纸设为桌面" }), req_id),
                            Err(e) => ui.error(e, req_id),
                        },
                        "import-library" => {
                            let safe = get_safe_file_name(&format!("{title} (AI超分)"), "upscaled");
                            let named = out_path.with_file_name(format!("{safe}.{ext}"));
                            let src_to_import = if fs::copy(&out_path, &named).is_ok() { named.clone() } else { out_path.clone() };
                            let res = import_local_wallpaper_file(&src_to_import);
                            if src_to_import != out_path { let _ = fs::remove_file(&src_to_import); }
                            match res {
                                Ok((dir, _)) => {
                                    let scanned = scan_single_imported_dir(&dir, use_hw);
                                    let metas = compute_items_meta(&scanned, &export_dir);
                                    ui.send(UiCommand::LocalWallpapersImported { request_id: None, items: scanned, metas });
                                    ui.post("wallpapers.action.result", json!({
                                        "message": format!("已将「{title}」超分高清版收入本机壁纸库"),
                                        "destination": dir.to_string_lossy(),
                                    }), req_id);
                                }
                                Err(e) => ui.error(e, req_id),
                            }
                        }
                        _ => {
                            let safe = get_safe_file_name(&format!("{title}-4K"), "upscaled");
                            let filter_label = if is_video { "MP4 超分视频" } else { "PNG 高清图" };
                            let mut dlg = rfd::FileDialog::new().add_filter(filter_label, &[ext]).set_file_name(format!("{safe}.{ext}"));
                            let exp = Path::new(&export_dir);
                            if exp.is_dir() { dlg = dlg.set_directory(exp); }
                            if let Some(dest) = dlg.save_file() {
                                let final_dest = if dest.extension().is_some() { dest } else { dest.with_extension(ext) };
                                match fs::copy(&out_path, &final_dest) {
                                    Ok(_) => ui.post("wallpapers.action.result", json!({
                                        "message": if is_video { "AI 超分高清视频已保存" } else { "AI 超分高清图已保存" },
                                        "destination": final_dest.to_string_lossy(),
                                    }), req_id),
                                    Err(e) => ui.error(format!("保存超分文件失败：{e}"), req_id),
                                }
                            }
                        }
                    }
                });
                Ok(())
            }
            "wallpapers.health.scan" => {
                let check_online = p_bool(payload, "checkOnline", true);
                let roots = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
                let items: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let (export_dir, ui) = (self.settings.export_directory.clone(), self.ui());
                std::thread::spawn(move || {
                    let report = crate::scanner::inspect_workshop_health(&roots, &items, &export_dir, check_online);
                    ui.post("wallpapers.health.result", serde_json::to_value(report).unwrap_or_default(), req_id);
                });
                Ok(())
            }
            "wallpapers.health.clean-zombies" => {
                let dirs: Vec<String> = payload.and_then(|p| p.get("dirs")).and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                if dirs.is_empty() { return Err("请先选择要清理的残留僵尸目录。".to_string()); }
                let roots = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
                let items: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let (export_dir, ui) = (self.settings.export_directory.clone(), self.ui());
                std::thread::spawn(move || match crate::actions::recycle_zombie_directories(&dirs) {
                    Ok((count, freed)) => {
                        let report = crate::scanner::inspect_workshop_health(&roots, &items, &export_dir, false);
                        ui.post("wallpapers.health.result", serde_json::to_value(report).unwrap_or_default(), None);
                        ui.post("app.toast", json!({
                            "message": format!("已清理 {count} 个 Steam 退订残留目录，释放 {}", format_byte_size(freed)),
                        }), req_id);
                    }
                    Err(e) => ui.error(e, req_id),
                });
                Ok(())
            }
            "toolbox.media.pick" => {
                let ui = self.ui();
                std::thread::spawn(move || {
                    let files = pick_toolbox_media_files();
                    if !files.is_empty() { ui.post("toolbox.media.picked", json!({ "files": files }), req_id); }
                });
                Ok(())
            }
            "toolbox.media.convert" => {
                let paths: Vec<String> = payload.and_then(|p| p.get("paths")).and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                if paths.is_empty() { return Err("请先添加要转换的文件。".to_string()); }
                let (busy, cancel) = self.try_acquire_toolbox()?;
                let (fmt, strip, trim, export_dir, ui) = (
                    p_str(payload, "targetFormat").unwrap_or("png").to_string(),
                    p_bool(payload, "stripMetadata", false), p_bool(payload, "trimTransparency", false),
                    self.settings.export_directory.clone(), self.ui(),
                );
                std::thread::spawn(move || {
                    let res = convert_toolbox_media(&paths, &fmt, strip, trim, &export_dir, Some(&cancel), |p| ui.post("toolbox.progress", serde_json::to_value(p).unwrap_or_default(), None));
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok((n, out)) => ui.post("wallpapers.action.result", json!({ "message": format!("格式转换完成：已输出 {n} 个文件"), "destination": out }), req_id),
                        Err(m) if m == CANCELLED_ERR => ui.post("toolbox.cancelled", json!({ "message": "已安全停止格式转换，临时文件已清理" }), req_id),
                        Err(m) => ui.error(m, req_id),
                    }
                });
                Ok(())
            }
            "toolbox.packages.unpack" => {
                let (busy, cancel) = self.try_acquire_toolbox()?;
                let (export_dir, ui) = (self.settings.export_directory.clone(), self.ui());
                std::thread::spawn(move || {
                    let res = unpack_external_packages(&export_dir, Some(&cancel), |p| ui.post("toolbox.progress", serde_json::to_value(p).unwrap_or_default(), None));
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok(Some((f, t, dest))) => ui.post("wallpapers.action.result", json!({ "message": format!("解包完成：已提取 {f} 个文件（含 {t} 张 PNG 贴图）"), "destination": dest }), req_id),
                        Ok(None) => ui.post("toolbox.idle", json!({}), req_id),
                        Err(m) if m == CANCELLED_ERR => ui.post("toolbox.cancelled", json!({ "message": "已安全停止外部解包任务" }), req_id),
                        Err(m) => ui.error(m, req_id),
                    }
                });
                Ok(())
            }
            "settings.clear-cache.request" => {
                self.live_scenes.clear();
                self.close_studio_internal();
                self.localsend.clear_runtime_caches();
                self.clear_dynamic_media_hosts();
                let ui = self.ui();
                std::thread::spawn(move || {
                    let (freed_mb, after_bytes) = clear_media_cache();
                    ui.send(UiCommand::ClearCacheCompleted { request_id: req_id, freed_mb, after_bytes });
                });
                Ok(())
            }
            "settings.pick-cache.request" => { self.spawn_folder_picker(req_id, |r, p| UiCommand::PickedCacheDir { request_id: r, path: p }); Ok(()) }
            "settings.reset-cache-dir.request" => self.apply_cache_directory_change(None, req_id),
            "settings.open-cache-dir.request" => { let dir = cache_root(); let _ = fs::create_dir_all(&dir); open_explorer_path(&clean_path_str(&dir)) }
            "settings.get.request" => { self.post_json("settings.value", &self.settings, req_id.as_deref()); Ok(()) }
            "settings.update.request" => {
                let parsed: AppSettings = serde_json::from_value(payload.ok_or_else(|| "设置内容为空。".to_string())?.clone()).map_err(|_| "设置内容无效。".to_string())?;
                let prev = self.settings.clone();
                let mut next = sanitize_settings(parsed);
                next.localsend_device_id = self.settings.localsend_device_id.clone();
                next.localsend_pair_pin = self.settings.localsend_pair_pin.clone();
                next.localsend_trusted_peers = self.settings.localsend_trusted_peers.clone();
                let cache_changed = prev.custom_cache_directory != next.custom_cache_directory;
                let next_cache_opt = if cache_changed { self.validate_custom_cache_dir(next.custom_cache_directory.as_deref())? } else { next.custom_cache_directory.clone() };
                next.custom_cache_directory = next_cache_opt.clone();
                let prev_cache = cache_root();
                let ffmpeg_changed = prev.custom_ffmpeg_path != next.custom_ffmpeg_path;
                let watcher_changed = prev.workshop_root != next.workshop_root || prev.export_directory != next.export_directory;
                let ls_changed = prev.localsend_enabled != next.localsend_enabled || prev.localsend_alias != next.localsend_alias || prev.export_directory != next.export_directory;
                let fav_changed = prev.favorite_ids != next.favorite_ids;

                save_settings_to(&settings_file_path(), &next)?;
                self.settings = next;
                if cache_changed {
                    self.live_scenes.clear();
                    self.close_studio_internal();
                    self.localsend.clear_runtime_caches();
                    self.scan_cancel.store(true, Ordering::SeqCst);
                    self.scan_busy.store(false, Ordering::SeqCst);
                    self.precomputed_meta.clear();
                    set_custom_cache_override(self.settings.custom_cache_directory.as_deref());
                    let next_cache = cache_root();
                    let _ = fs::create_dir_all(&next_cache);
                    self.clear_dynamic_media_hosts();
                    self.map_initial_media_roots();
                    if !prev_cache.to_string_lossy().eq_ignore_ascii_case(&next_cache.to_string_lossy()) {
                        let ui = self.ui();
                        std::thread::spawn(move || { let _ = clear_media_cache_at(&prev_cache); ui.send(UiCommand::ApplyCacheSize(calculate_cache_size_bytes())); });
                    }
                    self.start_scan(None, false);
                }
                if ffmpeg_changed { set_custom_ffmpeg_override(self.settings.custom_ffmpeg_path.as_deref()); }
                if watcher_changed { self.sync_watcher_roots(); }
                if ls_changed { self.localsend.update_config(self.settings.localsend_enabled, &self.settings.localsend_alias, &self.settings.export_directory); }
                if fav_changed { self.localsend.set_favorite_ids(&self.settings.favorite_ids); }
                if prev.theme_mode != self.settings.theme_mode { self.apply_window_theme(self.settings.theme_mode == "dark"); }
                self.post_json("settings.value", &self.settings, req_id.as_deref());
                if ffmpeg_changed { self.spawn_ffmpeg_status_probe(req_id.clone()); }
                if ls_changed || fav_changed { self.post_json("localsend.status", self.localsend.status_snapshot(), req_id.as_deref()); }
                Ok(())
            }
            "settings.pick-workshop.request" => { self.spawn_folder_picker(req_id, |r, p| UiCommand::PickedWorkshopRoot { request_id: r, path: p }); Ok(()) }
            "settings.pick-export.request" => { self.spawn_folder_picker(req_id, |r, p| UiCommand::PickedExportDir { request_id: r, path: p }); Ok(()) }
            "settings.detect-workshop.request" => {
                let ui = self.ui();
                std::thread::spawn(move || ui.send(UiCommand::DetectWorkshopCompleted { request_id: req_id, detected: locate_workshop_roots(None) }));
                Ok(())
            }
            "localsend.status.request" => { self.post_json("localsend.status", self.localsend.status_snapshot(), req_id.as_deref()); Ok(()) }
            "localsend.scan.request" => { self.localsend.refresh_discovery(); self.post_json("localsend.status", self.localsend.status_snapshot(), req_id.as_deref()); Ok(()) }
            "localsend.rotate-pin.request" => {
                let pin = self.localsend.rotate_pair_pin();
                self.settings.localsend_pair_pin = pin.clone();
                let _ = save_settings_to(&settings_file_path(), &self.settings);
                self.post_json("localsend.status", self.localsend.status_snapshot(), req_id.as_deref());
                self.post_json("wallpapers.action.result", json!({ "message": format!("已刷新配对码：{pin}") }), req_id.as_deref());
                Ok(())
            }
            "localsend.unpair-all.request" => {
                self.settings.localsend_trusted_peers = self.localsend.clear_trusted_peers();
                let _ = save_settings_to(&settings_file_path(), &self.settings);
                self.post_json("localsend.status", self.localsend.status_snapshot(), req_id.as_deref());
                self.post_json("wallpapers.action.result", json!({ "message": "已解除所有局域网设备配对，下次连接需重新输入配对码" }), req_id.as_deref());
                Ok(())
            }
            "localsend.pair.request" => {
                let peer = self.localsend.find_peer(p_str(payload, "peerFingerprint")).ok_or_else(|| "未找到要配对的目标设备，请刷新局域网扫描后重试。".to_string())?;
                let (pin, ls, ui, fp) = (p_str(payload, "pin").unwrap_or("").trim().to_string(), self.localsend.clone(), self.ui(), peer.fingerprint.clone());
                std::thread::spawn(move || {
                    let (ok, message) = match ls.pair_with_peer(&peer, &pin) { Ok(m) => (true, m), Err(e) => (false, e) };
                    ui.post("localsend.pair.result", json!({ "ok": ok, "peerFingerprint": fp, "message": message }), req_id);
                });
                Ok(())
            }
            "localsend.send.request" => self.handle_localsend_send(payload, req_id),
            "localsend.send-studio.request" => self.handle_localsend_send_studio(payload, req_id),
            "ffmpeg.status.request" => { self.spawn_ffmpeg_status_probe(req_id); Ok(()) }
            "ffmpeg.open-tools-dir.request" => { let d = preferred_tools_dir(); fs::create_dir_all(&d).map_err(|e| format!("创建 Tools 目录失败：{e}"))?; open_explorer_path(&d.to_string_lossy()) }
            "ffmpeg.pick-exe.request" => {
                let ui = self.ui();
                std::thread::spawn(move || {
                    let path = rfd::FileDialog::new().add_filter("FFmpeg 可执行文件", &["exe"]).pick_file().map(|p| p.to_string_lossy().into_owned());
                    ui.send(UiCommand::PickedFfmpegPath { request_id: req_id, path });
                });
                Ok(())
            }
            "ffmpeg.clear-custom.request" => {
                self.settings.custom_ffmpeg_path = None;
                set_custom_ffmpeg_override(None);
                save_settings_to(&settings_file_path(), &self.settings)?;
                self.post_json("settings.value", &self.settings, req_id.as_deref());
                self.spawn_ffmpeg_status_probe(req_id);
                Ok(())
            }
            "media.png-action.request" => {
                let data_url = p_str(payload, "dataUrl").ok_or_else(|| "缺少图片数据。".to_string())?.to_string();
                let (mode, stem, export_dir, ui) = (p_str(payload, "mode").unwrap_or("copy").to_string(), p_str(payload, "stem").unwrap_or("wallpull-capture").to_string(), PathBuf::from(&self.settings.export_directory), self.ui());
                std::thread::spawn(move || match decode_base64_png_data_url(&data_url).and_then(|b| apply_png_action_mode(&b, &mode, &stem, &export_dir, None)) {
                    Ok(v) if v.get("cancelled").and_then(|c| c.as_bool()) != Some(true) => ui.post("wallpapers.action.result", v, req_id),
                    Ok(_) => {}
                    Err(m) => ui.error(m, req_id),
                });
                Ok(())
            }
            "media.crop-action.request" => self.handle_media_crop_action(payload, req_id),
            _ => Ok(()),
        }
    }

    fn handle_localsend_send(&self, payload: Option<&Value>, req_id: Option<String>) -> Result<(), String> {
        let ids = read_ids(payload);
        if ids.is_empty() { return Err("请先选择要发送到平板的壁纸。".to_string()); }
        let (asset_idx, target_mode) = (p_usize(payload, "assetIndex"), p_str(payload, "targetMode").unwrap_or("vault").to_string());
        let Some(peer) = self.localsend.find_peer(p_str(payload, "peerFingerprint")) else {
            self.localsend.refresh_discovery();
            return Err("未在局域网发现已打开的 WallPull iPad 设备，请确认设备处于同一 Wi-Fi 后重试。".to_string());
        };
        let raw_items = resolve_target_items(&ids, &self.wallpapers);
        let raw_count = raw_items.len();
        let mut items: Vec<WallpaperItem> = raw_items.into_iter().filter(|w| {
            (target_mode != "clipboard" || w.item_type == "image")
                && Path::new(&resolve_wallpaper_asset_path(w, (raw_count == 1).then_some(asset_idx).flatten())).is_file()
        }).collect();
        if items.is_empty() {
            return Err(if target_mode == "clipboard" { "所选壁纸不是可推入剪贴板的静态图片或文件不存在。" } else { "未找到对应的有效壁纸文件。" }.to_string());
        }
        items.sort_by_key(|w| (u8::from(w.item_type == "video"), w.file_size));
        let est_bytes: u64 = items.iter().map(|w| w.file_size.max(0) as u64).sum();
        let (ls, ui) = (self.localsend.clone(), self.ui());
        let retry = json!({ "peerFingerprint": peer.fingerprint, "peerAlias": peer.alias, "ids": ids, "assetIndex": asset_idx, "targetMode": target_mode, "isStudio": false });

        std::thread::spawn(move || {
            let total = items.len();
            let mut out = Vec::new();
            for (idx, w) in items.iter().enumerate() {
                crate::pkg::ensure_wallpaper_materialized(w);
                let raw_p = PathBuf::from(resolve_wallpaper_asset_path(w, (raw_count == 1).then_some(asset_idx).flatten()));
                if !raw_p.is_file() { continue; }
                let (p, file_name, mime_type) = if w.item_type == "video" {
                    ui.post("localsend.progress", json!(SendProgressInfo { title: w.title.clone(), stage: "preparing".into(), current: idx + 1, total, bytes_sent: 0, total_bytes: est_bytes, bytes_per_second: 0 }), None);
                    let conv = match ensure_ios_compatible_mp4(&w.id, &raw_p, None) {
                        Ok(p) => p,
                        Err(e) => { ui.post("localsend.progress", Value::Null, None); ui.error(e, req_id); return; }
                    };
                    let name = conv.file_name().and_then(|n| n.to_str()).map(String::from).unwrap_or_else(|| format!("{}.mp4", get_safe_file_name(&w.title, &w.workshop_id)));
                    let mime = mime_for_path(&conv, &w.item_type);
                    (conv, name, mime)
                } else {
                    let name = raw_p.file_name().and_then(|n| n.to_str()).map(String::from).unwrap_or_else(|| format!("{}.png", get_safe_file_name(&w.title, &w.workshop_id)));
                    let mime = mime_for_path(&raw_p, &w.item_type);
                    (raw_p, name, mime)
                };
                out.push(OutgoingTransferFile {
                    id: format!("wp-{}", w.id), file_name, mime_type, source: TransferSource::File(p),
                    wallpull_target: target_mode.clone(), wallpull_kind: "wallpaper".into(), wallpull_title: w.title.clone(),
                    wallpull_resolution: w.resolution.clone(), wallpull_item_id: Some(w.id.clone()),
                    wallpull_has_scene_layers: w.item_type == "image" && !w.workshop_directory.is_empty() && has_inspectable_2d_scene(&w.workshop_directory),
                    wallpull_content_rating: (!w.workshop_directory.is_empty()).then(|| inspect_workshop_extra(&w.workshop_directory).content_rating),
                });
            }
            let res = if out.is_empty() {
                Err(SendTransferError::Message("所选壁纸不是可推入剪贴板的静态图片或文件不存在。".to_string()))
            } else {
                ls.send_files_to_peer_with_progress(&peer, &out, |p| ui.post("localsend.progress", json!(p), None))
            };
            dispatch_localsend_result(&ui, res, retry, req_id);
        });
        Ok(())
    }

    fn handle_localsend_send_studio(&self, payload: Option<&Value>, req_id: Option<String>) -> Result<(), String> {
        let Some((cur_id, session)) = &self.studio_session else { return Err("透视拆解台尚未打开任何壁纸。".to_string()); };
        let wallpaper = self.find_wallpaper(Some(cur_id))?;
        let (vis, trim, include_bg, target_mode) = (read_layer_index_set(payload), p_bool(payload, "trimBounds", true), p_bool(payload, "includeBackground", false), p_str(payload, "targetMode").unwrap_or("vault").to_string());
        let Some(peer) = self.localsend.find_peer(p_str(payload, "peerFingerprint")) else {
            self.localsend.refresh_discovery();
            return Err("未在局域网发现已打开的 WallPull iPad 设备。".to_string());
        };
        let (sess, ls, ui) = (session.clone(), self.localsend.clone(), self.ui());
        let retry = json!({
            "peerFingerprint": peer.fingerprint, "peerAlias": peer.alias, "isStudio": true,
            "visibleLayerIndices": vis.iter().copied().collect::<Vec<_>>(), "trimBounds": trim,
            "includeBackground": include_bg, "targetMode": target_mode,
        });
        std::thread::spawn(move || {
            let res = (|| -> Result<String, SendTransferError> {
                let (bytes, r) = sess.render_subset_to_png_bytes(&vis, 0, !include_bg, !include_bg && trim).map_err(SendTransferError::Message)?;
                if !r.has_pixels { return Err(SendTransferError::Message("当前勾选图层画面为空，请至少保留一个可见图层。".to_string())); }
                let safe = get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id);
                let suffix = if include_bg { "自定义合成" } else { "透明立绘" };
                let out = vec![OutgoingTransferFile {
                    id: format!("studio-{}", wallpaper.id), file_name: format!("{safe} - {suffix}.png"), mime_type: "image/png".into(),
                    source: TransferSource::Memory(Arc::new(bytes)), wallpull_target: target_mode,
                    wallpull_kind: if include_bg { "wallpaper" } else { "cutout" }.into(),
                    wallpull_title: format!("{} · {suffix}", wallpaper.title),
                    wallpull_resolution: Some(format!("{} × {}", r.width, r.height)),
                    wallpull_item_id: Some(wallpaper.id.clone()), wallpull_has_scene_layers: false,
                    wallpull_content_rating: (!wallpaper.workshop_directory.is_empty()).then(|| inspect_workshop_extra(&wallpaper.workshop_directory).content_rating),
                }];
                ls.send_files_to_peer_with_progress(&peer, &out, |p| ui.post("localsend.progress", json!(p), None))
            })();
            dispatch_localsend_result(&ui, res, retry, req_id);
        });
        Ok(())
    }

    fn handle_media_crop_action(&self, payload: Option<&Value>, req_id: Option<String>) -> Result<(), String> {
        let kind = p_str(payload, "sourceKind").unwrap_or("wallpaper");
        let (mode, stem) = (p_str(payload, "mode").unwrap_or("copy").to_string(), p_str(payload, "stem").unwrap_or("wallpull-crop").to_string());
        let rect = payload.and_then(|p| p.get("rect"));
        let (rx, ry, rw, rh) = (p_f64(rect, "x", 0.0), p_f64(rect, "y", 0.0), p_f64(rect, "w", 1.0), p_f64(rect, "h", 1.0));
        enum CropSource {
            Wallpaper(Box<WallpaperItem>, Option<usize>),
            Studio(Arc<SceneStudioSession>, HashSet<usize>, bool, bool),
            DataUrl(String),
        }
        let source = match kind {
            "wallpaper" => {
                let wid = p_str(payload, "wallpaperId").ok_or_else(|| "缺少壁纸 ID，无法读取原文件。".to_string())?;
                let w = self.wallpapers.get(wid).cloned().ok_or_else(|| "未在库中找到该壁纸，请重新扫描后重试。".to_string())?;
                CropSource::Wallpaper(Box::new(w), p_usize(payload, "assetIndex"))
            }
            "studio" => {
                let (_, sess) = self.studio_session.as_ref().ok_or_else(|| "拆解台会话已关闭，请重新打开后再裁切。".to_string())?;
                let inc_bg = p_bool(payload, "includeBackground", false);
                CropSource::Studio(sess.clone(), read_layer_index_set(payload), inc_bg, !inc_bg && p_bool(payload, "trimBounds", false))
            }
            "dataUrl" => CropSource::DataUrl(p_str(payload, "dataUrl").ok_or_else(|| "缺少截帧图片数据。".to_string())?.to_string()),
            _ => return Err("不支持的裁切图片来源类型。".to_string()),
        };
        let (export_dir, ui) = (PathBuf::from(&self.settings.export_directory), self.ui());
        std::thread::spawn(move || {
            let res: Result<Value, String> = (|| {
                let (png_bytes, cw, ch) = match source {
                    CropSource::Wallpaper(w, asset_idx) => {
                        crate::pkg::ensure_wallpaper_materialized(&w);
                        let is_img = |p: &Path| p.is_file() && crate::media::detect_media_type(p) == Some("image");
                        let primary = resolve_wallpaper_asset_path(&w, asset_idx);
                        let chosen = (!primary.is_empty() && is_img(Path::new(&primary))).then(|| PathBuf::from(primary))
                            .or_else(|| w.asset_paths.as_ref()?.iter().find(|a| is_img(Path::new(a))).map(PathBuf::from))
                            .or_else(|| (!w.preview_path.is_empty() && is_img(Path::new(&w.preview_path))).then(|| PathBuf::from(&w.preview_path)))
                            .ok_or_else(|| "该壁纸暂无可直接裁切的图片原文件，请尝试从「透视拆解台」进入裁切。".to_string())?;
                        crop_image_file_normalized(&chosen, rx, ry, rw, rh)?
                    }
                    CropSource::Studio(sess, vis, inc_bg, trim) => {
                        sess.render_cropped_subset_to_png_bytes(&vis, !inc_bg, trim, (rx, ry, rw, rh))?
                    }
                    CropSource::DataUrl(url) => crop_png_bytes_normalized(&decode_base64_png_data_url(&url)?, rx, ry, rw, rh)?,
                };
                apply_png_action_mode(&png_bytes, &mode, &stem, &export_dir, Some((cw, ch)))
            })();
            match res {
                Ok(v) => ui.post(if v.get("cancelled").and_then(|c| c.as_bool()) == Some(true) { "media.crop-action.cancelled" } else { "wallpapers.action.result" }, v, req_id),
                Err(m) => ui.error(m, req_id),
            }
        });
        Ok(())
    }

    fn spawn_folder_picker(&self, req_id: Option<String>, make_cmd: impl FnOnce(Option<String>, Option<String>) -> UiCommand + Send + 'static) {
        let ui = self.ui();
        std::thread::spawn(move || ui.send(make_cmd(req_id, rfd::FileDialog::new().pick_folder().map(|p| p.to_string_lossy().into_owned()))));
    }

    fn spawn_cache_size_refresh(&self) {
        let ui = self.ui();
        std::thread::spawn(move || ui.send(UiCommand::ApplyCacheSize(calculate_cache_size_bytes())));
    }

    fn start_export_job(&mut self, ids: Vec<String>, dest: PathBuf, fmt: Option<String>, asset_index: Option<usize>, req_id: Option<String>) -> Result<(), String> {
        if self.export_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return Err("已有导出任务正在进行，请稍候。".to_string());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.export_cancel = cancel.clone();
        let next_gen = self.export_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let mut targets = resolve_target_items(&ids, &self.wallpapers);
        if targets.len() == 1 && let Some(idx) = asset_index && targets[0].asset_paths.as_ref().is_some_and(|a| a.len() > 1) {
            let chosen = resolve_wallpaper_asset_path(&targets[0], Some(idx));
            targets[0].source_path = chosen.clone();
            targets[0].asset_paths = Some(vec![chosen]);
            if idx > 0 { targets[0].title = format!("{} ({})", targets[0].title, idx + 1); }
        }
        let (ui, gen_ref, busy_ref) = (self.ui(), self.export_gen.clone(), self.export_busy.clone());
        std::thread::spawn(move || {
            let is_cur = || !cancel.load(Ordering::SeqCst) && gen_ref.load(Ordering::SeqCst) == next_gen;
            match export_wallpapers(&targets, &dest, fmt.as_deref(), Some(&cancel), |msg| if is_cur() { ui.action(msg, req_id.clone()); }) {
                Ok((cnt, out)) if is_cur() => ui.post("wallpapers.action.result", json!({ "message": format!("已导出 {cnt} 个文件到 {out}"), "exported": targets.len(), "destination": out }), req_id),
                Err(msg) if is_cur() => ui.error(msg, req_id),
                _ => {}
            }
            busy_ref.store(false, Ordering::SeqCst);
        });
        Ok(())
    }

    fn start_scan(&mut self, request_id: Option<String>, force: bool) {
        self.scan_busy.store(true, Ordering::SeqCst);
        self.streamed_scan_stamps.clear();
        let next_gen = self.scan_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.scan_cancel.store(true, Ordering::SeqCst);
        if let Ok(g) = self.watcher_cancel.lock() && let Some(wc) = g.as_ref() { wc.store(true, Ordering::SeqCst); }
        let cancel = Arc::new(AtomicBool::new(false));
        self.scan_cancel = cancel.clone();
        self.post_json("wallpapers.scan.status", json!({
            "message": if force { "正在重新扫描本机创意工坊与原媒体…" } else { "正在解析创意工坊中的原图与原视频…" }
        }), request_id.as_deref());

        let (custom_roots, parse_scenes, use_hw, export_dir, ui, gen_ref) = (
            resolve_configured_workshop_roots(self.settings.workshop_root.as_deref()),
            self.settings.parse_scenes, self.active_hw_accel == "gpu",
            self.settings.export_directory.clone(), self.ui(), self.scan_gen.clone(),
        );
        std::thread::spawn(move || {
            let detected = locate_workshop_roots(None);
            let roots = append_managed_roots(if custom_roots.is_empty() { detected.clone() } else { custom_roots });
            // Compute archived vault IDs & poster cache state ONCE per scan instead of per 4-item batch.
            let archived_ids = collect_archived_workshop_ids(roots.first().map(String::as_str), &export_dir);
            let poster_dir_nonempty = fs::read_dir(cache_root().join("scene-live-posters")).map(|mut rd| rd.next().is_some()).unwrap_or(false);
            let batched = Arc::new(Mutex::new(HashMap::<String, ItemPrecomputedMeta>::new()));
            let batched_ref = batched.clone();
            let is_live = || !cancel.load(Ordering::SeqCst) && gen_ref.load(Ordering::SeqCst) == next_gen;

            let res = scan_wallpapers_with_progress(
                &roots, parse_scenes, force, true, use_hw, None, Some(&cancel),
                |info| if is_live() {
                    ui.post("wallpapers.scan.status", json!({ "message": info.message, "phase": info.phase, "current": info.current, "total": info.total }), request_id.clone());
                },
                |batch| if is_live() && !batch.is_empty() {
                    let metas = compute_items_meta_with_cache(batch, &archived_ids, poster_dir_nonempty);
                    if let Ok(mut g) = batched_ref.lock() { g.extend(metas.clone()); }
                    ui.send(UiCommand::ScanBatch { request_id: request_id.clone(), scan_gen: next_gen, items: batch.to_vec(), metas });
                },
            );
            if is_live() {
                let mut metas = batched.lock().map(|g| g.clone()).unwrap_or_default();
                let missing: Vec<WallpaperItem> = res.items.iter()
                    .filter(|w| !w.workshop_directory.trim().is_empty() && !metas.contains_key(&canonical_path_key(&w.workshop_directory)))
                    .cloned().collect();
                if !missing.is_empty() { metas.extend(compute_items_meta_with_cache(&missing, &archived_ids, poster_dir_nonempty)); }
                ui.send(UiCommand::ScanCompleted { request_id, scan_gen: next_gen, items: res.items, metas, report: res.report, detected_roots: detected });
            }
        });
    }

    fn start_studio_open(&mut self, id: Option<String>, request_id: Option<String>) -> Result<(), String> {
        let w = self.find_wallpaper(id.as_deref())?;
        let scene_pkg = Path::new(&w.workshop_directory).join("scene.pkg");
        if !scene_pkg.is_file() { return Err("该壁纸不是可拆解的 2D scene.pkg 壁纸包。".to_string()); }
        self.cleanup_studio_session(None);
        let studio_gen = self.studio_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let (gen_ref, ui, mem_slot, base_slot) = (self.studio_gen.clone(), self.ui(), self.studio_preview_bytes.clone(), self.studio_baseline_bytes.clone());

        std::thread::spawn(move || {
            if gen_ref.load(Ordering::SeqCst) != studio_gen { return; }
            let Some(session) = open_studio_session(&scene_pkg) else {
                if gen_ref.load(Ordering::SeqCst) == studio_gen { ui.error("未能从该壁纸包解析出可编辑的 2D 图层。", request_id); }
                return;
            };
            let default_set: HashSet<usize> = session.manifest.layers.iter().filter(|l| l.default_visible).map(|l| l.index).collect();
            match session.render_subset_to_png_bytes(&default_set, 1440, true, false) {
                Ok((png_bytes, r)) if gen_ref.load(Ordering::SeqCst) == studio_gen => {
                    let shared = Arc::new(png_bytes);
                    for slot in [&base_slot, &mem_slot] {
                        if let Ok(mut g) = slot.lock() && gen_ref.load(Ordering::SeqCst) == studio_gen { *g = Some((studio_gen, shared.clone())); }
                    }
                    if gen_ref.load(Ordering::SeqCst) == studio_gen {
                        ui.send(UiCommand::StudioOpened {
                            request_id, studio_gen, wallpaper_id: w.id, title: w.title, session: Arc::new(session),
                            preview_url: format!("https://studio-mem.wallpapervault/preview-{studio_gen}.png"),
                            baseline_url: format!("https://studio-mem.wallpapervault/baseline-{studio_gen}.png"),
                            width: r.width, height: r.height, has_pixels: r.has_pixels,
                        });
                    }
                }
                Err(e) if gen_ref.load(Ordering::SeqCst) == studio_gen => ui.error(e, request_id),
                _ => {}
            }
        });
        Ok(())
    }

    fn start_studio_preview(&mut self, payload: Option<&Value>, request_id: Option<String>) {
        let Some((cur_id, session)) = &self.studio_session else {
            self.post_json("error", json!({ "message": "透视拆解台尚未打开或已关闭。" }), request_id.as_deref());
            return;
        };
        if let Some(req_wp) = p_str(payload, "id").filter(|s| !s.is_empty() && *s != cur_id) {
            self.post_json("wallpapers.scene-studio.preview", json!({ "wallpaperId": req_wp, "stale": true, "hasPixels": false }), request_id.as_deref());
            return;
        }
        let (vis, studio_gen, sess, wp_id, ui, mem_slot, gen_ref) = (
            read_layer_index_set(payload), self.studio_gen.fetch_add(1, Ordering::SeqCst) + 1,
            session.clone(), cur_id.clone(), self.ui(), self.studio_preview_bytes.clone(), self.studio_gen.clone(),
        );
        std::thread::spawn(move || {
            if gen_ref.load(Ordering::SeqCst) != studio_gen { return; }
            match sess.render_subset_to_png_bytes(&vis, 1440, true, false) {
                Ok((png_bytes, r)) if gen_ref.load(Ordering::SeqCst) == studio_gen => {
                    if let Ok(mut g) = mem_slot.lock() {
                        if gen_ref.load(Ordering::SeqCst) != studio_gen { return; }
                        *g = Some((studio_gen, Arc::new(png_bytes)));
                    }
                    ui.send(UiCommand::StudioPreviewReady {
                        request_id, studio_gen, wallpaper_id: wp_id,
                        preview_url: format!("https://studio-mem.wallpapervault/preview-{studio_gen}.png"),
                        width: r.width, height: r.height, has_pixels: r.has_pixels,
                    });
                }
                Err(msg) if gen_ref.load(Ordering::SeqCst) == studio_gen => {
                    ui.post("wallpapers.scene-studio.preview", json!({ "wallpaperId": wp_id, "error": msg }), request_id);
                }
                _ => {}
            }
        });
    }

    fn handle_studio_export(&self, payload: Option<&Value>, request_id: Option<String>) -> Result<(), String> {
        let Some((cur_id, session)) = &self.studio_session else { return Err("透视拆解台尚未打开任何壁纸。".to_string()); };
        let wallpaper = self.find_wallpaper(Some(cur_id))?;
        let (vis, mode, group_key, trim, inc_bg, sess, export_dir, ui) = (
            read_layer_index_set(payload), p_str(payload, "mode").unwrap_or("composite").to_string(),
            p_str(payload, "groupKey").map(String::from), p_bool(payload, "trimBounds", true),
            p_bool(payload, "includeBackground", false), session.clone(), self.settings.export_directory.clone(), self.ui(),
        );
        std::thread::spawn(move || {
            let result = execute_studio_export_task(&sess, &wallpaper, &vis, &mode, group_key.as_deref(), trim, inc_bg, &export_dir);
            ui.send(UiCommand::StudioExportCompleted { request_id, result });
        });
        Ok(())
    }

    pub fn close_studio_internal(&mut self) { self.cleanup_studio_session(None); }

    fn cleanup_studio_session_keep_mem(&mut self) {
        self.studio_session = None;
        let dir = cache_root().join("layer-studio");
        std::thread::spawn(move || cleanup_studio_cache_dir(&dir, None));
    }

    fn cleanup_studio_session(&mut self, keep_path: Option<&Path>) {
        self.studio_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut g) = self.studio_preview_bytes.lock() { *g = None; }
        if let Ok(mut g) = self.studio_baseline_bytes.lock() { *g = None; }
        self.studio_session = None;
        let dir = cache_root().join("layer-studio");
        let keep = keep_path.map(Path::to_path_buf);
        std::thread::spawn(move || cleanup_studio_cache_dir(&dir, keep.as_deref()));
    }

    fn find_wallpaper(&self, id: Option<&str>) -> Result<WallpaperItem, String> {
        id.and_then(|k| self.wallpapers.get(k)).cloned().ok_or_else(|| "没有找到对应的壁纸项目。".to_string())
    }

    fn all_allowed_workshop_roots(&self, include_imported: bool) -> Vec<String> {
        let mut roots = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
        for r in &self.detected_roots {
            if !roots.iter().any(|e| e.eq_ignore_ascii_case(r)) { roots.push(r.clone()); }
        }
        if include_imported { append_managed_roots(roots) } else { roots }
    }

    fn spawn_ffmpeg_status_probe(&self, request_id: Option<String>) {
        let (ui, custom) = (self.ui(), self.settings.custom_ffmpeg_path.clone());
        std::thread::spawn(move || {
            let st = detect_ffmpeg_status(custom.as_deref());
            ui.post("ffmpeg.status", serde_json::to_value(st).unwrap_or_default(), request_id);
        });
    }

    fn get_or_compute_meta(&mut self, item: &WallpaperItem) -> ItemPrecomputedMeta {
        let key = canonical_path_key(&item.workshop_directory);
        if let Some(meta) = self.precomputed_meta.get(&key) { return meta.clone(); }
        let meta = ItemPrecomputedMeta {
            has_scene_layers: item.item_type == "image" && has_inspectable_2d_scene(&item.workshop_directory),
            can_run_original: crate::live_scene::is_runnable_scene_project(item),
            is_archived_offline: is_archived_offline(item, &self.settings.export_directory),
            live_poster_path: (item.original_type.eq_ignore_ascii_case("scene") && item.item_type == "image")
                .then(|| crate::live_scene::existing_scene_live_poster(&item.workshop_id, Path::new(&item.workshop_directory)))
                .flatten(),
            extra: inspect_workshop_extra(&item.workshop_directory),
        };
        self.precomputed_meta.insert(key, meta.clone());
        meta
    }

    fn get_cached_extra(&mut self, item: &WallpaperItem) -> WorkshopExtraMetadata {
        self.get_or_compute_meta(item).extra
    }

    fn build_payload_item(&mut self, item: &WallpaperItem, trust_exists: bool) -> Option<WallpaperPayloadItem> {
        let media_url = self.try_build_media_url(&item.source_path, trust_exists)?;
        let meta = self.get_or_compute_meta(item);
        let preview_url = if let Some(poster) = meta.live_poster_path.as_deref() {
            self.try_build_media_url(poster, false)
        } else if item.has_preview {
            self.try_build_media_url(&item.preview_path, trust_exists)
        } else { None };
        let preview_video_url = item.preview_video_path.as_deref().and_then(|p| self.try_build_media_url(p, trust_exists));
        let asset_urls: Vec<String> = item.asset_paths.as_deref().unwrap_or(std::slice::from_ref(&item.source_path))
            .iter().filter_map(|p| self.try_build_media_url(p, trust_exists)).collect();

        let mut audio_tracks = Vec::new();
        for p in item.audio_paths.iter().flatten() {
            let path = Path::new(p);
            if let Some(url) = self.try_build_media_url(p, trust_exists) {
                let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
                let is_video = matches!(ext.as_str(), "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v")
                    || (!matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "opus") && crate::media::detect_media_type(path) == Some("video"));
                audio_tracks.push(AudioTrackPayload {
                    name: if is_video { format!("{} (视频原声)", item.title) } else { clean_track_title(p) },
                    url, size: fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0),
                });
            }
        }
        Some(WallpaperPayloadItem {
            id: item.id.clone(), workshop_id: item.workshop_id.clone(), title: item.title.clone(),
            item_type: item.item_type.clone(), original_type: item.original_type.clone(),
            has_preview: preview_url.is_some(), preview_url, preview_video_url, media_url,
            asset_count: asset_urls.len().max(1), asset_urls, resolution: item.resolution.clone(),
            duration: item.duration.clone(), file_size: item.file_size,
            folder_size: if item.folder_size > 0 { item.folder_size } else { item.file_size },
            has_audio: !audio_tracks.is_empty(), audio_tracks,
            has_scene_layers: item.item_type == "image" && meta.has_scene_layers,
            can_run_original: item.original_type.eq_ignore_ascii_case("scene") && item.item_type != "video" && meta.can_run_original,
            content_rating: meta.extra.content_rating, tags: meta.extra.tags,
            customizable_count: meta.extra.properties.len(), is_archived_offline: meta.is_archived_offline,
            is_slimmable_mp4: item.item_type == "video" && !item.original_type.eq_ignore_ascii_case("scene") && item.source_path.to_ascii_lowercase().ends_with(".mp4"),
            color_bucket: item.color_bucket.clone(),
            subscribed_at: item.subscribed_at,
        })
    }

    fn map_initial_media_roots(&mut self) {
        let mut roots = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
        if roots.is_empty() { roots = self.detected_roots.clone(); }
        for (idx, dir) in roots.iter().enumerate() { self.map_media_root(&format!("workshop-{idx}.wallpapervault"), dir); }
        let imported = imported_wallpapers_root();
        let _ = fs::create_dir_all(&imported);
        self.map_media_root("imported-vault.wallpapervault", &clean_path_str(&imported));
        let cache = cache_root();
        for (sub, host) in [
            ("scenes", "scenes.wallpapervault"), ("video-previews", "video-previews.wallpapervault"),
            ("video-clips", "video-clips.wallpapervault"), ("layer-studio", "layer-studio.wallpapervault"),
            ("scene-live-posters", "scene-posters.wallpapervault"), ("upscaled", "upscaled.wallpapervault"),
        ] {
            let dir = cache.join(sub);
            let _ = fs::create_dir_all(&dir);
            self.map_media_root(host, &dir.to_string_lossy());
        }
    }

    fn map_media_root(&mut self, host: &str, directory: &str) {
        let norm = clean_path_str(Path::new(directory)).trim_end_matches(['\\', '/']).to_string();
        if norm.is_empty() || self.mapped_hosts.get(host).is_some_and(|e| e.eq_ignore_ascii_case(&norm)) { return; }
        if let Some(wv) = &self.webview && let Ok(wv3) = wv.cast::<ICoreWebView2_3>()
            && unsafe { wv3.SetVirtualHostNameToFolderMapping(&HSTRING::from(host), &HSTRING::from(&norm), COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW) }.is_ok()
        {
            self.mapped_hosts.insert(host.to_string(), norm);
        }
    }

    pub fn focus_webview(&self) {
        if let Some(ctrl) = &self.controller { unsafe { let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC); } }
    }

    fn clear_dynamic_media_hosts(&mut self) {
        let dyn_hosts: Vec<String> = self.mapped_hosts.keys().filter(|h| h.starts_with("media-")).cloned().collect();
        if let Some(wv) = &self.webview && let Ok(wv3) = wv.cast::<ICoreWebView2_3>() {
            for host in &dyn_hosts { unsafe { let _ = wv3.ClearVirtualHostNameToFolderMapping(&HSTRING::from(host.as_str())); } }
        }
        for host in dyn_hosts { self.mapped_hosts.remove(&host); }
    }

    fn register_scene_pkg_items(&self, items: &[WallpaperItem], replace: bool) {
        let Ok(mut map) = self.scene_pkg_map.write() else { return };
        if replace { map.clear(); }
        for item in items.iter().filter(|i| !i.workshop_directory.trim().is_empty()) {
            let safe_id: String = item.workshop_id.chars().filter(|c| c.is_ascii_digit()).collect();
            let pkg = Path::new(&item.workshop_directory).join("scene.pkg");
            if !safe_id.is_empty() && pkg.is_file() { map.insert(safe_id, pkg); }
        }
    }

    fn validate_custom_cache_dir(&self, next_dir: Option<&str>) -> Result<Option<String>, String> {
        let def_norm = clean_path_str(&default_cache_root()).trim_end_matches(['\\', '/']).to_string();
        let Some(raw) = next_dir.map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None); };
        let mut pb = PathBuf::from(raw);
        if pb.parent().is_none() { pb = pb.join("WallPullCache"); }
        let cleaned = clean_path_str(&pb).trim_end_matches(['\\', '/']).to_string();
        let ck = canonical_path_key(&cleaned);
        for wr in self.all_allowed_workshop_roots(false) {
            let wk = canonical_path_key(&wr);
            if !wk.is_empty() && (ck == wk || ck.starts_with(&format!("{wk}\\")) || wk.starts_with(&format!("{ck}\\"))) {
                return Err("缓存目录不能设在 Wallpaper Engine 创意工坊目录内，请选择单独的文件夹。".to_string());
            }
        }
        Ok((!cleaned.eq_ignore_ascii_case(&def_norm)).then_some(cleaned))
    }

    fn apply_cache_directory_change(&mut self, next_dir: Option<String>, request_id: Option<String>) -> Result<(), String> {
        let def_root = default_cache_root();
        let def_norm = clean_path_str(&def_root).trim_end_matches(['\\', '/']).to_string();
        let normalized_custom = self.validate_custom_cache_dir(next_dir.as_deref())?;
        let old_root = cache_root();
        let new_root = normalized_custom.as_deref().map(PathBuf::from).unwrap_or_else(|| def_root.clone());
        let (old_norm, new_norm) = (clean_path_str(&old_root).trim_end_matches(['\\', '/']).to_string(), clean_path_str(&new_root).trim_end_matches(['\\', '/']).to_string());
        if old_norm.eq_ignore_ascii_case(&new_norm) {
            self.post_json("wallpapers.action.result", json!({ "message": "当前已使用该缓存目录" }), request_id.as_deref());
            return Ok(());
        }
        fs::create_dir_all(&new_root).map_err(|e| format!("无法写入所选缓存目录（{new_norm}）：{e}"))?;
        let mut next_settings = self.settings.clone();
        next_settings.custom_cache_directory = normalized_custom.clone();
        save_settings_to(&settings_file_path(), &next_settings)?;
        self.live_scenes.clear();
        self.close_studio_internal();
        self.localsend.clear_runtime_caches();
        self.scan_cancel.store(true, Ordering::SeqCst);
        self.scan_busy.store(false, Ordering::SeqCst);
        self.precomputed_meta.clear();
        self.settings = next_settings;
        set_custom_cache_override(self.settings.custom_cache_directory.as_deref());
        self.clear_dynamic_media_hosts();
        self.map_initial_media_roots();
        let ui = self.ui();
        std::thread::spawn(move || { let _ = clear_media_cache_at(&old_root); ui.send(UiCommand::ApplyCacheSize(calculate_cache_size_bytes())); });
        self.post_json("settings.value", &self.settings, request_id.as_deref());
        self.post_json("app.state", json!({ "native": true, "settings": self.settings, "defaultCacheDirectory": def_norm }), request_id.as_deref());
        let msg = match &normalized_custom {
            Some(c) => format!("缓存目录已切换至 {c}，旧缓存已自动清理，正在重新索引…"),
            None => "已恢复默认缓存目录，旧目录缓存已自动清理，正在重新索引…".to_string(),
        };
        self.post_json("wallpapers.action.result", json!({ "message": msg }), request_id.as_deref());
        self.start_scan(request_id, false);
        Ok(())
    }

    fn try_build_media_url(&mut self, path_str: &str, trust_exists: bool) -> Option<String> {
        let clean_input = strip_verbatim_prefix(path_str);
        if clean_input.is_empty() { return None; }
        let path = Path::new(&clean_input);
        let full_str = clean_path_str(path);
        if trust_exists {
            for (host, root) in &self.mapped_hosts {
                if let Some(rel) = strip_root_case_insensitive(&full_str, root) {
                    return Some(format!("https://{host}/{}", encode_url_path(rel)));
                }
            }
        }
        if !path.is_file() {
            return self.mapped_hosts.get("scenes.wallpapervault")
                .and_then(|r| strip_root_case_insensitive(&full_str, r))
                .map(|rel| format!("https://scenes.wallpapervault/{}", encode_url_path(rel)));
        }
        for (host, root) in &self.mapped_hosts {
            if let Some(rel) = strip_root_case_insensitive(&full_str, root) {
                return Some(format!("https://{host}/{}", encode_url_path(rel)));
            }
        }
        let dir_str = clean_path_str(Path::new(&full_str).parent()?).trim_end_matches(['\\', '/']).to_string();
        let host = format!("media-{}.wallpapervault", &hex::encode(Sha256::digest(dir_str.to_lowercase().as_bytes()))[..16]);
        self.map_media_root(&host, &dir_str);
        Some(format!("https://{host}/{}", urlencoding::encode(&Path::new(&full_str).file_name()?.to_string_lossy())))
    }

    fn sync_watcher_roots(&self) {
        let cfg = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
        let target = append_managed_roots(if cfg.is_empty() { self.detected_roots.clone() } else { cfg });
        if let Ok(mut g) = self.watcher_roots.lock() { *g = target; }
        if let Ok(mut g) = self.watcher_export_dir.lock() { *g = self.settings.export_directory.clone(); }
    }

    fn update_localsend_catalog(&self) {
        if self.self_test { return; }
        let list: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
        if let Ok(mut g) = self.localsend_catalog_queue.0.lock() {
            *g = Some(list);
            self.localsend_catalog_queue.1.notify_one();
        }
    }
}

fn spawn_bg_scene_extract(job: impl FnOnce() + Send + 'static) {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    let pool = POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .thread_name(|i| format!("wallpull-pkg-io-{i}"))
            .build()
            .ok()
    });
    match pool { Some(p) => p.spawn(job), None => { let _ = std::thread::spawn(job); } }
}

fn handle_scene_virtual_host_request(rest: &str, scene_pkgs: &Arc<RwLock<HashMap<String, PathBuf>>>, args: &ICoreWebView2WebResourceRequestedEventArgs, ui: &UiSender) {
    let mut parts = Vec::new();
    for seg in rest.split(['?', '#']).next().unwrap_or("").split('/').filter(|s| !s.is_empty()) {
        let Ok(dec) = urlencoding::decode(seg) else { return };
        if dec.is_empty() || dec == "." || dec == ".." || dec.contains(['\\', '/', ':']) { return; }
        parts.push(dec.into_owned());
    }
    if parts.len() < 2 { return; }
    let target = parts.iter().fold(cache_root().join("scenes"), |acc, p| acc.join(p));
    if target.is_file() { return; }
    let ws_id = parts[0].clone();
    let Some(pkg) = scene_pkgs.read().ok().and_then(|m| m.get(&ws_id).cloned()) else { return };
    if let Ok(deferral) = unsafe { args.GetDeferral() } {
        let def_id = NEXT_WEB_DEFERRAL_ID.fetch_add(1, Ordering::Relaxed);
        PENDING_WEB_DEFERRALS.with(|m| { m.borrow_mut().insert(def_id, deferral); });
        let ui_inner = ui.clone();
        spawn_bg_scene_extract(move || {
            let _ = crate::pkg::ensure_scene_dir_materialized(&ws_id, &pkg);
            ui_inner.send(UiCommand::CompleteWebResourceDeferral(def_id));
        });
    } else {
        // Never unpack scene.pkg inline on the UI thread; the webview retries once cached.
        spawn_bg_scene_extract(move || { let _ = crate::pkg::ensure_scene_dir_materialized(&ws_id, &pkg); });
    }
}

/// Syncs Win32 window class background brush to light/dark theme so startup never flashes black.
fn set_window_class_background(hwnd: HWND, is_dark: bool) {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, InvalidateRect};
    use windows::Win32::UI::WindowsAndMessaging::{GCLP_HBRBACKGROUND, SetClassLongPtrW};
    static BRUSHES: std::sync::OnceLock<(isize, isize)> = std::sync::OnceLock::new();
    let (light, dark) = *BRUSHES.get_or_init(|| unsafe {
        (CreateSolidBrush(COLORREF(0x00FF_FFFF)).0 as isize, CreateSolidBrush(COLORREF(0x0014_1111)).0 as isize)
    });
    unsafe {
        SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, if is_dark { dark } else { light });
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WallpaperSyncStamp {
    file_size: i64, folder_size: i64, title: String, preview_path: String, source_path: String,
    preview_video_path: Option<String>, color_bucket: Option<String>, resolution: Option<String>,
    duration: Option<String>, has_preview: bool,
}

fn wallpaper_sync_stamp(item: &WallpaperItem) -> WallpaperSyncStamp {
    WallpaperSyncStamp {
        file_size: item.file_size, folder_size: item.folder_size, title: item.title.clone(),
        preview_path: item.preview_path.clone(), source_path: item.source_path.clone(),
        preview_video_path: item.preview_video_path.clone(), color_bucket: item.color_bucket.clone(),
        resolution: item.resolution.clone(), duration: item.duration.clone(), has_preview: item.has_preview,
    }
}

fn dispatch_localsend_result(ui: &UiSender, res: Result<String, SendTransferError>, retry: Value, req_id: Option<String>) {
    ui.post("localsend.progress", Value::Null, None);
    match res {
        Ok(msg) => ui.action(msg, req_id),
        Err(SendTransferError::PairingRequired) => ui.post("localsend.pairing.required", retry, req_id),
        Err(SendTransferError::Message(msg)) => ui.error(msg, req_id),
    }
}

fn apply_png_action_mode(png_bytes: &[u8], mode: &str, stem: &str, export_dir: &Path, crop_dims: Option<(u32, u32)>) -> Result<Value, String> {
    let fallback = if crop_dims.is_some() { "crop.png" } else { "capture.png" };
    match mode {
        "copy" => {
            copy_png_bytes_to_clipboard(png_bytes, stem)?;
            let msg = match crop_dims {
                Some((w, h)) => format!("已将原分辨率裁切 PNG（{w} × {h}）复制到剪贴板，可直接 Ctrl+V 粘贴发送"),
                None => "已将高清 PNG 复制到剪贴板，可直接 Ctrl+V 粘贴发送".to_string(),
            };
            Ok(json!({ "message": msg }))
        }
        "save" => {
            let dest = save_png_bytes_to_dir(png_bytes, export_dir, stem)?;
            let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or(fallback);
            let msg = match crop_dims {
                Some((w, h)) => format!("已保存原分辨率裁切 PNG（{w} × {h}）：{name}"),
                None => format!("已保存 PNG 到导出目录：{name}"),
            };
            Ok(json!({ "message": msg, "destination": clean_path_str(&dest) }))
        }
        "save-as" => {
            let _ = fs::create_dir_all(export_dir);
            let Some(dest) = rfd::FileDialog::new().add_filter("PNG 图像", &["png"]).set_directory(export_dir).set_file_name(format!("{}.png", sanitize_png_stem(stem))).save_file() else {
                return Ok(json!({ "cancelled": true }));
            };
            fs::write(&dest, png_bytes).map_err(|e| format!("保存 PNG 失败：{e}"))?;
            let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or(fallback);
            let msg = match crop_dims {
                Some((w, h)) => format!("已保存原分辨率裁切 PNG（{w} × {h}）：{name}"),
                None => format!("已保存 PNG：{name}"),
            };
            Ok(json!({ "message": msg, "destination": clean_path_str(&dest) }))
        }
        _ => Err("不支持的 PNG 操作模式。".to_string()),
    }
}

fn is_safe_local_open_path(raw: &str) -> bool {
    !raw.is_empty() && !raw.starts_with(r"\\") && !raw.starts_with("//") && (Path::new(raw).is_dir() || Path::new(raw).is_file())
}

fn default_group_indices(session: &SceneStudioSession, group: &crate::models::SceneLayerGroup) -> HashSet<usize> {
    let defs: HashSet<usize> = session.manifest.layers.iter().filter(|l| l.default_visible).map(|l| l.index).collect();
    let f: HashSet<usize> = group.layer_indices.iter().copied().filter(|i| defs.contains(i)).collect();
    if f.is_empty() { group.layer_indices.iter().copied().collect() } else { f }
}

#[allow(clippy::too_many_arguments)]
fn execute_studio_export_task(
    session: &SceneStudioSession,
    wallpaper: &WallpaperItem,
    visible_set: &HashSet<usize>,
    mode: &str,
    group_key: Option<&str>,
    trim_bounds: bool,
    include_bg: bool,
    export_directory: &str,
) -> Result<String, String> {
    let studio_folder = Path::new(export_directory).join("立绘拆解");
    let safe_title = get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id);
    let resolve_grp = |g: &crate::models::SceneLayerGroup| {
        let vis: HashSet<usize> = g.layer_indices.iter().copied().filter(|i| visible_set.contains(i)).collect();
        if vis.is_empty() { default_group_indices(session, g) } else { vis }
    };
    match mode {
        "all-characters" => {
            fs::create_dir_all(&studio_folder).map_err(|e| e.to_string())?;
            let targets: Vec<_> = session.manifest.groups.iter().filter(|g| matches!(g.role.as_str(), "character" | "subject")).collect();
            if targets.is_empty() { return Err("当前壁纸未识别到独立的人物/主体分组，可直接自定义勾选图层后导出。".to_string()); }
            let mut count = 0usize;
            for g in targets {
                let dest = get_unique_destination_path(&studio_folder, &format!("{safe_title} - {}.png", get_safe_file_name(&g.title, &g.key)));
                if session.render_subset_to_png(&dest, &resolve_grp(g), 0, true, trim_bounds)?.has_pixels { count += 1; } else { let _ = fs::remove_file(&dest); }
            }
            Ok(format!("已批量导出 {count} 张 4K 透明角色立绘到「立绘拆解」文件夹"))
        }
        "group" => {
            let gk = group_key.ok_or_else(|| "找不到对应的图层分组。".to_string())?;
            let g = session.manifest.groups.iter().find(|g| g.key == gk).ok_or_else(|| "找不到对应的图层分组。".to_string())?;
            fs::create_dir_all(&studio_folder).map_err(|e| e.to_string())?;
            let dest = get_unique_destination_path(&studio_folder, &format!("{safe_title} - {}.png", get_safe_file_name(&g.title, &g.key)));
            let r = session.render_subset_to_png(&dest, &resolve_grp(g), 0, true, trim_bounds)?;
            if !r.has_pixels { let _ = fs::remove_file(&dest); return Err(format!("分组「{}」当前没有可见像素。", g.title)); }
            Ok(format!("已导出「{}」({}×{} 透明 PNG)", g.title, r.width, r.height))
        }
        "set-desktop" => {
            let desk_dir = crate::settings::local_app_data_root().join("AppliedDesktop");
            let _ = fs::create_dir_all(&desk_dir);
            if let Ok(rd) = fs::read_dir(&desk_dir) {
                for e in rd.flatten() { if e.file_name().to_str().is_some_and(|n| n.starts_with("desktop-")) { let _ = fs::remove_file(e.path()); } }
            }
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let desk_path = desk_dir.join(format!("desktop-{}-{stamp}.png", wallpaper.workshop_id));
            session.render_subset_to_png(&desk_path, visible_set, 0, false, false)?;
            Ok(if apply_custom_image(&desk_path, &format!("{} - 拆解画面", wallpaper.title))? {
                "已将当前拆解画面联动 Wallpaper Engine 设为桌面壁纸"
            } else {
                "已将当前拆解画面设为 Windows 桌面壁纸"
            }.to_string())
        }
        "copy" => {
            let cache_dir = cache_root().join("layer-studio");
            let _ = fs::create_dir_all(&cache_dir);
            let copy_path = cache_dir.join(format!("studio-clip-{safe_title}.png"));
            let r = session.render_subset_to_png(&copy_path, visible_set, 0, !include_bg, !include_bg && trim_bounds)?;
            if !r.has_pixels { return Err("当前勾选图层画面为空，请至少保留一个可见图层。".to_string()); }
            copy_media_to_clipboard(&copy_path, true)?;
            Ok(format!("已复制拆解图 ({}×{} PNG) 到剪贴板", r.width, r.height))
        }
        _ => {
            fs::create_dir_all(&studio_folder).map_err(|e| e.to_string())?;
            let suffix = if include_bg { "自定义合成" } else { "透明立绘" };
            let dest = get_unique_destination_path(&studio_folder, &format!("{safe_title} - {suffix}.png"));
            let r = session.render_subset_to_png(&dest, visible_set, 0, !include_bg, !include_bg && trim_bounds)?;
            if !r.has_pixels { let _ = fs::remove_file(&dest); return Err("当前勾选图层画面为空，无法导出。".to_string()); }
            Ok(format!("已导出 4K 拆解文件：{} ({}×{})", dest.file_name().and_then(|n| n.to_str()).unwrap_or(""), r.width, r.height))
        }
    }
}

fn encode_url_path(rel: &str) -> String {
    rel.split(['\\', '/']).filter(|s| !s.is_empty()).map(|s| urlencoding::encode(s).into_owned()).collect::<Vec<_>>().join("/")
}

fn calculate_distinct_workshop_bytes(items: &[WallpaperItem]) -> i64 {
    let mut seen = HashSet::new();
    items.iter().filter(|i| seen.insert(i.workshop_id.as_str())).map(|i| if i.folder_size > 0 { i.folder_size } else { i.file_size }).sum()
}

#[derive(Clone, PartialEq, Eq)]
struct ProjectDirStamp { has_project_json: bool, entry_count: usize, total_bytes: u64, max_mtime_nanos: u128 }

fn stamp_project_dir(project_dir: &Path) -> ProjectDirStamp {
    let (mut has_pj, mut count, mut bytes, mut max_mt) = (false, 0usize, 0u64, 0u128);
    let mut stack = vec![(project_dir.to_path_buf(), 0u32)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else { continue };
            if is_metadata_reparse(&meta) { continue; }
            count += 1;
            if let Ok(mt) = meta.modified() && let Ok(d) = mt.duration_since(UNIX_EPOCH) { max_mt = max_mt.max(d.as_nanos()); }
            if meta.is_dir() && depth < 2 {
                stack.push((p, depth + 1));
            } else if meta.is_file() {
                bytes = bytes.saturating_add(meta.len());
                if depth == 0 && entry.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case("project.json")) { has_pj = true; }
            }
        }
    }
    ProjectDirStamp { has_project_json: has_pj, entry_count: count, total_bytes: bytes, max_mtime_nanos: max_mt }
}

fn snapshot_workshop_dirs(roots: &[String]) -> HashMap<String, ProjectDirStamp> {
    let mut map = HashMap::new();
    for root in roots {
        let Ok(rd) = fs::read_dir(root) else { continue };
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && let Some(name) = e.file_name().to_str().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
            {
                map.insert(format!("{}\\{name}", root.trim_end_matches(['\\', '/'])), stamp_project_dir(&e.path()));
            }
        }
    }
    map
}

struct DirWatchHandles { roots: Vec<String>, handles: Vec<HANDLE>, all_watched: bool }
impl DirWatchHandles {
    fn open(roots: &[String]) -> Self {
        let (mut handles, mut all_watched) = (Vec::new(), !roots.is_empty());
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
        for root in roots {
            if handles.len() >= 64 { all_watched = false; break; }
            if !Path::new(root).is_dir() { all_watched = false; continue; }
            match unsafe { FindFirstChangeNotificationW(&HSTRING::from(root.as_str()), true, flags) } {
                Ok(h) if !h.is_invalid() => handles.push(h),
                _ => all_watched = false,
            }
        }
        Self { roots: roots.to_vec(), handles, all_watched }
    }
    fn drain_pending(&mut self) {
        if self.handles.is_empty() { return; }
        for _ in 0..32 {
            let idx = unsafe { WaitForMultipleObjects(&self.handles, false, 0) }.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if idx < self.handles.len() {
                if unsafe { FindNextChangeNotification(self.handles[idx]) }.is_err() { self.all_watched = false; break; }
            } else { break; }
        }
    }
}
impl Drop for DirWatchHandles {
    fn drop(&mut self) {
        for h in self.handles.drain(..) { if !h.is_invalid() { unsafe { let _ = FindCloseChangeNotification(h); } } }
    }
}

#[allow(clippy::too_many_arguments)]
fn start_watcher_thread(
    ui: UiSender,
    roots_lock: Arc<Mutex<Vec<String>>>,
    export_dir_lock: Arc<Mutex<String>>,
    use_hw_decode: bool,
    scan_busy: Arc<AtomicBool>,
    scan_gen: Arc<AtomicU64>,
    watcher_cancel_slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    watcher_stop: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        type StampMap = HashMap<String, ProjectDirStamp>;
        let mut confirmed_snap: Option<StampMap> = None;
        let mut pending_snap: Option<(StampMap, Instant)> = None;
        let mut watch = DirWatchHandles { roots: Vec::new(), handles: Vec::new(), all_watched: false };
        let mut dirty = true;

        while !watcher_stop.load(Ordering::SeqCst) {
            let roots = roots_lock.lock().map(|g| g.clone()).unwrap_or_default();
            if roots.is_empty() { std::thread::sleep(Duration::from_secs(2)); continue; }
            if watch.roots != roots { watch = DirWatchHandles::open(&roots); dirty = true; }

            if !dirty && pending_snap.is_none() && confirmed_snap.is_some() && watch.all_watched && !watch.handles.is_empty() {
                let st = unsafe { WaitForMultipleObjects(&watch.handles, false, 2000) };
                if watcher_stop.load(Ordering::SeqCst) { break; }
                if st == WAIT_TIMEOUT { continue; }
                let idx = st.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                if idx >= watch.handles.len() || unsafe { FindNextChangeNotification(watch.handles[idx]) }.is_err() { watch = DirWatchHandles::open(&roots); }
                dirty = true;
                std::thread::sleep(Duration::from_millis(250));
            } else {
                std::thread::sleep(Duration::from_millis(if !dirty && pending_snap.is_none() && confirmed_snap.is_some() { 8000 } else { 2000 }));
                if watcher_stop.load(Ordering::SeqCst) { break; }
            }
            if scan_busy.load(Ordering::SeqCst) { pending_snap = None; continue; }
            let cur = snapshot_workshop_dirs(&roots);
            let Some(confirmed) = &confirmed_snap else { confirmed_snap = Some(cur); watch.drain_pending(); dirty = false; continue; };
            if *confirmed == cur { pending_snap = None; watch.drain_pending(); dirty = false; continue; }

            let stabilized = match &pending_snap {
                Some((prev, first)) if *prev == cur => !cur.iter().any(|(k, s)| !confirmed.contains_key(k) && !s.has_project_json) || first.elapsed().as_secs() >= 20,
                _ => { pending_snap = Some((cur, Instant::now())); continue; }
            };
            if !stabilized || scan_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() { continue; }
            let gen_at_start = scan_gen.load(Ordering::SeqCst);
            let w_cancel = Arc::new(AtomicBool::new(false));
            if let Ok(mut g) = watcher_cancel_slot.lock() { *g = Some(w_cancel.clone()); }
            let detected = locate_workshop_roots(None);
            let res = scan_wallpapers(&roots, true, false, true, use_hw_decode, None, Some(&w_cancel), |_| {}, |_| {});
            if let Ok(mut g) = watcher_cancel_slot.lock() { *g = None; }
            if w_cancel.load(Ordering::SeqCst) || watcher_stop.load(Ordering::SeqCst) || scan_gen.load(Ordering::SeqCst) != gen_at_start {
                if scan_gen.load(Ordering::SeqCst) == gen_at_start { scan_busy.store(false, Ordering::SeqCst); }
                pending_snap = None;
                continue;
            }
            let metas = compute_items_meta(&res.items, &export_dir_lock.lock().map(|g| g.clone()).unwrap_or_default());
            confirmed_snap = Some(cur);
            pending_snap = None;
            watch.drain_pending();
            dirty = false;
            ui.send(UiCommand::WatcherSyncCompleted { scan_gen: gen_at_start, items: res.items, metas, report: res.report, detected_roots: detected });
        }
    });
}

fn strip_root_case_insensitive<'a>(full_str: &'a str, root: &str) -> Option<&'a str> {
    let root_clean = root.trim_end_matches(['\\', '/']);
    if root_clean.is_empty() { return None; }
    let mut f_chars = full_str.char_indices();
    for rc in root_clean.chars() {
        let (_, fc) = f_chars.next()?;
        if !(fc == rc || ((fc == '\\' || fc == '/') && (rc == '\\' || rc == '/')) || fc.to_lowercase().eq(rc.to_lowercase())) {
            return None;
        }
    }
    let (_, sep) = f_chars.next()?;
    if sep != '\\' && sep != '/' { return None; }
    Some(&full_str[f_chars.next().map(|(i, _)| i).unwrap_or(full_str.len())..])
}

fn hash_embedded_dir(dir: &Dir<'_>, hasher: &mut Sha256) {
    for entry in dir.entries() {
        match entry {
            include_dir::DirEntry::Dir(sub) => hash_embedded_dir(sub, hasher),
            include_dir::DirEntry::File(f) => {
                hasher.update(f.path().to_string_lossy().replace('\\', "/").as_bytes());
                hasher.update([0]);
                hasher.update((f.contents().len() as u64).to_le_bytes());
                hasher.update(f.contents());
            }
        }
    }
}

fn write_embedded_dir(dir: &Dir<'_>, target_root: &Path) -> Result<(), String> {
    for entry in dir.entries() {
        match entry {
            include_dir::DirEntry::Dir(sub) => write_embedded_dir(sub, target_root)?,
            include_dir::DirEntry::File(f) => {
                let out = target_root.join(f.path());
                if let Some(p) = out.parent() { fs::create_dir_all(p).map_err(|e| format!("创建内置资源目录失败：{e}"))?; }
                fs::write(&out, f.contents()).map_err(|e| format!("写入内置资源失败（{}）：{e}", out.display()))?;
            }
        }
    }
    Ok(())
}

fn ensure_embedded_web_assets() -> Result<PathBuf, String> {
    let mut hasher = Sha256::new();
    hash_embedded_dir(&DIST_DIR, &mut hasher);
    let ver = format!("v-{}", &hex::encode(hasher.finalize())[..16]);
    let root = crate::settings::local_app_data_root().join("WebAssets");
    let target = root.join(&ver);
    if target.join(".ready").is_file() && target.join("index.html").is_file() { return Ok(target); }
    let _ = fs::create_dir_all(&root);
    if let Ok(rd) = fs::read_dir(&root) {
        for e in rd.flatten() {
            if e.path().is_dir() && e.file_name().to_str().is_some_and(|n| n.starts_with("v-") && n != ver) { let _ = fs::remove_dir_all(e.path()); }
        }
    }
    write_embedded_dir(&DIST_DIR, &target)?;
    fs::write(target.join(".ready"), b"ok").map_err(|e| format!("写入前端资源就绪标记失败：{e}"))?;
    Ok(target)
}

fn create_wv_environment(user_data_dir: &Path, browser_args: &str) -> Result<ICoreWebView2Environment, String> {
    let raw = CoreWebView2EnvironmentOptions::default();
    unsafe { raw.set_additional_browser_arguments(browser_args.to_string()); }
    let opts: ICoreWebView2EnvironmentOptions = raw.into();
    let (tx, rx) = mpsc::channel();
    let dir_h = HSTRING::from(user_data_dir.to_string_lossy().as_ref());
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |h| unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &dir_h, &opts, &h).map_err(webview2_com::Error::WindowsError) }),
        Box::new(move |hr, env| { hr?; let _ = tx.send(env.ok_or_else(|| windows::core::Error::from(E_POINTER))); Ok(()) }),
    ).map_err(|e| format!("WebView2 初始化失败（请确认本机已安装 WebView2 Runtime）：{e}"))?;
    rx.recv().map_err(|_| "WebView2 环境创建通道异常。".to_string())?.map_err(|e| format!("WebView2 环境创建错误：{e}"))
}

fn create_wv_controller(env: &ICoreWebView2Environment, hwnd: HWND) -> Result<ICoreWebView2Controller, String> {
    let (tx, rx) = mpsc::channel();
    let env_c = env.clone();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |h| unsafe { env_c.CreateCoreWebView2Controller(hwnd, &h).map_err(webview2_com::Error::WindowsError) }),
        Box::new(move |hr, ctrl| { hr?; let _ = tx.send(ctrl.ok_or_else(|| windows::core::Error::from(E_POINTER))); Ok(()) }),
    ).map_err(|e| format!("WebView2 Controller 创建失败：{e}"))?;
    rx.recv().map_err(|_| "WebView2 Controller 通道异常。".to_string())?.map_err(|e| format!("WebView2 Controller 错误：{e}"))
}

fn has_other_running_instance() -> bool {
    let cur = std::process::id();
    find_process_ids_by_names(&["wallpull", "wallpapervault"]).into_iter().any(|(pid, _)| pid != cur)
}

fn cleanup_stale_webview_sessions(wv_root: &Path) {
    let Ok(rd) = fs::read_dir(wv_root) else { return };
    let cur = std::process::id();
    for e in rd.flatten() {
        let p = e.path();
        let Some(pid) = (p.is_dir()).then(|| e.file_name().to_str()?.strip_prefix("session-")?.parse::<u32>().ok()).flatten() else { continue };
        if pid == cur { continue; }
        let alive = unsafe {
            match windows::Win32::System::Threading::OpenProcess(windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(h) => {
                    let mut code = 0u32;
                    let ok = windows::Win32::System::Threading::GetExitCodeProcess(h, &mut code).is_ok() && code == 259;
                    let _ = windows::Win32::Foundation::CloseHandle(h);
                    ok
                }
                // ACCESS_DENIED proves an elevated sibling instance with this PID is alive; never delete its session dir.
                Err(e) => e.code() == windows::Win32::Foundation::ERROR_ACCESS_DENIED.to_hresult(),
            }
        };
        if !alive { let _ = fs::remove_dir_all(p); }
    }
}

fn p_str<'a>(payload: Option<&'a Value>, key: &str) -> Option<&'a str> { payload?.get(key)?.as_str() }
fn p_bool(payload: Option<&Value>, key: &str, default: bool) -> bool { payload.and_then(|p| p.get(key)).and_then(|v| v.as_bool()).unwrap_or(default) }
fn p_usize(payload: Option<&Value>, key: &str) -> Option<usize> { payload?.get(key)?.as_u64().map(|u| u as usize) }
fn p_f64(payload: Option<&Value>, key: &str, default: f64) -> f64 { payload.and_then(|p| p.get(key)).and_then(|v| v.as_f64()).unwrap_or(default) }
fn read_id(payload: Option<&Value>) -> Option<String> { p_str(payload, "id").map(String::from) }

fn read_ids(payload: Option<&Value>) -> Vec<String> {
    let Some(p) = payload else { return Vec::new() };
    if let Some(arr) = p.get("ids").and_then(|v| v.as_array()) {
        return arr.iter().filter_map(|v| v.as_str().map(str::trim)).filter(|s| !s.is_empty()).map(String::from).collect();
    }
    p.get("id").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()).map(|s| vec![s.to_string()]).unwrap_or_default()
}

fn read_layer_index_set(payload: Option<&Value>) -> HashSet<usize> {
    payload.and_then(|p| p.get("layerIndices").or_else(|| p.get("visibleLayerIndices"))?.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect())
        .unwrap_or_default()
}

fn is_same_studio_path(a: &Path, b: &Path) -> bool { clean_path_str(a).eq_ignore_ascii_case(&clean_path_str(b)) }

fn cleanup_studio_cache_dir(cache_dir: &Path, keep_path: Option<&Path>) {
    let Ok(rd) = fs::read_dir(cache_dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().to_str().is_some_and(|n| (n.starts_with("studio-") || n.starts_with("desktop-")) && n.ends_with(".png"))
            && !keep_path.is_some_and(|kp| is_same_studio_path(&p, kp))
        {
            let _ = fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cleanup_studio_cache_dir, is_safe_local_open_path, strip_root_case_insensitive, wallpaper_sync_stamp};
    use crate::models::WallpaperItem;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn sync_stamp_detects_preview_and_size_changes() {
        let mut a = WallpaperItem {
            id: "1".into(), workshop_id: "1".into(), title: "Original".into(), item_type: "video".into(),
            preview_path: "p1.jpg".into(), source_path: "v.mp4".into(), workshop_directory: "dir".into(),
            original_type: "video".into(), resolution: None, duration: None, file_size: 100, asset_paths: None,
            has_preview: true, preview_video_path: None, folder_size: 100, audio_paths: None,
            color_bucket: None, visual_fingerprint: None, subscribed_at: 0,
        };
        let b = a.clone();
        assert_eq!(wallpaper_sync_stamp(&a), wallpaper_sync_stamp(&b));
        a.preview_video_path = Some("clip.mp4".into());
        assert_ne!(wallpaper_sync_stamp(&a), wallpaper_sync_stamp(&b));
    }

    #[test]
    fn unicode_prefix_strip_handles_non_ascii_without_panic() {
        assert_eq!(strip_root_case_insensitive(r"D:\Straße\WALLPULL\431960\file.png", r"D:\STRASSE\wallpull"), None);
        assert_eq!(strip_root_case_insensitive(r"D:\壁纸库\Über\Preview.jpg", r"d:\壁纸库\über"), Some("Preview.jpg"));
        assert_eq!(strip_root_case_insensitive(r"C:\foo_bar\a.png", r"C:\foo"), None);
    }

    #[test]
    fn ui_sender_coalesces_wakeups_without_dropping_commands() {
        let (tx, rx) = super::mpsc::channel();
        let wake = super::Arc::new(super::AtomicBool::new(false));
        let sender = super::UiSender { tx, hwnd: 0, wake_posted: wake.clone() };
        sender.send(super::UiCommand::ApplyCacheSize(1));
        sender.send(super::UiCommand::ApplyCacheSize(2));
        sender.send(super::UiCommand::ApplyCacheSize(3));
        assert!(wake.load(super::Ordering::SeqCst));
        wake.store(false, super::Ordering::SeqCst);
        let mut drained = Vec::new();
        while let Ok(super::UiCommand::ApplyCacheSize(v)) = rx.try_recv() { drained.push(v); }
        assert_eq!(drained, vec![1, 2, 3]);
        sender.send(super::UiCommand::ApplyCacheSize(4));
        assert!(wake.load(super::Ordering::SeqCst));
    }

    #[test]
    fn cleanup_studio_session_preserves_keep_path_and_removes_stale_pngs() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("wallpull_studio_cleanup_{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        let (keep, stale, other) = (dir.join("studio-2343060304-new.png"), dir.join("studio-2343060304-old.png"), dir.join("notes.txt"));
        fs::write(&keep, b"keep").unwrap();
        fs::write(&stale, b"stale").unwrap();
        fs::write(&other, b"other").unwrap();
        cleanup_studio_cache_dir(&dir, Some(&keep));
        assert!(keep.is_file() && !stale.exists() && other.is_file());
        cleanup_studio_cache_dir(&dir, None);
        assert!(!keep.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn shell_open_path_rejects_unc_and_nonexistent_paths() {
        assert!(!is_safe_local_open_path(r"\\evil-server\share\payload.exe"));
        assert!(!is_safe_local_open_path("//evil-server/share"));
        assert!(!is_safe_local_open_path(""));
        assert!(is_safe_local_open_path(&std::env::temp_dir().to_string_lossy()));
    }
}
