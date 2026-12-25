use crate::actions::{
    SceneRecordOptions, archive_wallpapers_offline, capture_scene_snapshot_png, clean_track_title,
    collect_offline_and_local_project_roots, convert_toolbox_media, decode_base64_bytes,
    export_scene_directory_to, export_wallpaper_audio, export_wallpapers, format_byte_size,
    get_migration_status, get_safe_file_name, import_local_scene_directory,
    import_local_wallpaper_bytes, import_local_wallpaper_file, is_archived_offline,
    is_dir_inside_offline_vault, is_dir_inside_we_local_projects,
    migrate_workshop_with_junction, open_explorer_path, open_external_url,
    open_steam_workshop_page, open_wallpaper_folder, pick_local_wallpaper_files,
    pick_save_mp4_path, pick_toolbox_media_files, record_scene_to_video,
    recycle_workshop_wallpapers, recycle_zombie_directories, resolve_archive_directory,
    resolve_primary_workshop_root, resolve_target_items, restore_scene_pkg_backup,
    slim_workshop_videos, unpack_external_packages, upgrade_scene_pkg_in_place,
};
use crate::live_scene::LiveScenes;
use crate::boss_curtain::BossCurtain;
use crate::boss_key::{
    BossKeyRuntime, BossKeyStatus, DesktopWallpaperSnapshot, execute_restore_previous_wallpaper,
};
use crate::clipboard::{copy_media_to_clipboard, copy_text_to_clipboard};
use crate::duplicates::analyze_duplicates;
use crate::image_capture::{
    copy_png_bytes_to_clipboard, crop_image_file_normalized, crop_png_bytes_normalized,
    decode_base64_png_data_url, sanitize_png_stem, save_png_bytes_to_dir,
};
use crate::localsend::{
    LocalSendEvent, LocalSendHub, OutgoingTransferFile, SendProgressInfo, SendTransferError,
    TransferSource, mime_for_path,
};
use crate::media::{
    detect_ffmpeg_status, find_executable, is_recognized_media_path, probe_or_fallback,
    set_custom_ffmpeg_override,
};
use crate::models::{
    AppSettings, AudioTrackPayload, CpuInfo, GpuAdapterInfo, ItemPrecomputedMeta, TrustedLanPeer,
    WallpaperItem, WallpaperPayloadItem, WallpaperScanReport, WorkshopExtraMetadata,
    clean_path_str, strip_verbatim_prefix,
};
use crate::pkg::extract_scene_assets;
use crate::process_runner::CANCELLED_ERR;
use crate::scanner::{
    compute_items_meta, inspect_workshop_extra, scan_single_imported_dir, scan_wallpapers,
    scan_wallpapers_with_progress,
};
use crate::scene_studio::{SceneStudioSession, has_inspectable_2d_scene, open_studio_session};
use crate::settings::{
    SettingsSaver, append_managed_roots, cache_root, calculate_cache_size_bytes, clear_media_cache,
    default_cache_root, get_cpu_info, get_gpu_adapters, imported_wallpapers_root, load_settings_from,
    locate_workshop_roots, preferred_tools_dir, resolve_configured_workshop_roots,
    sanitize_settings, set_custom_cache_override, settings_file_path,
};
use crate::tray_actions::{next_random_seed, pick_random_wallpaper};
use crate::we_bridge::{
    apply_custom_image, apply_wallpaper_item, apply_wallpaper_properties,
    resolve_wallpaper_asset_path,
};
use include_dir::{Dir, include_dir};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoTaskMemPWSTR, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};
use windows::Win32::Foundation::{E_POINTER, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, IsZoomed, PostMessageW, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOW, ShowWindow, WM_APP, WM_CLOSE,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

static DIST_DIR: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/frontend/dist");

pub const WM_UI_COMMAND: u32 = WM_APP + 1;

pub enum UiCommand {
    PostJson {
        msg_type: String,
        payload: Value,
        request_id: Option<String>,
    },
    PostRawJson(String),
    ScanBatch {
        request_id: Option<String>,
        scan_gen: u64,
        items: Vec<WallpaperItem>,
        metas: HashMap<String, ItemPrecomputedMeta>,
    },
    ScanCompleted {
        request_id: Option<String>,
        scan_gen: u64,
        items: Vec<WallpaperItem>,
        metas: HashMap<String, ItemPrecomputedMeta>,
        report: WallpaperScanReport,
        detected_roots: Vec<String>,
    },
    WatcherSyncCompleted {
        scan_gen: u64,
        items: Vec<WallpaperItem>,
        metas: HashMap<String, ItemPrecomputedMeta>,
        report: WallpaperScanReport,
        detected_roots: Vec<String>,
    },
    ArchiveOfflineCompleted {
        request_id: Option<String>,
        items: Vec<WallpaperItem>,
        archived_ids: Vec<String>,
        dest_dir: String,
        into_we: bool,
    },
    StudioExportCompleted {
        request_id: Option<String>,
        result: Result<String, String>,
    },
    RefreshScanRequested {
        request_id: Option<String>,
        force: bool,
    },
    DeleteCompleted {
        request_id: Option<String>,
        deleted_dirs: HashSet<String>,
        recycled_count: usize,
        total_targets: usize,
        freed_bytes: i64,
    },
    PickedWorkshopRoot {
        request_id: Option<String>,
        path: Option<String>,
    },
    PickedExportDir {
        request_id: Option<String>,
        path: Option<String>,
    },
    PickedCacheDir {
        request_id: Option<String>,
        path: Option<String>,
    },
    PickedFfmpegPath {
        request_id: Option<String>,
        path: Option<String>,
    },
    ExportWithPicker {
        request_id: Option<String>,
        ids: Vec<String>,
        format: Option<String>,
        asset_index: Option<usize>,
    },
    StartPickedExport {
        request_id: Option<String>,
        ids: Vec<String>,
        dest: PathBuf,
        format: Option<String>,
        asset_index: Option<usize>,
    },
    ExecuteJunctionMigration {
        request_id: Option<String>,
        primary_root: String,
        dest_dir: PathBuf,
    },
    StudioOpened {
        request_id: Option<String>,
        studio_gen: u64,
        wallpaper_id: String,
        title: String,
        session: Arc<SceneStudioSession>,
        preview_url: String,
        baseline_url: String,
        width: i32,
        height: i32,
        has_pixels: bool,
    },
    StudioPreviewReady {
        request_id: Option<String>,
        studio_gen: u64,
        wallpaper_id: String,
        preview_url: String,
        width: i32,
        height: i32,
        has_pixels: bool,
    },
    ApplyCacheSize(i64),
    ClearCacheCompleted {
        request_id: Option<String>,
        freed_mb: f64,
        after_bytes: i64,
    },
    DetectWorkshopCompleted {
        request_id: Option<String>,
        detected: Vec<String>,
    },
    SetDesktopCompleted {
        request_id: Option<String>,
        title: String,
        result: Result<bool, String>,
    },
    LanTrustUpdated(Vec<TrustedLanPeer>),
    WallpaperImported {
        items: Vec<WallpaperItem>,
        metas: HashMap<String, ItemPrecomputedMeta>,
        title: String,
        sender_alias: String,
    },
    LocalWallpapersImported {
        request_id: Option<String>,
        items: Vec<WallpaperItem>,
        metas: HashMap<String, ItemPrecomputedMeta>,
        emit_import_result: bool,
    },
    ZombiesCleaned {
        request_id: Option<String>,
        count: usize,
        freed: i64,
        cleaned_keys: HashSet<String>,
    },
    ApplyCloudUpdateRestart {
        exe_path: PathBuf,
    },
    SceneClipReady {
        id: String,
        path: PathBuf,
    },
    BossCurtainImageReady,
    BossKeyCompleted {
        request_id: Option<String>,
        entering_boss_mode: bool,
        hidden_window: bool,
        from_hotkey: bool,
        result: Result<Option<Box<DesktopWallpaperSnapshot>>, String>,
    },
    SceneLiveChanged(u64),
    SceneInPlaceUpdated {
        request_id: Option<String>,
        wallpaper_id: String,
        items: Vec<WallpaperItem>,
        metas: HashMap<String, ItemPrecomputedMeta>,
        message: String,
        apply_desktop: bool,
        restored: bool,
    },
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

type StudioFrameSlot = Arc<Mutex<Option<(u64, Arc<Vec<u8>>)>>>;

pub struct AppController {
    pub hwnd: HWND,
    pub environment: Option<ICoreWebView2Environment>,
    pub controller: Option<ICoreWebView2Controller>,
    pub webview: Option<ICoreWebView2>,
    pub tx: mpsc::Sender<UiCommand>,
    pub rx: mpsc::Receiver<UiCommand>,
    pub settings: AppSettings,
    pub wallpapers: HashMap<String, WallpaperItem>,
    pub precomputed_meta: HashMap<String, ItemPrecomputedMeta>,
    pub detected_roots: Vec<String>,
    pub cpu_info: Option<CpuInfo>,
    pub gpu_adapters: Vec<GpuAdapterInfo>,
    pub active_hw_accel: String,
    pub mapped_hosts: HashMap<String, String>,
    pub watcher_roots: Arc<Mutex<Vec<String>>>,
    pub watcher_export_dir: Arc<Mutex<String>>,
    pub scan_busy: Arc<AtomicBool>,
    pub scan_gen: Arc<AtomicU64>,
    pub scan_cancel: Arc<AtomicBool>,
    pub watcher_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    pub watcher_stop: Arc<AtomicBool>,
    pub export_cancel: Arc<AtomicBool>,
    pub export_gen: Arc<AtomicU64>,
    pub export_busy: Arc<AtomicBool>,
    pub toolbox_busy: Arc<AtomicBool>,
    pub toolbox_cancel: Arc<AtomicBool>,
    pub update_busy: Arc<AtomicBool>,
    pub update_cancel: Arc<AtomicBool>,
    pub upscaler_dl_busy: Arc<AtomicBool>,
    pub upscaler_dl_cancel: Arc<AtomicBool>,
    pub ffmpeg_dl_busy: Arc<AtomicBool>,
    pub ffmpeg_dl_cancel: Arc<AtomicBool>,
    pub active_scan_req: Option<String>,
    pub studio_session: Option<(String, Arc<SceneStudioSession>, Option<String>)>,
    pub studio_gen: Arc<AtomicU64>,
    pub studio_preview_bytes: StudioFrameSlot,
    pub studio_baseline_bytes: StudioFrameSlot,
    pub live_scenes: LiveScenes,
    pub scene_card_clips: crate::scene_card_cache::SceneCardClipQueue,
    pub localsend: Arc<LocalSendHub>,
    pub settings_saver: SettingsSaver,
    pub last_random_desktop_id: Option<String>,
    pub last_applied_desktop: Option<(WallpaperItem, Option<usize>, SystemTime)>,
    pub boss_key: BossKeyRuntime,
    pub boss_curtain: BossCurtain,
    pub exiting_explicitly: bool,
    pub self_test: bool,
}

impl AppController {
    pub fn new(hwnd: HWND, self_test: bool) -> Box<Self> {
        let (tx, rx) = mpsc::channel();
        let settings = load_settings_from(&settings_file_path());
        set_custom_ffmpeg_override(settings.custom_ffmpeg_path.as_deref());
        set_custom_cache_override(settings.custom_cache_directory.as_deref());
        let settings_saver = SettingsSaver::new(settings_file_path(), None);
        let active_hw_accel = if settings.hardware_acceleration_mode == "cpu" {
            "cpu".to_string()
        } else {
            "gpu".to_string()
        };
        let cpu_info = get_cpu_info();
        let gpu_adapters = get_gpu_adapters();
        if !self_test {
            crate::settings::sync_windows_gpu_preference(active_hw_accel != "cpu");
        }
        let detected_roots = locate_workshop_roots(None);

        let watcher_roots = Arc::new(Mutex::new(Vec::new()));
        let watcher_export_dir = Arc::new(Mutex::new(settings.export_directory.clone()));
        let scan_busy = Arc::new(AtomicBool::new(false));
        let scan_gen = Arc::new(AtomicU64::new(0));
        let watcher_cancel = Arc::new(Mutex::new(None));
        let watcher_stop = Arc::new(AtomicBool::new(false));
        let ls_tx = tx.clone();
        let ls_hwnd = hwnd.0 as isize;
        let ls_use_hw = active_hw_accel == "gpu";
        let ls_export_dir = settings.export_directory.clone();
        let localsend = LocalSendHub::start_with_identity(
            settings.localsend_enabled,
            &settings.localsend_alias,
            &settings.export_directory,
            &settings.localsend_device_id,
            &settings.localsend_pair_pin,
            &settings.localsend_trusted_peers,
            !self_test,
            move |ev| match ev {
                LocalSendEvent::PeersChanged => send_ui(
                    &ls_tx,
                    ls_hwnd,
                    UiCommand::PostJson {
                        msg_type: "localsend.peers.dirty".into(),
                        payload: json!({}),
                        request_id: None,
                    },
                ),
                LocalSendEvent::TrustUpdated(trusted) => send_ui(
                    &ls_tx,
                    ls_hwnd,
                    UiCommand::LanTrustUpdated(trusted),
                ),
                LocalSendEvent::FileReceived {
                    message,
                    destination,
                } => send_ui(
                    &ls_tx,
                    ls_hwnd,
                    UiCommand::PostJson {
                        msg_type: "wallpapers.action.result".into(),
                        payload: json!({
                            "message": message,
                            "destination": destination,
                        }),
                        request_id: None,
                    },
                ),
                LocalSendEvent::WallpaperImported {
                    project_dir,
                    title,
                    sender_alias,
                } => {
                    let tx_inner = ls_tx.clone();
                    let export_inner = ls_export_dir.clone();
                    std::thread::spawn(move || {
                        let items = scan_single_imported_dir(Path::new(&project_dir), ls_use_hw);
                        let metas = compute_items_meta(&items, &export_inner);
                        send_ui(
                            &tx_inner,
                            ls_hwnd,
                            UiCommand::WallpaperImported {
                                items,
                                metas,
                                title,
                                sender_alias,
                            },
                        );
                    });
                }
            },
        );
        localsend.set_favorite_ids(&settings.favorite_ids);
        if !self_test {
            start_watcher_thread(
                tx.clone(),
                hwnd.0 as isize,
                watcher_roots.clone(),
                watcher_export_dir.clone(),
                active_hw_accel == "gpu",
                scan_busy.clone(),
                scan_gen.clone(),
                watcher_cancel.clone(),
                watcher_stop.clone(),
            );
        }

        let mut app = Box::new(Self {
            hwnd,
            environment: None,
            controller: None,
            webview: None,
            tx,
            rx,
            settings,
            wallpapers: HashMap::new(),
            precomputed_meta: HashMap::new(),
            detected_roots,
            cpu_info,
            gpu_adapters,
            active_hw_accel,
            mapped_hosts: HashMap::new(),
            watcher_roots,
            watcher_export_dir,
            scan_busy,
            scan_gen,
            scan_cancel: Arc::new(AtomicBool::new(false)),
            watcher_cancel,
            watcher_stop,
            export_cancel: Arc::new(AtomicBool::new(false)),
            export_gen: Arc::new(AtomicU64::new(0)),
            export_busy: Arc::new(AtomicBool::new(false)),
            toolbox_busy: Arc::new(AtomicBool::new(false)),
            toolbox_cancel: Arc::new(AtomicBool::new(false)),
            update_busy: Arc::new(AtomicBool::new(false)),
            update_cancel: Arc::new(AtomicBool::new(false)),
            upscaler_dl_busy: Arc::new(AtomicBool::new(false)),
            upscaler_dl_cancel: Arc::new(AtomicBool::new(false)),
            ffmpeg_dl_busy: Arc::new(AtomicBool::new(false)),
            ffmpeg_dl_cancel: Arc::new(AtomicBool::new(false)),
            active_scan_req: None,
            studio_session: None,
            studio_gen: Arc::new(AtomicU64::new(0)),
            studio_preview_bytes: Arc::new(Mutex::new(None)),
            studio_baseline_bytes: Arc::new(Mutex::new(None)),
            live_scenes: LiveScenes::default(),
            scene_card_clips: crate::scene_card_cache::SceneCardClipQueue::new(),
            localsend,
            settings_saver,
            last_random_desktop_id: None,
            last_applied_desktop: None,
            boss_key: BossKeyRuntime::load_persisted(self_test),
            boss_curtain: BossCurtain::default(),
            exiting_explicitly: false,
            self_test,
        });
        app.sync_watcher_roots();
        let _ = app.sync_boss_key_hotkey();
        if !self_test {
            let (curtain_tx, curtain_hwnd) = (app.tx.clone(), hwnd.0 as isize);
            app.boss_curtain.prewarm_image(move || {
                send_ui(&curtain_tx, curtain_hwnd, UiCommand::BossCurtainImageReady);
            });
            let (clip_tx, clip_hwnd) = (app.tx.clone(), hwnd.0 as isize);
            app.scene_card_clips.ensure_started(Arc::new(move |id, path| {
                let _ = clip_tx.send(UiCommand::SceneClipReady { id, path });
                unsafe {
                    let _ = PostMessageW(Some(HWND(clip_hwnd as *mut _)), WM_UI_COMMAND, WPARAM(0), LPARAM(0));
                }
            }));
        }
        app
    }

    pub fn is_boss_mode_active(&self) -> bool {
        self.boss_key.active
    }

    pub fn sync_boss_key_hotkey(&mut self) -> BossKeyStatus {
        self.boss_key.sync_registration(
            self.hwnd,
            self.self_test,
            self.settings.boss_key_enabled,
            &self.settings.boss_key_shortcut,
        )
    }

    pub fn set_window_hidden_to_tray(&mut self, hidden: bool) {
        if hidden {
            self.live_scenes.clear();
            self.post_json("window.visibility", json!({ "hidden": true }), None);
            if let Some(ctrl) = &self.controller {
                unsafe {
                    let _ = ctrl.SetIsVisible(false);
                }
            }
            if let Some(wv) = &self.webview
                && let Ok(wv19) = wv.cast::<ICoreWebView2_19>()
            {
                unsafe {
                    let _ = wv19
                        .SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
                }
            }
        } else {
            if let Some(wv) = &self.webview
                && let Ok(wv19) = wv.cast::<ICoreWebView2_19>()
            {
                unsafe {
                    let _ = wv19
                        .SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
                }
            }
            if let Some(ctrl) = &self.controller {
                unsafe {
                    let _ = ctrl.SetIsVisible(true);
                }
            }
            self.post_json("window.visibility", json!({ "hidden": false }), None);
        }
    }

    fn clear_boss_key_on_manual_desktop(&mut self) {
        if self.boss_key.active {
            self.boss_curtain.hide();
            self.boss_key.clear_active_mode(self.self_test);
            if self.boss_key.curtain_paused_we.swap(false, Ordering::AcqRel) {
                std::thread::spawn(|| {
                    let _ = crate::we_bridge::set_we_paused_and_muted(false);
                });
            }
            let st = self
                .boss_key
                .status_snapshot(self.settings.boss_key_enabled, &self.settings.boss_key_shortcut);
            self.post_json(
                "boss-key.status",
                serde_json::to_value(st).unwrap_or_default(),
                None,
            );
        }
    }

    fn note_manual_desktop_applied(&mut self, item: WallpaperItem, asset_index: Option<usize>) {
        self.last_applied_desktop = Some((item, asset_index, SystemTime::now()));
        self.clear_boss_key_on_manual_desktop();
    }

    pub fn trigger_boss_key(&mut self, from_hotkey: bool, request_id: Option<String>) {
        let entering = !self.boss_key.active;

        if entering {
            // Instant Scheme A: show click-through desktop curtain below icons; never fight WE with closeWallpaper.
            let mut hidden_window = false;
            self.post_json("boss-key.pause-media", json!({}), None);
            if from_hotkey
                && self.settings.boss_key_hide_window
                && !self.self_test
                && unsafe { IsWindowVisible(self.hwnd).as_bool() }
            {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.set_window_hidden_to_tray(true);
                hidden_window = true;
            }
            if !self.self_test {
                let (tx, hwnd) = (self.tx.clone(), self.hwnd.0 as isize);
                self.boss_curtain.show(move || {
                    send_ui(&tx, hwnd, UiCommand::BossCurtainImageReady);
                });
            }
            self.boss_key.active = true;
            let mut val = serde_json::to_value(self.boss_key.status_snapshot(
                self.settings.boss_key_enabled,
                &self.settings.boss_key_shortcut,
            ))
            .unwrap_or_default();
            if let Some(obj) = val.as_object_mut() {
                obj.insert("justActivated".into(), json!(true));
                obj.insert("hiddenWindow".into(), json!(hidden_window));
                obj.insert(
                    "message".into(),
                    json!("已切换为 Windows 默认壁纸（再次触发立即恢复）"),
                );
            }
            self.post_json("boss-key.status", val, request_id.as_deref());

            let paused_flag = Arc::clone(&self.boss_key.curtain_paused_we);
            if !self.self_test {
                std::thread::spawn(move || {
                    if crate::we_bridge::set_we_paused_and_muted(true) {
                        paused_flag.store(true, Ordering::Release);
                    }
                });
            }
            return;
        }

        // Legacy upgrade guard: if an older build persisted an SPI_SETDESKWALLPAPER snapshot, restore it once.
        if let Some(snap) = self.boss_key.snapshot.clone()
            && snap.is_restorable()
        {
            if self
                .boss_key
                .busy
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            let busy_status = self
                .boss_key
                .status_snapshot(self.settings.boss_key_enabled, &self.settings.boss_key_shortcut);
            self.post_json(
                "boss-key.status",
                serde_json::to_value(busy_status).unwrap_or_default(),
                None,
            );
            let tx = self.tx.clone();
            let hwnd = self.hwnd.0 as isize;
            std::thread::spawn(move || {
                let result = execute_restore_previous_wallpaper(&snap).map(|_| None);
                send_ui(
                    &tx,
                    hwnd,
                    UiCommand::BossKeyCompleted {
                        request_id,
                        entering_boss_mode: false,
                        hidden_window: false,
                        from_hotkey,
                        result,
                    },
                );
            });
            return;
        }

        // Instant Scheme A restore: hide curtain at t=0ms and unpause/unmute WE asynchronously.
        self.boss_curtain.hide();
        self.boss_key.clear_active_mode(self.self_test);
        let mut val = serde_json::to_value(self.boss_key.status_snapshot(
            self.settings.boss_key_enabled,
            &self.settings.boss_key_shortcut,
        ))
        .unwrap_or_default();
        if let Some(obj) = val.as_object_mut() {
            obj.insert("justRestored".into(), json!(true));
            obj.insert("silent".into(), json!(from_hotkey));
            obj.insert("message".into(), json!("已恢复之前的桌面壁纸"));
        }
        self.post_json("boss-key.status", val, request_id.as_deref());
        if self.boss_key.curtain_paused_we.swap(false, Ordering::AcqRel) && !self.self_test {
            std::thread::spawn(|| {
                let _ = crate::we_bridge::set_we_paused_and_muted(false);
            });
        }
    }

    pub fn apply_random_desktop_from_tray(&mut self, favorites_only: bool) {
        let seed = next_random_seed();
        let Some(picked) = pick_random_wallpaper(
            &self.wallpapers,
            &self.settings.favorite_ids,
            favorites_only,
            self.last_random_desktop_id.as_deref(),
            seed,
        )
        .cloned() else {
            let msg = if favorites_only {
                "当前没有可用的收藏壁纸用于随机切换。"
            } else {
                "当前壁纸库为空，请先在主窗口扫描壁纸。"
            };
            self.post_json("app.toast", json!({ "message": msg }), None);
            return;
        };
        self.last_random_desktop_id = Some(picked.id.clone());
        self.note_manual_desktop_applied(picked.clone(), None);
        let title = self
            .settings
            .custom_titles
            .get(&picked.id)
            .cloned()
            .unwrap_or_else(|| picked.title.clone());
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let result = apply_wallpaper_item(&picked, None);
            send_ui(
                &tx,
                hwnd,
                UiCommand::SetDesktopCompleted {
                    request_id: None,
                    title,
                    result,
                },
            );
        });
    }

    pub fn reap_live_scenes(&mut self) {
        self.live_scenes.reap();
    }

    fn publish_live_scene(&mut self, key: u64) {
        if let Some((id, poster)) = self.live_scenes.take_saved_poster(key) {
            if let Some(w) = self.wallpapers.get(&id)
                && let Some(m) = self
                    .precomputed_meta
                    .get_mut(&w.workshop_directory.to_ascii_lowercase())
            {
                m.live_poster_path = Some(poster.clone());
            }
            if let Some(preview_url) = self.try_build_media_url(&poster) {
                self.post_json(
                    "wallpapers.preview-updated",
                    json!({ "id": id, "previewUrl": preview_url }),
                    None,
                );
            }
        }
        for reply in self.live_scenes.replies(key) {
            self.post_json(
                "wallpapers.scene-live.result",
                reply.payload,
                reply.request_id.as_deref(),
            );
        }
    }

    pub fn open_export_directory(&self) {
        let dir = PathBuf::from(&self.settings.export_directory);
        let _ = fs::create_dir_all(&dir);
        let _ = open_explorer_path(&dir.to_string_lossy());
    }

    pub fn shutdown_background_tasks(&mut self) {
        self.scan_cancel.store(true, Ordering::SeqCst);
        self.export_cancel.store(true, Ordering::SeqCst);
        self.toolbox_cancel.store(true, Ordering::SeqCst);
        self.update_cancel.store(true, Ordering::SeqCst);
        self.upscaler_dl_cancel.store(true, Ordering::SeqCst);
        self.watcher_stop.store(true, Ordering::SeqCst);
        self.live_scenes.shutdown();
        self.scene_card_clips.shutdown();
        self.boss_key.unregister(self.hwnd);
        self.boss_curtain.destroy();
        if self.boss_key.curtain_paused_we.swap(false, Ordering::AcqRel) {
            let _ = crate::we_bridge::set_we_paused_and_muted(false);
        }
        self.localsend.stop();
        self.settings_saver.flush();
        if let Ok(guard) = self.watcher_cancel.lock()
            && let Some(c) = guard.as_ref() {
                c.store(true, Ordering::SeqCst);
            }
    }

    pub fn notify_ui(&self, cmd: UiCommand) {
        let _ = self.tx.send(cmd);
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_UI_COMMAND, WPARAM(0), LPARAM(0));
        }
    }

    pub fn apply_window_theme(&self, is_dark: bool) {
        let dark_val: BOOL = is_dark.into();
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const BOOL as *const _,
                size_of::<BOOL>() as u32,
            );
        }
        if let Some(ctrl) = &self.controller
            && let Ok(ctrl2) = ctrl.cast::<ICoreWebView2Controller2>() {
                let color = if is_dark {
                    COREWEBVIEW2_COLOR {
                        A: 255,
                        R: 0x0D,
                        G: 0x0D,
                        B: 0x14,
                    }
                } else {
                    COREWEBVIEW2_COLOR {
                        A: 255,
                        R: 255,
                        G: 255,
                        B: 255,
                    }
                };
                unsafe {
                    let _ = ctrl2.SetDefaultBackgroundColor(color);
                }
            }
    }

    pub fn resize_webview(&self) {
        let Some(ctrl) = &self.controller else {
            return;
        };
        let mut rect = RECT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(self.hwnd, &mut rect);
            let _ = ctrl.SetBounds(rect);
            let _ = ctrl.SetIsVisible(true);
        }
    }

    pub fn notify_parent_moved(&self) {
        if let Some(ctrl) = &self.controller {
            unsafe {
                let _ = ctrl.NotifyParentWindowPositionChanged();
            }
        }
    }

    pub fn post_json<T: Serialize>(&self, msg_type: &str, payload: T, request_id: Option<&str>) {
        let Some(webview) = &self.webview else {
            return;
        };
        let envelope = BridgeEnvelope {
            version: 1,
            msg_type: msg_type.to_string(),
            request_id: request_id.map(ToString::to_string),
            payload,
        };
        if let Ok(json_str) = serde_json::to_string(&envelope) {
            let hstr = HSTRING::from(json_str);
            unsafe {
                let _ = webview.PostWebMessageAsJson(&hstr);
            }
        }
    }

    pub fn init_webview(&mut self) -> Result<(), String> {
        let wv_root = crate::settings::local_app_data_root().join("WebView2");
        cleanup_stale_webview_sessions(&wv_root);
        let isolated = has_other_running_instance();
        let folder_name = if isolated {
            format!("session-{}", std::process::id())
        } else {
            self.active_hw_accel.clone()
        };
        let user_data_dir = wv_root.join(folder_name);
        let _ = fs::create_dir_all(&user_data_dir);

        let browser_args_owned = if self.active_hw_accel == "cpu" {
            "--disable-gpu --disable-gpu-compositing --disable-gpu-vsync".to_string()
        } else {
            // Bind WebView2 to the best physical discrete GPU via DXGI AdapterLuid
            // and keep anti-throttling flags (never --force-high-performance-gpu).
            let luid_arg = crate::upscaler::select_best_gpu_adapter()
                .1
                .map(|(hi, lo)| format!(" --use-adapter-luid={hi},{lo}"))
                .unwrap_or_default();
            // Keep video frame-rate throttling disabled while leaving Chromium's native display
            // compositor scheduling (FrameIntervalDecider / VideoFrameRateForDisplayCompositor)
            // intact so high-refresh displays (120–180 Hz) don't thrash on looping cards.
            format!(
                "--enable-gpu-rasterization{luid_arg} --ignore-gpu-blocklist --disable-features=ThrottleFrameRateOnManyVideos,SingleVideoFrameRateThrottling"
            )
        };
        let browser_args = browser_args_owned.as_str();

        let env = create_wv_environment(&user_data_dir, browser_args).or_else(|_| {
            let fallback_dir = wv_root.join(format!("session-{}", std::process::id()));
            let _ = fs::create_dir_all(&fallback_dir);
            create_wv_environment(&fallback_dir, browser_args)
        })?;

        let ctrl = create_wv_controller(&env, self.hwnd)?;
        let webview = unsafe { ctrl.CoreWebView2() }.map_err(|e| format!("获取 CoreWebView2 失败：{e}"))?;

        unsafe {
            if let Ok(c4) = ctrl.cast::<ICoreWebView2Controller4>() {
                let _ = c4.SetAllowExternalDrop(true);
            }
            if let Ok(settings) = webview.Settings() {
                let _ = settings.SetAreDefaultContextMenusEnabled(false);
                let _ = settings.SetAreDevToolsEnabled(cfg!(debug_assertions));
                let _ = settings.SetIsZoomControlEnabled(false);
                if let Ok(s9) = settings.cast::<ICoreWebView2Settings9>() {
                    let _ = s9.SetIsNonClientRegionSupportEnabled(true);
                }
            }
        }

        let web_assets_dir = ensure_embedded_web_assets()?;
        let wv3 = webview
            .cast::<ICoreWebView2_3>()
            .map_err(|e| format!("WebView2 版本过旧，不支持虚拟主机映射：{e}"))?;
        unsafe {
            wv3.SetVirtualHostNameToFolderMapping(
                w!("app.wallpapervault"),
                &HSTRING::from(web_assets_dir.to_string_lossy().as_ref()),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
            )
            .map_err(|e| format!("映射内置前端资源失败：{e}"))?;
        }

        self.environment = Some(env.clone());
        self.controller = Some(ctrl.clone());
        self.webview = Some(webview.clone());

        self.apply_window_theme(self.settings.theme_mode == "dark");
        self.resize_webview();
        unsafe {
            let _ = ctrl.SetIsVisible(true);
        }
        if !self.self_test {
            self.focus_webview();
        }
        self.map_initial_media_roots();

        let studio_mem = self.studio_preview_bytes.clone();
        let studio_base = self.studio_baseline_bytes.clone();
        let live_frames = self.live_scenes.frames.clone();
        let env_for_mem = env.clone();
        let mut wrr_token = 0i64;
        unsafe {
            for pat in [
                w!("https://studio-mem.wallpapervault/*"),
                w!("https://live-scene.wallpapervault/*"),
            ] {
                let _ = webview.AddWebResourceRequestedFilter(
                    pat,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                );
            }
            let _ = webview.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let Ok(req) = args.Request() else {
                        return Ok(());
                    };
                    let mut uri_pw = PWSTR::null();
                    if req.Uri(&mut uri_pw).is_err() {
                        return Ok(());
                    }
                    let uri = CoTaskMemPWSTR::from(uri_pw).to_string();
                    if live_frames.respond(&uri, &env_for_mem, &args) {
                        return Ok(());
                    }
                    if !uri.starts_with("https://studio-mem.wallpapervault/") {
                        return Ok(());
                    }
                    let slot = if uri.contains("/baseline-") {
                        &studio_base
                    } else {
                        &studio_mem
                    };
                    let bytes_opt = slot
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|(_, b)| b.clone()));
                    let Some(bytes) = bytes_opt else {
                        return Ok(());
                    };
                    if let Some(stream) = SHCreateMemStream(Some(bytes.as_slice()))
                        && let Ok(resp) = env_for_mem.CreateWebResourceResponse(
                            &stream,
                            200,
                            w!("OK"),
                            w!("Content-Type: image/png\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *"),
                        ) {
                            let _ = args.SetResponse(Some(&resp));
                        }
                    Ok(())
                })),
                &mut wrr_token,
            );
        }

        // Restrict navigation & popups to internal virtual host only, and validate WebMessage origin
        let mut nav_token = 0i64;
        let mut new_win_token = 0i64;
        let tx_msg = self.tx.clone();
        let hwnd_msg = self.hwnd;
        let mut msg_token = 0i64;
        unsafe {
            let _ = webview.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut uri_pw = PWSTR::null();
                    if args.Uri(&mut uri_pw).is_ok() {
                        let uri = CoTaskMemPWSTR::from(uri_pw).to_string();
                        let lower = uri.to_ascii_lowercase();
                        if !lower.starts_with("https://app.wallpapervault/") && lower != "about:blank" {
                            let _ = args.SetCancel(true);
                        }
                    }
                    Ok(())
                })),
                &mut nav_token,
            );
            let _ = webview.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
                    if let Some(args) = args {
                        let _ = args.SetHandled(true);
                    }
                    Ok(())
                })),
                &mut new_win_token,
            );
            webview
                .add_WebMessageReceived(
                    &WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
                        let Some(args) = args else {
                            return Ok(());
                        };
                        let mut src_pw = PWSTR::null();
                        if args.Source(&mut src_pw).is_ok() {
                            let src = CoTaskMemPWSTR::from(src_pw).to_string();
                            if !src.to_ascii_lowercase().starts_with("https://app.wallpapervault/") {
                                return Ok(());
                            }
                        } else {
                            return Ok(());
                        }
                        let mut msg_pw = PWSTR::null();
                        if args.WebMessageAsJson(&mut msg_pw).is_ok() {
                            let raw_json = CoTaskMemPWSTR::from(msg_pw).to_string();
                            let _ = tx_msg.send(UiCommand::PostRawJson(raw_json));
                            let _ = PostMessageW(Some(hwnd_msg), WM_UI_COMMAND, WPARAM(0), LPARAM(0));
                        }
                        Ok(())
                    })),
                    &mut msg_token,
                )
                .map_err(|e| format!("add_WebMessageReceived 失败：{e}"))?;

            webview
                .Navigate(w!("https://app.wallpapervault/index.html"))
                .map_err(|e| format!("WebView2 导航到内置页面失败：{e}"))?;
        }

        if self.self_test {
            let tx = self.tx.clone();
            let hwnd_raw = self.hwnd.0 as isize;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(12));
                send_ui(&tx, hwnd_raw, UiCommand::SelfTestTimeout);
            });
        }

        Ok(())
    }

    pub fn drain_commands(&mut self) {
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                UiCommand::PostRawJson(raw) => self.handle_web_message(&raw),
                UiCommand::PostJson {
                    msg_type,
                    payload,
                    request_id,
                } => self.post_json(&msg_type, payload, request_id.as_deref()),
                UiCommand::ScanBatch {
                    request_id,
                    scan_gen,
                    items,
                    metas,
                } => {
                    if self.scan_gen.load(Ordering::SeqCst) != scan_gen {
                        continue;
                    }
                    self.precomputed_meta.extend(metas);
                    let mut payloads = Vec::with_capacity(items.len());
                    for item in &items {
                        if let Some(p) = self.build_payload_item(item) {
                            self.wallpapers.insert(item.id.clone(), item.clone());
                            payloads.push(p);
                        }
                    }
                    if !payloads.is_empty() {
                        self.post_json(
                            "wallpapers.item",
                            json!({ "items": payloads }),
                            request_id.as_deref(),
                        );
                    }
                }
                UiCommand::ScanCompleted {
                    request_id,
                    scan_gen,
                    items,
                    metas,
                    report,
                    detected_roots,
                } => {
                    if self.scan_gen.load(Ordering::SeqCst) != scan_gen {
                        continue;
                    }
                    self.scan_busy.store(false, Ordering::SeqCst);
                    self.detected_roots = detected_roots;
                    self.wallpapers.clear();
                    self.precomputed_meta = metas;
                    self.map_initial_media_roots();

                    let mut payloads = Vec::with_capacity(items.len());
                    let (mut img_cnt, mut vid_cnt) = (0usize, 0usize);
                    for item in &items {
                        if let Some(p) = self.build_payload_item(item) {
                            if item.item_type == "video" {
                                vid_cnt += 1;
                            } else {
                                img_cnt += 1;
                            }
                            self.wallpapers.insert(item.id.clone(), item.clone());
                            payloads.push(p);
                        }
                    }
                    let disk_bytes = calculate_distinct_workshop_bytes(&items);
                    self.sync_watcher_roots();
                    self.update_localsend_catalog();
                    self.post_json(
                        "wallpapers.list",
                        json!({
                            "items": payloads,
                            "status": format!("解析完成 · {img_cnt} 张图片，{vid_cnt} 个视频 · 共占 {}", format_byte_size(disk_bytes)),
                            "report": report,
                            "detectedWorkshopRoots": self.detected_roots,
                        }),
                        request_id.as_deref(),
                    );
                    self.spawn_cache_size_refresh();
                }
                UiCommand::WatcherSyncCompleted {
                    scan_gen,
                    items,
                    metas,
                    report,
                    detected_roots,
                } => {
                    if self.scan_gen.load(Ordering::SeqCst) != scan_gen {
                        continue;
                    }
                    self.scan_busy.store(false, Ordering::SeqCst);
                    let old_meta: HashMap<String, (i64, i64, String, String)> = self
                        .wallpapers
                        .iter()
                        .map(|(id, w)| {
                            (
                                id.clone(),
                                (
                                    w.file_size,
                                    w.folder_size,
                                    w.title.clone(),
                                    w.preview_path.clone(),
                                ),
                            )
                        })
                        .collect();
                    let mut new_map = HashMap::new();
                    let mut added = Vec::new();
                    let mut updated_cnt = 0usize;
                    self.detected_roots = detected_roots;
                    self.precomputed_meta = metas;
                    self.map_initial_media_roots();

                    let mut payloads = Vec::with_capacity(items.len());
                    let (mut img_cnt, mut vid_cnt) = (0usize, 0usize);
                    for item in &items {
                        if let Some(p) = self.build_payload_item(item) {
                            match old_meta.get(&item.id) {
                                None => added.push(item.clone()),
                                Some(prev) => {
                                    let cur = (
                                        item.file_size,
                                        item.folder_size,
                                        item.title.clone(),
                                        item.preview_path.clone(),
                                    );
                                    if *prev != cur {
                                        updated_cnt += 1;
                                    }
                                }
                            }
                            if item.item_type == "video" {
                                vid_cnt += 1;
                            } else {
                                img_cnt += 1;
                            }
                            new_map.insert(item.id.clone(), item.clone());
                            payloads.push(p);
                        }
                    }
                    let removed_cnt = old_meta
                        .keys()
                        .filter(|id| !new_map.contains_key(*id))
                        .count();
                    if added.is_empty() && removed_cnt == 0 && updated_cnt == 0 {
                        continue;
                    }
                    self.wallpapers = new_map;
                    let disk_bytes = calculate_distinct_workshop_bytes(&items);
                    self.sync_watcher_roots();
                    self.update_localsend_catalog();
                    self.post_json(
                        "wallpapers.sync",
                        json!({
                            "items": payloads,
                            "status": format!("解析完成 · {img_cnt} 张图片，{vid_cnt} 个视频 · 共占 {}", format_byte_size(disk_bytes)),
                            "report": report,
                            "detectedWorkshopRoots": self.detected_roots,
                            "addedCount": added.len(),
                            "removedCount": removed_cnt,
                            "updatedCount": updated_cnt,
                            "firstAddedTitle": added.first().map(|w| w.title.as_str()),
                        }),
                        None,
                    );
                    self.spawn_cache_size_refresh();
                }
                UiCommand::ArchiveOfflineCompleted {
                    request_id,
                    items,
                    archived_ids,
                    dest_dir,
                    into_we,
                } => {
                    let id_set: HashSet<String> = archived_ids.iter().cloned().collect();
                    for w in &items {
                        if id_set.contains(&w.id) {
                            let k = clean_path_str(Path::new(&w.workshop_directory))
                                .to_ascii_lowercase();
                            if let Some(m) = self.precomputed_meta.get_mut(&k) {
                                m.is_archived_offline = true;
                            }
                        }
                    }
                    let mut all_items: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                    all_items.sort_by(|a, b| {
                        a.title
                            .to_lowercase()
                            .cmp(&b.title.to_lowercase())
                            .then_with(|| a.id.cmp(&b.id))
                    });
                    let updated: Vec<WallpaperPayloadItem> = all_items
                        .iter()
                        .filter_map(|w| self.build_payload_item(w))
                        .collect();
                    let vec_ids: Vec<String> = id_set.into_iter().collect();
                    self.post_json(
                        "wallpapers.sync-meta",
                        json!({ "archivedIds": vec_ids }),
                        None,
                    );
                    self.post_json(
                        "wallpapers.action.result",
                        json!({
                            "message": if into_we {
                                format!("已将 {} 款壁纸永久备份至 WE 本地项目库，原作者删库也不会丢失", archived_ids.len())
                            } else {
                                format!("已将 {} 款壁纸克隆至独立「离线永久保险箱」", archived_ids.len())
                            },
                            "destination": dest_dir,
                            "archivedIds": vec_ids,
                            "items": updated,
                        }),
                        request_id.as_deref(),
                    );
                }
                UiCommand::StudioExportCompleted { request_id, result } => match result {
                    Ok(msg) => self.post_json(
                        "wallpapers.action.result",
                        json!({ "message": msg }),
                        request_id.as_deref(),
                    ),
                    Err(err_msg) => self.post_json(
                        "error",
                        json!({ "message": err_msg }),
                        request_id.as_deref(),
                    ),
                },
                UiCommand::RefreshScanRequested { request_id, force } => {
                    self.start_scan(request_id, force);
                }
                UiCommand::WallpaperImported {
                    items,
                    metas,
                    title,
                    sender_alias,
                } => {
                    let imported_root = clean_path_str(&imported_wallpapers_root());
                    self.map_media_root("imported-vault.wallpapervault", &imported_root);
                    self.precomputed_meta.extend(metas);
                    let mut payloads = Vec::with_capacity(items.len());
                    for item in &items {
                        if let Some(p) = self.build_payload_item(item) {
                            self.wallpapers.insert(item.id.clone(), item.clone());
                            payloads.push(p);
                        }
                    }
                    if !payloads.is_empty() {
                        self.sync_watcher_roots();
                        self.update_localsend_catalog();
                        self.post_json(
                            "wallpapers.item",
                            json!({ "items": payloads, "prepend": true }),
                            None,
                        );
                    }
                    self.post_json(
                        "wallpapers.action.result",
                        json!({
                            "message": format!("已接收来自「{sender_alias}」的壁纸：{title}，已收入本机壁纸库"),
                        }),
                        None,
                    );
                }
                UiCommand::DeleteCompleted {
                    request_id,
                    deleted_dirs,
                    recycled_count,
                    total_targets,
                    freed_bytes,
                } => {
                    let deleted_ids: HashSet<String> = self
                        .wallpapers
                        .values()
                        .filter(|w| {
                            let key = std::path::absolute(Path::new(&w.workshop_directory))
                                .unwrap_or_else(|_| PathBuf::from(&w.workshop_directory))
                                .to_string_lossy()
                                .trim_end_matches(['\\', '/'])
                                .to_ascii_lowercase();
                            deleted_dirs.contains(&key)
                        })
                        .map(|w| w.id.clone())
                        .collect();

                    let mut remaining: Vec<WallpaperItem> = self
                        .wallpapers
                        .values()
                        .filter(|w| !deleted_ids.contains(&w.id))
                        .cloned()
                        .collect();
                    remaining.sort_by(|a, b| {
                        a.title
                            .to_lowercase()
                            .cmp(&b.title.to_lowercase())
                            .then_with(|| a.id.cmp(&b.id))
                    });

                    if !deleted_ids.is_empty() && !self.settings.favorite_ids.is_empty() {
                        let next_favs: Vec<String> = self
                            .settings
                            .favorite_ids
                            .iter()
                            .filter(|id| !deleted_ids.contains(*id))
                            .cloned()
                            .collect();
                        if next_favs.len() != self.settings.favorite_ids.len() {
                            self.settings.favorite_ids = next_favs;
                            self.settings_saver.enqueue(self.settings.clone());
                        }
                    }

                    for dir in &deleted_dirs {
                        self.precomputed_meta.remove(dir);
                    }
                    self.wallpapers.clear();
                    let mut payloads = Vec::with_capacity(remaining.len());
                    let (mut img_cnt, mut vid_cnt) = (0usize, 0usize);
                    for item in &remaining {
                        if let Some(p) = self.build_payload_item(item) {
                            if item.item_type == "video" {
                                vid_cnt += 1;
                            } else {
                                img_cnt += 1;
                            }
                            self.wallpapers.insert(item.id.clone(), item.clone());
                            payloads.push(p);
                        }
                    }
                    let disk_bytes = calculate_distinct_workshop_bytes(&remaining);
                    let failed_cnt = total_targets.saturating_sub(recycled_count);
                    let summary = if failed_cnt > 0 {
                        format!(
                            "已将 {recycled_count} 组壁纸移入 Windows 回收站（另有 {failed_cnt} 组被占用跳过）"
                        )
                    } else {
                        format!(
                            "已将 {recycled_count} 组壁纸移入 Windows 回收站（可释放 {}）",
                            format_byte_size(freed_bytes)
                        )
                    };

                    let deleted_vec: Vec<String> = deleted_ids.into_iter().collect();
                    self.update_localsend_catalog();
                    self.post_json(
                        "wallpapers.deleted",
                        json!({
                            "deletedIds": deleted_vec,
                            "items": payloads,
                            "status": format!("解析完成 · {img_cnt} 张图片，{vid_cnt} 个视频 · 共占 {}", format_byte_size(disk_bytes)),
                            "detectedWorkshopRoots": self.detected_roots,
                            "settings": self.settings,
                        }),
                        request_id.as_deref(),
                    );
                    self.spawn_cache_size_refresh();
                    self.post_json(
                        "upscaler.status",
                        serde_json::to_value(crate::upscaler::get_upscaler_status()).unwrap_or_default(),
                        None,
                    );
                    self.post_json(
                        "wallpapers.action.result",
                        json!({ "message": summary, "recycled": recycled_count }),
                        request_id.as_deref(),
                    );
                }
                UiCommand::PickedWorkshopRoot { request_id, path } => {
                    if let Some(p) = path {
                        self.clear_dynamic_media_hosts();
                        self.settings.workshop_root = Some(p);
                        self.settings_saver.enqueue(self.settings.clone());
                        self.map_initial_media_roots();
                        self.sync_watcher_roots();
                        self.post_json("settings.value", &self.settings, request_id.as_deref());
                    }
                }
                UiCommand::PickedExportDir { request_id, path } => {
                    if let Some(p) = path {
                        self.settings.export_directory = p;
                        self.settings_saver.enqueue(self.settings.clone());
                        self.map_initial_media_roots();
                        self.sync_watcher_roots();
                        self.localsend.update_config(
                            self.settings.localsend_enabled,
                            &self.settings.localsend_alias,
                            &self.settings.export_directory,
                        );
                        self.post_json("settings.value", &self.settings, request_id.as_deref());
                    }
                }
                UiCommand::PickedCacheDir { request_id, path } => {
                    if let Some(p) = path {
                        self.apply_custom_cache_dir(Some(p), request_id.as_deref());
                    }
                }
                UiCommand::PickedFfmpegPath { request_id, path } => {
                    if let Some(p) = path {
                        let probe = detect_ffmpeg_status(Some(&p));
                        if probe.source == "custom" && probe.available {
                            self.settings.custom_ffmpeg_path = Some(p);
                            self.settings = sanitize_settings(self.settings.clone());
                            set_custom_ffmpeg_override(self.settings.custom_ffmpeg_path.as_deref());
                            self.settings_saver.enqueue(self.settings.clone());
                            let status = detect_ffmpeg_status(self.settings.custom_ffmpeg_path.as_deref());
                            self.post_json("settings.value", &self.settings, request_id.as_deref());
                            self.post_json("ffmpeg.status", &status, request_id.as_deref());
                            self.post_json(
                                "wallpapers.action.result",
                                json!({ "message": "已启用自定义 FFmpeg 组件" }),
                                request_id.as_deref(),
                            );
                        } else {
                            let status = detect_ffmpeg_status(self.settings.custom_ffmpeg_path.as_deref());
                            self.post_json("ffmpeg.status", &status, request_id.as_deref());
                            self.post_json(
                                "wallpapers.action.result",
                                json!({ "message": "所选文件不可用，请确认选择正确的 ffmpeg.exe" }),
                                request_id.as_deref(),
                            );
                        }
                    }
                }
                UiCommand::ExportWithPicker {
                    request_id,
                    ids,
                    format,
                    asset_index,
                } => {
                    let tx = self.tx.clone();
                    let hwnd = self.hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let Some(dest) = rfd::FileDialog::new().pick_folder() else {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "wallpapers.action.result".into(),
                                    payload: json!({ "message": "已取消导出" }),
                                    request_id,
                                },
                            );
                            return;
                        };
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::StartPickedExport {
                                request_id,
                                ids,
                                dest,
                                format,
                                asset_index,
                            },
                        );
                    });
                }
                UiCommand::StartPickedExport {
                    request_id,
                    ids,
                    dest,
                    format,
                    asset_index,
                } => {
                    if let Err(err) = self.start_export_job(ids, dest, format, asset_index, request_id.clone()) {
                        self.post_json("error", json!({ "message": err }), request_id.as_deref());
                    }
                }
                UiCommand::ExecuteJunctionMigration {
                    request_id,
                    primary_root,
                    dest_dir,
                } => {
                    let tx = self.tx.clone();
                    let hwnd = self.hwnd.0 as isize;
                    let req = request_id.clone();
                    let busy = self.toolbox_busy.clone();
                    std::thread::spawn(move || {
                        let res = migrate_workshop_with_junction(&primary_root, &dest_dir, |msg| {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "toolbox.progress".into(),
                                    payload: json!({
                                        "taskKind": "migration",
                                        "message": msg,
                                        "cancellable": false,
                                    }),
                                    request_id: None,
                                },
                            );
                        });
                        busy.store(false, Ordering::SeqCst);
                        match res {
                            Ok((target_ws, bytes, recycled_backup, kept_backup_path)) => {
                                send_ui(
                                    &tx,
                                    hwnd,
                                    UiCommand::PostJson {
                                        msg_type: "toolbox.migration.status".into(),
                                        payload: json!({
                                            "workshopRoot": primary_root,
                                            "isJunction": true,
                                            "linkTarget": target_ws,
                                            "totalBytes": bytes as i64,
                                        }),
                                        request_id: req.clone(),
                                    },
                                );
                                let done_msg = if recycled_backup {
                                    format!("跨盘搬家成功！已将 {} 无感迁移至 {target_ws}（原备份已在回收站）", format_byte_size(bytes as i64))
                                } else {
                                    let bak = kept_backup_path.unwrap_or_default();
                                    format!("跨盘搬家成功！已将 {} 迁移至 {target_ws}（原备份未进回收站，暂保留于 {bak}）", format_byte_size(bytes as i64))
                                };
                                send_ui(
                                    &tx,
                                    hwnd,
                                    UiCommand::PostJson {
                                        msg_type: "wallpapers.action.result".into(),
                                        payload: json!({
                                            "message": done_msg,
                                            "destination": target_ws,
                                        }),
                                        request_id: req,
                                    },
                                );
                            }
                            Err(msg) => send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "error".into(),
                                    payload: json!({ "message": msg }),
                                    request_id: req,
                                },
                            ),
                        }
                    });
                }
                UiCommand::StudioOpened {
                    request_id,
                    studio_gen,
                    wallpaper_id,
                    title,
                    session,
                    preview_url,
                    baseline_url,
                    width,
                    height,
                    has_pixels,
                } => {
                    if self.studio_gen.load(Ordering::SeqCst) != studio_gen {
                        continue;
                    }
                    self.cleanup_studio_session_keep_mem();
                    self.studio_session = Some((wallpaper_id.clone(), session.clone(), None));
                    self.post_json(
                        "wallpapers.scene-studio.opened",
                        json!({
                            "wallpaperId": wallpaper_id,
                            "title": title,
                            "manifest": session.manifest,
                            "previewUrl": preview_url,
                            "baselinePreviewUrl": baseline_url,
                            "previewWidth": width,
                            "previewHeight": height,
                            "hasPixels": has_pixels,
                        }),
                        request_id.as_deref(),
                    );
                }
                UiCommand::StudioPreviewReady {
                    request_id,
                    studio_gen,
                    wallpaper_id,
                    preview_url,
                    width,
                    height,
                    has_pixels,
                } => {
                    if self.studio_gen.load(Ordering::SeqCst) != studio_gen {
                        continue;
                    }
                    self.post_json(
                        "wallpapers.scene-studio.preview",
                        json!({
                            "wallpaperId": wallpaper_id,
                            "previewUrl": preview_url,
                            "previewWidth": width,
                            "previewHeight": height,
                            "hasPixels": has_pixels,
                        }),
                        request_id.as_deref(),
                    );
                }
                UiCommand::ApplyCacheSize(bytes) => {
                    self.post_json(
                        "app.state",
                        json!({
                            "native": true,
                            "cacheSizeBytes": bytes,
                        }),
                        None,
                    );
                }
                UiCommand::ClearCacheCompleted {
                    request_id,
                    freed_mb,
                    after_bytes,
                } => {
                    self.precomputed_meta.clear();
                    self.scene_card_clips.reset_failures();
                    self.post_json(
                        "app.state",
                        json!({
                            "native": true,
                            "customCaptionButtons": true,
                            "settings": self.settings,
                            "detectedWorkshopRoots": self.detected_roots,
                            "cpuInfo": self.cpu_info,
                            "gpuAdapters": self.gpu_adapters,
                            "activeHardwareAccelerationMode": self.active_hw_accel,
                            "cacheSizeBytes": after_bytes,
                        }),
                        request_id.as_deref(),
                    );
                    self.post_json(
                        "wallpapers.action.result",
                        json!({ "message": format!("已清理壁纸引擎缓存（释放 {freed_mb:.1} MB 空间），正在重新构建缩略图…") }),
                        request_id.as_deref(),
                    );
                    self.start_scan(request_id, false);
                }
                UiCommand::DetectWorkshopCompleted {
                    request_id,
                    detected,
                } => {
                    self.detected_roots = detected.clone();
                    if let Some(first) = detected.first() {
                        self.settings.workshop_root = Some(first.clone());
                        self.settings_saver.enqueue(self.settings.clone());
                        self.sync_watcher_roots();
                        self.post_json("settings.value", &self.settings, request_id.as_deref());
                    }
                    self.map_initial_media_roots();
                    self.post_json(
                        "app.state",
                        json!({
                            "native": true,
                            "settings": self.settings,
                            "detectedWorkshopRoots": self.detected_roots,
                        }),
                        request_id.as_deref(),
                    );
                    let msg = if let Some(first) = detected.first() {
                        format!("已自动检测到创意工坊目录：{first}")
                    } else {
                        "未在本机磁盘检测到 Wallpaper Engine 创意工坊目录，请手动选择".to_string()
                    };
                    self.post_json(
                        "wallpapers.action.result",
                        json!({ "message": msg }),
                        request_id.as_deref(),
                    );
                }
                UiCommand::SetDesktopCompleted {
                    request_id,
                    title,
                    result,
                } => match result {
                    Ok(synced) => {
                        let msg = if synced {
                            format!("已联动 Wallpaper Engine 切换壁纸：{title}")
                        } else {
                            format!("已将「{title}」设为桌面壁纸")
                        };
                        self.post_json(
                            "wallpapers.action.result",
                            json!({ "message": msg }),
                            request_id.as_deref(),
                        );
                    }
                    Err(err_msg) => {
                        self.post_json(
                            "error",
                            json!({ "message": err_msg }),
                            request_id.as_deref(),
                        );
                    }
                },
                UiCommand::LanTrustUpdated(trusted) => {
                    self.settings.localsend_trusted_peers = trusted;
                    self.settings_saver.enqueue(self.settings.clone());
                    self.post_json("localsend.status", self.localsend.status_snapshot(), None);
                }
                UiCommand::LocalWallpapersImported {
                    request_id,
                    items,
                    metas,
                    emit_import_result,
                } => {
                    let imported_root = clean_path_str(&imported_wallpapers_root());
                    self.map_media_root("imported-vault.wallpapervault", &imported_root);
                    self.precomputed_meta.extend(metas);
                    let mut payloads = Vec::with_capacity(items.len());
                    for item in &items {
                        if let Some(p) = self.build_payload_item(item) {
                            self.wallpapers.insert(item.id.clone(), item.clone());
                            payloads.push(p);
                        }
                    }
                    if !payloads.is_empty() {
                        self.sync_watcher_roots();
                        self.update_localsend_catalog();
                        self.post_json(
                            "wallpapers.item",
                            json!({ "items": payloads, "prepend": true }),
                            None,
                        );
                    }
                    if emit_import_result {
                        self.post_json(
                            "wallpapers.import-local.result",
                            json!({
                                "items": payloads,
                                "count": payloads.len(),
                            }),
                            request_id.as_deref(),
                        );
                    }
                }
                UiCommand::SceneInPlaceUpdated {
                    request_id,
                    wallpaper_id,
                    items,
                    metas,
                    message,
                    apply_desktop,
                    restored,
                } => {
                    self.live_scenes.invalidate(&wallpaper_id);
                    self.localsend.clear_runtime_caches();
                    if self.studio_session.as_ref().is_some_and(|(cid, _, _)| {
                        cid == &wallpaper_id || items.iter().any(|it| it.id == *cid)
                    }) {
                        self.close_studio_internal();
                    }
                    self.map_initial_media_roots();
                    let mut removed_ids: Vec<String> = Vec::new();
                    let mut invalidated_ids: Vec<String> = vec![wallpaper_id.clone()];
                    if let Some(first_new) = items.first() {
                        if first_new.id != wallpaper_id && self.wallpapers.remove(&wallpaper_id).is_some() {
                            self.precomputed_meta.remove(&wallpaper_id);
                            removed_ids.push(wallpaper_id.clone());
                        }
                        if !invalidated_ids.contains(&first_new.id) {
                            invalidated_ids.push(first_new.id.clone());
                        }
                        self.precomputed_meta.extend(metas);
                        let mut payloads = Vec::with_capacity(items.len());
                        for item in &items {
                            if let Some(p) = self.build_payload_item(item) {
                                self.wallpapers.insert(item.id.clone(), item.clone());
                                payloads.push(p);
                            }
                        }
                        self.update_localsend_catalog();
                        let mut ordered_items: Vec<&WallpaperItem> = self.wallpapers.values().collect();
                        ordered_items.sort_by(|a, b| {
                            a.title.to_lowercase().cmp(&b.title.to_lowercase()).then_with(|| a.id.cmp(&b.id))
                        });
                        let ordered_ids: Vec<String> = ordered_items.into_iter().map(|w| w.id.clone()).collect();
                        self.post_json(
                            "wallpapers.sync",
                            json!({
                                "upserted": payloads,
                                "removedIds": removed_ids,
                                "orderedIds": ordered_ids,
                                "addedCount": 0,
                                "removedCount": 0,
                            }),
                            None,
                        );
                    }
                    self.post_json("wallpapers.scene-live.invalidate", json!({ "ids": invalidated_ids }), None);
                    self.post_json(
                        "upscaler.status",
                        serde_json::to_value(crate::upscaler::get_upscaler_status()).unwrap_or_default(),
                        None,
                    );
                    let in_place = !restored;
                    if apply_desktop {
                        if let Some(scene_item) = items.first().cloned() {
                            self.note_manual_desktop_applied(scene_item.clone(), None);
                            let tx = self.tx.clone();
                            let hwnd = self.hwnd.0 as isize;
                            let msg = message.clone();
                            let rq = request_id.clone();
                            std::thread::spawn(move || match apply_wallpaper_item(&scene_item, None) {
                                Ok(_) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "wallpapers.action.result".into(),
                                    payload: json!({ "message": msg, "inPlaceScene": in_place, "restoredScene": restored }),
                                    request_id: rq,
                                }),
                                Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "error".into(),
                                    payload: json!({ "message": e }),
                                    request_id: rq,
                                }),
                            });
                        } else {
                            self.post_json("wallpapers.action.result", json!({ "message": message, "inPlaceScene": in_place, "restoredScene": restored }), request_id.as_deref());
                        }
                    } else {
                        self.post_json("wallpapers.action.result", json!({ "message": message, "inPlaceScene": in_place, "restoredScene": restored }), request_id.as_deref());
                    }
                }
                UiCommand::ZombiesCleaned {
                    request_id,
                    count,
                    freed,
                    cleaned_keys,
                } => {
                    if !cleaned_keys.is_empty() {
                        let deleted_ids: HashSet<String> = self
                            .wallpapers
                            .values()
                            .filter(|w| {
                                let k = crate::models::canonical_path_key(&w.workshop_directory);
                                cleaned_keys.contains(&k)
                            })
                            .map(|w| w.id.clone())
                            .collect();
                        if !deleted_ids.is_empty() {
                            self.wallpapers.retain(|id, _| !deleted_ids.contains(id));
                            for k in &cleaned_keys {
                                self.precomputed_meta.remove(k);
                            }
                            let remaining: Vec<WallpaperItem> =
                                self.wallpapers.values().cloned().collect();
                            let mut payloads = Vec::with_capacity(remaining.len());
                            let (mut img_cnt, mut vid_cnt) = (0usize, 0usize);
                            for item in &remaining {
                                if let Some(p) = self.build_payload_item(item) {
                                    if item.item_type == "video" {
                                        vid_cnt += 1;
                                    } else {
                                        img_cnt += 1;
                                    }
                                    payloads.push(p);
                                }
                            }
                            let disk_bytes = calculate_distinct_workshop_bytes(&remaining);
                            self.update_localsend_catalog();
                            self.post_json(
                                "wallpapers.deleted",
                                json!({
                                    "deletedIds": deleted_ids.into_iter().collect::<Vec<_>>(),
                                    "items": payloads,
                                    "status": format!(
                                        "解析完成 · {img_cnt} 张图片，{vid_cnt} 个视频 · 共占 {}",
                                        format_byte_size(disk_bytes)
                                    ),
                                    "detectedWorkshopRoots": self.detected_roots,
                                    "settings": self.settings,
                                }),
                                None,
                            );
                        }
                    }
                    let roots = self.all_workshop_roots();
                    let items: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                    let export_dir = self.settings.export_directory.clone();
                    let tx = self.tx.clone();
                    let hwnd = self.hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let report = crate::scanner::inspect_workshop_health(
                            &roots,
                            &items,
                            &export_dir,
                            false,
                        );
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.health.result".into(),
                                payload: serde_json::to_value(report).unwrap_or_default(),
                                request_id: None,
                            },
                        );
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "app.toast".into(),
                                payload: json!({
                                    "message": format!(
                                        "已清理 {count} 个 Steam 退订残留目录，释放 {}",
                                        format_byte_size(freed)
                                    ),
                                }),
                                request_id,
                            },
                        );
                    });
                }
                UiCommand::ApplyCloudUpdateRestart { exe_path } => {
                    crate::window::release_single_instance_mutex();
                    self.shutdown_background_tasks();
                    let _ = std::process::Command::new(&exe_path).spawn();
                    self.exiting_explicitly = true;
                    unsafe {
                        let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                UiCommand::SceneClipReady { id, path } => {
                    if let Some(clip_url) = self.try_build_media_url(&clean_path_str(&path)) {
                        self.post_json(
                            "wallpapers.scene-clip-ready",
                            json!({ "id": id, "clipUrl": clip_url }),
                            None,
                        );
                    }
                }
                UiCommand::BossCurtainImageReady => {
                    self.boss_curtain.on_decoded_image_ready();
                }
                UiCommand::BossKeyCompleted {
                    request_id,
                    entering_boss_mode,
                    hidden_window,
                    from_hotkey,
                    result,
                } => {
                    self.boss_key.busy.store(false, Ordering::SeqCst);
                    match result {
                        Ok(snap_opt) => {
                            if entering_boss_mode {
                                self.boss_key.active = true;
                                self.boss_key.snapshot = snap_opt.map(|b| *b);
                                self.boss_key.persist_state(self.self_test);
                            } else {
                                self.boss_key.clear_active_mode(self.self_test);
                            }
                            let mut val = serde_json::to_value(self.boss_key.status_snapshot(
                                self.settings.boss_key_enabled,
                                &self.settings.boss_key_shortcut,
                            ))
                            .unwrap_or_default();
                            if let Some(obj) = val.as_object_mut() {
                                if entering_boss_mode {
                                    obj.insert("justActivated".into(), json!(true));
                                    obj.insert("hiddenWindow".into(), json!(hidden_window));
                                    obj.insert(
                                        "message".into(),
                                        json!("已切换为 Windows 默认壁纸（再次触发可恢复原壁纸）"),
                                    );
                                } else {
                                    obj.insert("justRestored".into(), json!(true));
                                    obj.insert("silent".into(), json!(from_hotkey));
                                    obj.insert("message".into(), json!("已恢复之前的桌面壁纸"));
                                }
                            }
                            self.post_json("boss-key.status", val, request_id.as_deref());
                        }
                        Err(msg) => {
                            if hidden_window && !self.self_test {
                                unsafe {
                                    let _ = ShowWindow(self.hwnd, SW_SHOW);
                                }
                                self.set_window_hidden_to_tray(false);
                            }
                            let st = self.boss_key.status_snapshot(
                                self.settings.boss_key_enabled,
                                &self.settings.boss_key_shortcut,
                            );
                            self.post_json("boss-key.status", serde_json::to_value(st).unwrap_or_default(), None);
                            self.post_json("error", json!({ "message": msg }), request_id.as_deref());
                        }
                    }
                }
                UiCommand::SceneLiveChanged(key) => {
                    self.publish_live_scene(key);
                }
                UiCommand::SelfTestTimeout => {
                    if self.self_test {
                        if let Ok(out_path) = std::env::var("WALLPULL_SELFTEST_OUT") {
                            let _ = fs::write(out_path, "SELF_TEST_TIMEOUT");
                        }
                        std::process::exit(2);
                    }
                }
                UiCommand::ExitExplicit => {
                    self.exiting_explicitly = true;
                    unsafe {
                        let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }
    }

    fn handle_web_message(&mut self, raw: &str) {
        let Ok(root) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        if root.get("version").and_then(|v| v.as_i64()) != Some(1) {
            return;
        }
        let Some(msg_type) = root.get("type").and_then(|v| v.as_str()) else {
            return;
        };
        let req_id = root
            .get("requestId")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let payload = root.get("payload");

        let res: Result<(), String> = self.dispatch_web_message(msg_type, payload, req_id.as_deref());

        if let Err(err_msg) = res {
            self.post_json("error", json!({ "message": err_msg }), req_id.as_deref());
        }
    }

    fn dispatch_web_message(
        &mut self,
        msg_type: &str,
        payload: Option<&Value>,
        req_id_ref: Option<&str>,
    ) -> Result<(), String> {
        let req_id = req_id_ref.map(ToString::to_string);
        match msg_type {
            "app.ready" => {
                if self.self_test {
                    if let Ok(out_path) = std::env::var("WALLPULL_SELFTEST_OUT") {
                        let _ = fs::write(out_path, "SELF_TEST_APP_READY_OK");
                    }
                    self.exiting_explicitly = true;
                    unsafe {
                        let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    return Ok(());
                }
                let maximized = unsafe { IsZoomed(self.hwnd).as_bool() };
                let boss_status = self.boss_key.status_snapshot(
                    self.settings.boss_key_enabled,
                    &self.settings.boss_key_shortcut,
                );
                self.post_json(
                    "app.state",
                    json!({
                        "native": true,
                        "customCaptionButtons": true,
                        "settings": self.settings,
                        "detectedWorkshopRoots": self.detected_roots,
                        "cpuInfo": self.cpu_info,
                        "gpuAdapters": self.gpu_adapters,
                        "activeHardwareAccelerationMode": self.active_hw_accel,
                        "cacheSizeBytes": 0,
                        "defaultCacheDirectory": clean_path_str(&default_cache_root()),
                        "activeCacheDirectory": clean_path_str(&cache_root()),
                        "maximized": maximized,
                        "appVersion": env!("CARGO_PKG_VERSION"),
                        "ffmpegStatus": Value::Null,
                        "bossKeyStatus": boss_status,
                    }),
                    req_id.as_deref(),
                );
                // Probe FFmpeg off the UI thread so sleeping/offline drives in PATH never stall startup.
                let (ff_tx, ff_hwnd, custom_ff) = (
                    self.tx.clone(),
                    self.hwnd.0 as isize,
                    self.settings.custom_ffmpeg_path.clone(),
                );
                std::thread::spawn(move || {
                    let st = detect_ffmpeg_status(custom_ff.as_deref());
                    send_ui(
                        &ff_tx,
                        ff_hwnd,
                        UiCommand::PostJson {
                            msg_type: "ffmpeg.status".into(),
                            payload: serde_json::to_value(st).unwrap_or_default(),
                            request_id: None,
                        },
                    );
                });
                // Non-intrusive background GitHub release check (notifies only when a newer version exists).
                let (upd_tx, upd_hwnd) = (self.tx.clone(), self.hwnd.0 as isize);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(4));
                    if let Ok(info) =
                        crate::updater::fetch_latest_release(env!("CARGO_PKG_VERSION"))
                        && info.has_update
                    {
                        send_ui(
                            &upd_tx,
                            upd_hwnd,
                            UiCommand::PostJson {
                                msg_type: "app.update.info".into(),
                                payload: json!({ "info": info, "silent": true }),
                                request_id: None,
                            },
                        );
                    }
                });
                self.spawn_cache_size_refresh();
                self.focus_webview();
                Ok(())
            }
            "window.minimize" => {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                Ok(())
            }
            "window.toggle-maximize" => {
                unsafe {
                    let cmd = if IsZoomed(self.hwnd).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    };
                    let _ = ShowWindow(self.hwnd, cmd);
                }
                Ok(())
            }
            "window.close" => {
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                Ok(())
            }
            "boss-key.trigger.request" => {
                self.trigger_boss_key(false, req_id);
                Ok(())
            }
            "boss-key.suspend.request" => {
                let suspended = payload
                    .and_then(|p| p.get("suspended"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let st = self.boss_key.set_suspended(
                    self.hwnd,
                    self.self_test,
                    suspended,
                    self.settings.boss_key_enabled,
                    &self.settings.boss_key_shortcut,
                );
                self.post_json(
                    "boss-key.status",
                    serde_json::to_value(st).unwrap_or_default(),
                    req_id.as_deref(),
                );
                Ok(())
            }
            "app.restart.request" => {
                if let Ok(exe_path) = std::env::current_exe() {
                    self.notify_ui(UiCommand::ApplyCloudUpdateRestart { exe_path });
                } else {
                    self.notify_ui(UiCommand::ExitExplicit);
                }
                Ok(())
            }
            "wallpapers.scan.request" => {
                if self.self_test {
                    return Ok(());
                }
                let force = payload
                    .and_then(|p| p.get("force"))
                    .and_then(|f| f.as_bool())
                    .unwrap_or(false);
                self.start_scan(req_id.clone(), force);
                Ok(())
            }
            "wallpapers.scene-live.open.request" => {
                let p = payload.ok_or("缺少场景预览请求。")?;
                let id = read_id(Some(p)).ok_or("缺少壁纸标识。")?;
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let started = if !self.settings.enable_2d_live_render {
                    Err("2D 实时渲染已在设置中关闭。".into())
                } else if self.self_test {
                    Err("自检模式无法播放场景。".into())
                } else {
                    self.find_wallpaper(Some(&id)).and_then(|item| {
                        self.live_scenes.open(item, p, req_id.clone(), move |k| {
                            send_ui(&tx, hwnd, UiCommand::SceneLiveChanged(k));
                        })
                    })
                };
                match started {
                    Ok(k) => self.publish_live_scene(k),
                    Err(e) => self.post_json(
                        "wallpapers.scene-live.result",
                        json!({ "id": id, "lease": p["lease"], "status": "error", "message": e }),
                        req_id.as_deref(),
                    ),
                }
                Ok(())
            }
            "wallpapers.scene-live.resize.request" => {
                self.live_scenes.resize(payload.ok_or("缺少场景预览尺寸。")?)
            }
            "wallpapers.scene-live.pointer.request" => {
                self.live_scenes.pointer(payload.ok_or("缺少场景预览指针位置。")?)
            }
            "wallpapers.scene-live.close.request" => {
                self.live_scenes.close(payload.ok_or("缺少场景预览标识。")?)
            }
            "wallpapers.scene.record-video" => {
                let id = payload
                    .and_then(|p| p.get("id"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "缺少壁纸 ID。".to_string())?;
                let item = self
                    .wallpapers
                    .get(id)
                    .cloned()
                    .ok_or_else(|| "找不到该 2D 场景壁纸。".to_string())?;
                if !crate::live_scene::is_runnable_scene_project(&item) {
                    return Err("该壁纸不是可实时渲染的 2D 动态场景，无法录制动态视频。".to_string());
                }
                let destination = payload
                    .and_then(|p| p.get("destination"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("save-as")
                    .to_string();
                let peer_for_ipad = if destination == "send-ipad" {
                    let fp = payload.and_then(|p| p.get("peerFingerprint")).and_then(|v| v.as_str());
                    let Some(peer) = self.localsend.find_peer(fp) else {
                        self.localsend.refresh_discovery();
                        return Err("未在局域网发现已打开的 WallPull iPad 设备，请先打开 iPad 端或改选导出到本机。".to_string());
                    };
                    Some(peer)
                } else {
                    None
                };
                if self
                    .toolbox_busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("当前有其他后台批处理任务正在进行中，请稍候。".to_string());
                }
                self.toolbox_cancel.store(false, Ordering::SeqCst);
                let busy = self.toolbox_busy.clone();
                let cancel = self.toolbox_cancel.clone();
                let opts = SceneRecordOptions {
                    duration_secs: payload
                        .and_then(|p| p.get("durationSecs"))
                        .and_then(Value::as_u64)
                        .unwrap_or(8) as u32,
                    fps: payload
                        .and_then(|p| p.get("fps"))
                        .and_then(Value::as_u64)
                        .unwrap_or(60) as u32,
                    resolution: payload
                        .and_then(|p| p.get("resolution"))
                        .and_then(Value::as_str)
                        .unwrap_or("1080p")
                        .to_string(),
                    include_audio: payload
                        .and_then(|p| p.get("includeAudio"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                };
                let export_dir = self.settings.export_directory.clone();
                let use_hw = self.active_hw_accel == "gpu";
                let ls = self.localsend.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    struct BusyReset(Arc<AtomicBool>);
                    impl Drop for BusyReset {
                        fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
                    }
                    let _busy_guard = BusyReset(busy);
                    let out_path = if destination == "save-as" {
                        let Some(chosen) = pick_save_mp4_path(&format!("{} ({}fps)", item.title, opts.fps), &export_dir) else {
                            send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "toolbox.idle".into(), payload: json!({}), request_id: rq });
                            return;
                        };
                        chosen
                    } else {
                        let safe = get_safe_file_name(&format!("{}-{}fps", item.title, opts.fps), "scene-live");
                        cache_root().join("scene_recordings").join(format!("{safe}.mp4"))
                    };
                    let rec = record_scene_to_video(&item, &opts, &out_path, &cancel, |p| {
                        send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "toolbox.progress".into(), payload: serde_json::to_value(p).unwrap_or_default(), request_id: None });
                    });
                    match rec {
                        Ok((w, h, bytes)) => {
                            if destination == "import-library" {
                                match import_local_wallpaper_file(&out_path) {
                                    Ok((dir, _)) => {
                                        let _ = fs::remove_file(&out_path);
                                        let scanned = scan_single_imported_dir(&dir, use_hw);
                                        let metas = compute_items_meta(&scanned, &export_dir);
                                        send_ui(&tx, hwnd, UiCommand::LocalWallpapersImported { request_id: None, items: scanned, metas, emit_import_result: false });
                                        let msg = format!("已录制 {w}×{h} {}fps 动态视频并收入本机壁纸库（{}）", opts.fps, format_byte_size(bytes as i64));
                                        send_ui(&tx, hwnd, UiCommand::PostJson {
                                            msg_type: "wallpapers.scene.record-video.result".into(),
                                            payload: json!({
                                                "wallpaperId": item.id, "title": item.title, "width": w, "height": h,
                                                "fps": opts.fps, "fileSize": bytes, "destination": "import-library",
                                                "outputPath": dir.to_string_lossy(), "message": msg,
                                            }),
                                            request_id: rq.clone(),
                                        });
                                        send_ui(&tx, hwnd, UiCommand::PostJson {
                                            msg_type: "wallpapers.action.result".into(),
                                            payload: json!({ "message": msg, "destination": dir.to_string_lossy() }),
                                            request_id: rq,
                                        });
                                    }
                                    Err(err) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": err }), request_id: rq }),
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
                                let (tx_p, hwnd_p) = (tx.clone(), hwnd);
                                let send_res = ls.send_files_to_peer_with_progress(&peer, &[transfer_file], move |p: SendProgressInfo| {
                                    send_ui(&tx_p, hwnd_p, UiCommand::PostJson { msg_type: "localsend.progress".into(), payload: serde_json::to_value(p).unwrap_or_default(), request_id: None });
                                });
                                send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "localsend.progress".into(), payload: Value::Null, request_id: None });
                                let _ = fs::remove_file(&out_path);
                                match send_res {
                                    Ok(_) => {
                                        let msg = format!("已录制 {w}×{h} {}fps 动态视频并推送到 {}", opts.fps, peer.alias);
                                        send_ui(&tx, hwnd, UiCommand::PostJson {
                                            msg_type: "wallpapers.scene.record-video.result".into(),
                                            payload: json!({
                                                "wallpaperId": item.id, "title": item.title, "width": w, "height": h,
                                                "fps": opts.fps, "fileSize": bytes, "destination": "send-ipad",
                                                "peerAlias": peer.alias, "message": msg,
                                            }),
                                            request_id: rq.clone(),
                                        });
                                        send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "wallpapers.action.result".into(), payload: json!({ "message": msg }), request_id: rq });
                                    }
                                    Err(SendTransferError::PairingRequired) => {
                                        send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": format!("设备「{}」尚未完成配对，请先在局域网传图完成配对后再直传动态场景。", peer.alias) }), request_id: rq });
                                    }
                                    Err(SendTransferError::Message(m)) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": m }), request_id: rq }),
                                }
                            } else {
                                let msg = format!("动态场景视频已保存：{w}×{h} {}fps（{}）", opts.fps, format_byte_size(bytes as i64));
                                send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "wallpapers.scene.record-video.result".into(),
                                    payload: json!({
                                        "wallpaperId": item.id, "title": item.title, "width": w, "height": h,
                                        "fps": opts.fps, "fileSize": bytes, "destination": "save-as",
                                        "outputPath": out_path.to_string_lossy(), "message": msg,
                                    }),
                                    request_id: rq.clone(),
                                });
                                send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "wallpapers.action.result".into(),
                                    payload: json!({ "message": msg, "destination": out_path.to_string_lossy() }),
                                    request_id: rq,
                                });
                            }
                        }
                        Err(m) if m == CANCELLED_ERR => {
                            if destination != "save-as" { let _ = fs::remove_file(&out_path); }
                            send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "toolbox.cancelled".into(), payload: json!({ "message": "已停止 2D 场景视频录制" }), request_id: rq });
                        }
                        Err(m) => {
                            if destination != "save-as" { let _ = fs::remove_file(&out_path); }
                            send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": m }), request_id: rq });
                        }
                    }
                });
                Ok(())
            }
            "upscaler.status.request" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    send_ui(&tx, hwnd, UiCommand::PostJson {
                        msg_type: "upscaler.status".into(),
                        payload: serde_json::to_value(crate::upscaler::get_upscaler_status()).unwrap_or_default(),
                        request_id: rq,
                    });
                });
                Ok(())
            }
            "upscaler.open-dir.request" => {
                let d = crate::upscaler::upscaler_root();
                fs::create_dir_all(&d).map_err(|e| format!("创建超分模型目录失败：{e}"))?;
                open_explorer_path(&d.to_string_lossy())
            }
            "upscaler.import-custom.request" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || match crate::upscaler::import_custom_upscaler_models() {
                    Ok((n, status)) => {
                        send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "upscaler.status".into(),
                            payload: serde_json::to_value(status).unwrap_or_default(),
                            request_id: rq,
                        });
                        if n > 0 {
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "app.toast".into(),
                                payload: json!({ "message": format!("已导入 {n} 个自定义超分模型文件") }),
                                request_id: None,
                            });
                        }
                    }
                    Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson {
                        msg_type: "error".into(),
                        payload: json!({ "message": e }),
                        request_id: rq,
                    }),
                });
                Ok(())
            }
            "upscaler.download.request" => {
                let targets: Vec<String> = payload
                    .and_then(|p| p.get("targets"))
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                if targets.is_empty() {
                    self.post_json("upscaler.download.error", json!({ "message": "请先选择要下载的超分引擎或模型。" }), req_id.as_deref());
                    return Ok(());
                }
                if self.upscaler_dl_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                    self.post_json("upscaler.download.error", json!({ "message": "正在下载超分引擎/模型，请等待当前任务完成或先取消。" }), req_id.as_deref());
                    return Ok(());
                }
                self.upscaler_dl_cancel.store(false, Ordering::SeqCst);
                let (busy, cancel, tx, hwnd, rq) = (
                    self.upscaler_dl_busy.clone(),
                    self.upscaler_dl_cancel.clone(),
                    self.tx.clone(),
                    self.hwnd.0 as isize,
                    req_id.clone(),
                );
                std::thread::spawn(move || {
                    struct BusyReset(Arc<AtomicBool>);
                    impl Drop for BusyReset {
                        fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
                    }
                    let _busy_guard = BusyReset(busy);
                    let res = crate::upscaler::download_upscaler_targets(&targets, &cancel, |p| {
                        send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "upscaler.download.progress".into(),
                            payload: serde_json::to_value(p).unwrap_or_default(),
                            request_id: None,
                        });
                    });
                    match res {
                        Ok(status) => send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "upscaler.download.result".into(),
                            payload: json!({ "status": status }),
                            request_id: rq,
                        }),
                        Err(m) if m == CANCELLED_ERR => send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "upscaler.download.cancelled".into(),
                            payload: json!({ "message": "已取消模型下载" }),
                            request_id: rq,
                        }),
                        Err(m) => send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "upscaler.download.error".into(),
                            payload: json!({ "message": m }),
                            request_id: rq,
                        }),
                    }
                });
                Ok(())
            }
            "upscaler.download.cancel" => {
                if self.upscaler_dl_busy.load(Ordering::SeqCst) {
                    self.upscaler_dl_cancel.store(true, Ordering::SeqCst);
                }
                Ok(())
            }
            "upscaler.run.request" => {
                let id = payload
                    .and_then(|p| p.get("id"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| "缺少壁纸 ID。".to_string())?;
                let item = self.wallpapers.get(id).cloned().ok_or_else(|| "找不到该壁纸。".to_string())?;
                let asset_idx = payload.and_then(|p| p.get("assetIndex")).and_then(Value::as_u64).map(|v| v as usize);
                let is_video = item.item_type == "video";
                let default_model = if is_video { "video2x:anime4k-fast" } else { "vulkan:realcugan-pro" };
                let model_id = payload.and_then(|p| p.get("modelId")).and_then(Value::as_str).unwrap_or(default_model).to_string();
                let scale = payload.and_then(|p| p.get("scale")).and_then(Value::as_u64).unwrap_or(if is_video { 2 } else { 4 }) as u32;
                let denoise = payload.and_then(|p| p.get("denoise")).and_then(Value::as_i64).unwrap_or(if is_video { 0 } else { -1 }) as i32;

                let upscaled_dir = cache_root().join("upscaled");
                let _ = fs::create_dir_all(&upscaled_dir);
                self.map_media_root("upscaled.wallpapervault", &upscaled_dir.to_string_lossy());

                if is_video {
                    if self.toolbox_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                        return Err("当前有其他后台批处理任务正在进行中，请稍候。".to_string());
                    }
                    self.toolbox_cancel.store(false, Ordering::SeqCst);
                    let (busy, cancel, tx, hwnd, rq) = (
                        self.toolbox_busy.clone(),
                        self.toolbox_cancel.clone(),
                        self.tx.clone(),
                        self.hwnd.0 as isize,
                        req_id.clone(),
                    );
                    std::thread::spawn(move || {
                        struct BusyReset(Arc<AtomicBool>);
                        impl Drop for BusyReset {
                            fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
                        }
                        let _busy_guard = BusyReset(busy);
                        if !item.workshop_directory.is_empty() && (!Path::new(&item.source_path).is_file() || asset_idx.is_some_and(|i| i > 0)) {
                            crate::pkg::ensure_wallpaper_materialized(&item);
                        }
                        let src_path = PathBuf::from(resolve_wallpaper_asset_path(&item, asset_idx));
                        if !src_path.is_file() {
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": "找不到可超分修复的视频源文件。" }),
                                request_id: rq,
                            });
                            return;
                        }
                        let res = crate::upscaler::run_ai_video_upscale(&src_path, &model_id, scale, denoise, &cancel, |p| {
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "toolbox.progress".into(),
                                payload: serde_json::to_value(p).unwrap_or_default(),
                                request_id: None,
                            });
                        });
                        match res {
                            Ok(info) => {
                                let preview_url = format!("https://upscaled.wallpapervault/{}", encode_url_path(&info.cache_rel));
                                let before_frame_url = info.before_frame_rel.as_deref()
                                    .map(|r| format!("https://upscaled.wallpapervault/{}", encode_url_path(r)));
                                let after_frame_url = info.after_frame_rel.as_deref()
                                    .map(|r| format!("https://upscaled.wallpapervault/{}", encode_url_path(r)));
                                send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "upscaler.run.result".into(),
                                    payload: json!({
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
                                    }),
                                    request_id: rq,
                                });
                            }
                            Err(m) if m == CANCELLED_ERR => send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "toolbox.cancelled".into(),
                                payload: json!({ "message": "已停止视频 AI 超分" }),
                                request_id: rq,
                            }),
                            Err(m) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": m }),
                                request_id: rq,
                            }),
                        }
                    });
                    return Ok(());
                }

                let is_live_scene_target = asset_idx.is_none() && crate::live_scene::is_runnable_scene_project(&item);
                let is_scene_wallpaper = asset_idx.is_none() && item.original_type.eq_ignore_ascii_case("scene");
                let scene_mode = payload.and_then(|p| p.get("sceneMode")).and_then(Value::as_str).unwrap_or("snapshot");
                let has_scene_pkg = is_scene_wallpaper && Path::new(&item.workshop_directory).join("scene.pkg").is_file();

                if has_scene_pkg && scene_mode == "scene-layers" {
                    let fallback_orig_url = self.try_build_media_url(&item.preview_path);
                    if self.toolbox_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                        return Err("当前有其他后台批处理任务正在进行中，请稍候。".to_string());
                    }
                    self.toolbox_cancel.store(false, Ordering::SeqCst);
                    let (busy, cancel, tx, hwnd, rq) = (
                        self.toolbox_busy.clone(),
                        self.toolbox_cancel.clone(),
                        self.tx.clone(),
                        self.hwnd.0 as isize,
                        req_id.clone(),
                    );
                    std::thread::spawn(move || {
                        struct BusyReset(Arc<AtomicBool>);
                        impl Drop for BusyReset {
                            fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
                        }
                        let _busy_guard = BusyReset(busy);
                        let res = crate::upscaler::run_ai_scene_upscale(&item, &model_id, scale, denoise, &cancel, |p| {
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "toolbox.progress".into(),
                                payload: serde_json::to_value(p).unwrap_or_default(),
                                request_id: None,
                            });
                        });
                        match res {
                            Ok(info) => {
                                let before_url = info.before_frame_rel.as_deref()
                                    .map(|r| format!("https://upscaled.wallpapervault/{}", encode_url_path(r)))
                                    .or(fallback_orig_url.clone());
                                let after_url = info.after_frame_rel.as_deref()
                                    .map(|r| format!("https://upscaled.wallpapervault/{}", encode_url_path(r)))
                                    .or(fallback_orig_url);
                                send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "upscaler.run.result".into(),
                                    payload: json!({
                                        "wallpaperId": item.id,
                                        "outputPath": info.stage_dir,
                                        "previewUrl": after_url,
                                        "origPreviewUrl": before_url,
                                        "isVideo": false,
                                        "isScene": true,
                                        "upscaledLayers": info.upscaled_layers,
                                        "skippedLayers": info.skipped_layers,
                                        "width": info.width,
                                        "height": info.height,
                                        "origWidth": info.orig_width,
                                        "origHeight": info.orig_height,
                                        "fileSize": info.pkg_size,
                                        "elapsedMs": info.elapsed_ms,
                                        "engineLabel": info.engine_label,
                                        "modelName": info.model_name,
                                    }),
                                    request_id: rq,
                                });
                            }
                            Err(m) if m == CANCELLED_ERR => send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "toolbox.cancelled".into(),
                                payload: json!({ "message": "已停止 2D 逐层超分" }),
                                request_id: rq,
                            }),
                            Err(m) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": m }),
                                request_id: rq,
                            }),
                        }
                    });
                    return Ok(());
                }

                let resolved_hint = resolve_wallpaper_asset_path(&item, asset_idx);
                let live_poster = is_scene_wallpaper
                    .then(|| crate::live_scene::existing_scene_live_poster(&item.workshop_id, Path::new(&item.workshop_directory)))
                    .flatten();
                let hint_src = if let Some(ref lp) = live_poster && Path::new(lp).is_file() {
                    PathBuf::from(lp)
                } else if is_scene_wallpaper && !item.preview_path.is_empty() && Path::new(&item.preview_path).is_file() {
                    PathBuf::from(&item.preview_path)
                } else if !resolved_hint.is_empty() {
                    PathBuf::from(&resolved_hint)
                } else {
                    PathBuf::from(&item.preview_path)
                };
                let can_materialize_in_worker = !item.workshop_directory.is_empty() && Path::new(&item.workshop_directory).join("scene.pkg").is_file();
                if !is_live_scene_target && !can_materialize_in_worker && !hint_src.is_file() {
                    return Err("找不到可超分修复的图片文件。".to_string());
                }
                let fallback_orig_url = self.try_build_media_url(&hint_src.to_string_lossy());
                if self.toolbox_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                    return Err("当前有其他后台批处理任务正在进行中，请稍候。".to_string());
                }
                self.toolbox_cancel.store(false, Ordering::SeqCst);
                let (busy, cancel, tx, hwnd, rq) = (
                    self.toolbox_busy.clone(),
                    self.toolbox_cancel.clone(),
                    self.tx.clone(),
                    self.hwnd.0 as isize,
                    req_id.clone(),
                );
                std::thread::spawn(move || {
                    struct BusyReset(Arc<AtomicBool>);
                    impl Drop for BusyReset {
                        fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
                    }
                    let _busy_guard = BusyReset(busy);
                    if !is_live_scene_target && !item.workshop_directory.is_empty() && !hint_src.is_file() {
                        crate::pkg::ensure_wallpaper_materialized(&item);
                    }
                    let resolved = resolve_wallpaper_asset_path(&item, asset_idx);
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
                        send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "error".into(),
                            payload: json!({ "message": "找不到可超分修复的图片文件。" }),
                            request_id: rq,
                        });
                        return;
                    }
                    let mut orig_preview_url = fallback_orig_url;
                    let mut snap_to_clean_on_err: Option<PathBuf> = None;
                    let src_path = if is_live_scene_target {
                        send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "toolbox.progress".into(),
                            payload: serde_json::to_value(crate::models::ToolboxProgressPayload {
                                task_kind: "upscale".into(),
                                message: "正在合成 2D 动态场景高清帧…".into(),
                                current_index: 0, total_count: 100,
                                file_percent: Some(2.0), overall_percent: Some(2.0),
                                saved_bytes: None, eta_seconds: None, cancellable: true,
                            }).unwrap_or_default(),
                            request_id: None,
                        });
                        let snap_name = format!(
                            ".scene_src_{}_{}.png",
                            get_safe_file_name(&item.workshop_id, "scene"),
                            SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
                        );
                        let snap_path = upscaled_dir.join(&snap_name);
                        match capture_scene_snapshot_png(&item, 2560, 2560, &snap_path, &cancel) {
                            Ok(_) => {
                                orig_preview_url = Some(format!("https://upscaled.wallpapervault/{}", encode_url_path(&snap_name)));
                                snap_to_clean_on_err = Some(snap_path.clone());
                                snap_path
                            }
                            Err(e) if e == CANCELLED_ERR => {
                                let _ = fs::remove_file(&snap_path);
                                send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "toolbox.cancelled".into(),
                                    payload: json!({ "message": "已停止 AI 超分修复" }),
                                    request_id: rq,
                                });
                                return;
                            }
                            Err(_) => {
                                let _ = fs::remove_file(&snap_path);
                                fallback_src
                            }
                        }
                    } else {
                        fallback_src
                    };
                    let res = crate::upscaler::run_ai_upscale(&src_path, &model_id, scale, denoise, &cancel, |p| {
                        send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "toolbox.progress".into(),
                            payload: serde_json::to_value(p).unwrap_or_default(),
                            request_id: None,
                        });
                    });
                    match res {
                        Ok(info) => {
                            let preview_url = format!("https://upscaled.wallpapervault/{}", encode_url_path(&info.cache_rel));
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "upscaler.run.result".into(),
                                payload: json!({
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
                                }),
                                request_id: rq,
                            });
                        }
                        Err(m) if m == CANCELLED_ERR => {
                            if let Some(p) = snap_to_clean_on_err { let _ = fs::remove_file(p); }
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "toolbox.cancelled".into(),
                                payload: json!({ "message": "已停止 AI 超分修复" }),
                                request_id: rq,
                            });
                        }
                        Err(m) => {
                            if let Some(p) = snap_to_clean_on_err { let _ = fs::remove_file(p); }
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": m }),
                                request_id: rq,
                            });
                        }
                    }
                });
                Ok(())
            }
            "upscaler.restore-scene.request" => {
                let id = payload.and_then(|p| p.get("id")).and_then(Value::as_str).ok_or_else(|| "缺少壁纸 ID。".to_string())?;
                let orig_item = self.wallpapers.get(id).cloned().ok_or_else(|| "找不到该 2D 壁纸。".to_string())?;
                self.live_scenes.invalidate(&orig_item.id);
                let (export_dir, use_hw, tx, hwnd, rq) = (
                    self.settings.export_directory.clone(),
                    self.active_hw_accel == "gpu",
                    self.tx.clone(),
                    self.hwnd.0 as isize,
                    req_id.clone(),
                );
                std::thread::spawn(move || match restore_scene_pkg_backup(&orig_item, &export_dir) {
                    Ok(ws_dir) => send_scene_in_place_updated(
                        &tx, hwnd, &ws_dir, use_hw, &export_dir, rq, orig_item.id,
                        format!("已将「{}」无损还原为原版 2D 场景包", orig_item.title), false, true,
                    ),
                    Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson {
                        msg_type: "error".into(),
                        payload: json!({ "message": e }),
                        request_id: rq,
                    }),
                });
                Ok(())
            }
            "upscaler.save-result.request" => {
                let raw_out = payload.and_then(|p| p.get("outputPath")).and_then(Value::as_str).ok_or_else(|| "缺少超分结果路径。".to_string())?;
                let out_path = validate_upscaled_output_path(raw_out, &cache_root().join("upscaled"))?;
                let mode = payload.and_then(|p| p.get("mode")).and_then(Value::as_str).unwrap_or("save-as").to_string();
                let title = payload.and_then(|p| p.get("title")).and_then(Value::as_str).unwrap_or("壁纸超分").to_string();
                let existing_scene_item = payload
                    .and_then(|p| p.get("id"))
                    .and_then(Value::as_str)
                    .and_then(|id| self.wallpapers.get(id))
                    .filter(|w| w.original_type.eq_ignore_ascii_case("scene"))
                    .cloned();
                let is_scene_dir = out_path.is_dir() && out_path.join("scene.pkg").is_file();
                if is_scene_dir
                    && matches!(mode.as_str(), "replace-in-place" | "set-desktop")
                    && let Some(ref s_item) = existing_scene_item
                {
                    self.live_scenes.invalidate(&s_item.id);
                }
                let is_video = !is_scene_dir && out_path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
                let ext = if is_video { "mp4" } else { "png" };
                let (export_dir, use_hw, tx, hwnd, rq) = (
                    self.settings.export_directory.clone(),
                    self.active_hw_accel == "gpu",
                    self.tx.clone(),
                    self.hwnd.0 as isize,
                    req_id.clone(),
                );
                std::thread::spawn(move || {
                    if is_scene_dir {
                        match mode.as_str() {
                            "open-folder" => {
                                if let Err(e) = open_explorer_path(&out_path.join("scene.pkg").to_string_lossy()) {
                                    send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq });
                                }
                            }
                            "replace-in-place" => {
                                let Some(orig_item) = existing_scene_item else {
                                    send_ui(&tx, hwnd, UiCommand::PostJson {
                                        msg_type: "error".into(),
                                        payload: json!({ "message": "找不到要原地升级的原 2D 壁纸，请使用「另存为新壁纸」。" }),
                                        request_id: rq,
                                    });
                                    return;
                                };
                                match upgrade_scene_pkg_in_place(&orig_item, &out_path, &export_dir) {
                                    Ok(ws_dir) => send_scene_in_place_updated(
                                        &tx, hwnd, &ws_dir, use_hw, &export_dir, rq, orig_item.id,
                                        format!("已原地升级「{}」（原版已自动无损备份，Wallpaper Engine 同步生效）", orig_item.title), false, false,
                                    ),
                                    Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
                                }
                            }
                            "import-library" => match import_local_scene_directory(&out_path, &title) {
                                Ok((dir, imported_title)) => {
                                    let scanned = scan_single_imported_dir(&dir, use_hw);
                                    let metas = compute_items_meta(&scanned, &export_dir);
                                    send_ui(&tx, hwnd, UiCommand::LocalWallpapersImported { request_id: None, items: scanned, metas, emit_import_result: false });
                                    send_ui(&tx, hwnd, UiCommand::PostJson {
                                        msg_type: "wallpapers.action.result".into(),
                                        payload: json!({ "message": format!("已将「{imported_title}」作为独立副本收入壁纸库"), "destination": dir.to_string_lossy() }),
                                        request_id: rq,
                                    });
                                }
                                Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
                            },
                            "set-desktop" => {
                                if let Some(orig_item) = existing_scene_item {
                                    match upgrade_scene_pkg_in_place(&orig_item, &out_path, &export_dir) {
                                        Ok(ws_dir) => send_scene_in_place_updated(
                                            &tx, hwnd, &ws_dir, use_hw, &export_dir, rq, orig_item.id,
                                            format!("已升级「{}」并设为 2D 动态桌面（原版已自动备份）", orig_item.title), true, false,
                                        ),
                                        Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
                                    }
                                } else {
                                    match import_local_scene_directory(&out_path, &title) {
                                        Ok((dir, imported_title)) => {
                                            let scanned = scan_single_imported_dir(&dir, use_hw);
                                            let first_item = scanned.first().cloned();
                                            let metas = compute_items_meta(&scanned, &export_dir);
                                            send_ui(&tx, hwnd, UiCommand::LocalWallpapersImported { request_id: None, items: scanned, metas, emit_import_result: false });
                                            if let Some(scene_item) = first_item {
                                                match apply_wallpaper_item(&scene_item, None) {
                                                    Ok(_) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                                        msg_type: "app.toast".into(),
                                                        payload: json!({ "message": format!("已将「{imported_title}」收入壁纸库并设为 2D 动态桌面") }),
                                                        request_id: rq,
                                                    }),
                                                    Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
                                                }
                                            } else {
                                                send_ui(&tx, hwnd, UiCommand::PostJson {
                                                    msg_type: "error".into(),
                                                    payload: json!({ "message": "已收入壁纸库，但未能初始化该 2D 动态场景项。" }),
                                                    request_id: rq,
                                                });
                                            }
                                        }
                                        Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
                                    }
                                }
                            }
                            _ => {
                                let mut dlg = rfd::FileDialog::new().set_title("选择导出 2D 超分动态场景包的目录");
                                let exp = Path::new(&export_dir);
                                if exp.is_dir() { dlg = dlg.set_directory(exp); }
                                if let Some(dest_parent) = dlg.pick_folder() {
                                    match export_scene_directory_to(&out_path, &dest_parent, &format!("{title} (2D超分)")) {
                                        Ok(dest_dir) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                            msg_type: "wallpapers.action.result".into(),
                                            payload: json!({ "message": "2D 超分动态场景包已保存", "destination": dest_dir.to_string_lossy() }),
                                            request_id: rq,
                                        }),
                                        Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                            msg_type: "error".into(),
                                            payload: json!({ "message": format!("保存 2D 场景包失败：{e}") }),
                                            request_id: rq,
                                        }),
                                    }
                                }
                            }
                        }
                        return;
                    }
                    match mode.as_str() {
                        "open-folder" => {
                            if let Err(e) = open_explorer_path(&out_path.to_string_lossy()) {
                                send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq });
                            }
                        }
                        "copy" => match copy_media_to_clipboard(&out_path, !is_video) {
                            Ok(()) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "app.toast".into(),
                                payload: json!({ "message": if is_video { "已复制超分视频文件到剪贴板" } else { "已复制 4K 超分高清图到剪贴板" } }),
                                request_id: rq,
                            }),
                            Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
                        },
                        "set-desktop" => {
                            let desk_dir = crate::settings::local_app_data_root().join("AppliedDesktop");
                            let _ = fs::create_dir_all(&desk_dir);
                            if let Ok(rd) = fs::read_dir(&desk_dir) {
                                for e in rd.flatten() {
                                    if e.file_name().to_str().is_some_and(|n| n.starts_with("upscaled-desktop-")) {
                                        let _ = fs::remove_file(e.path());
                                    }
                                }
                            }
                            let stamp = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
                            let persistent_path = desk_dir.join(format!("upscaled-desktop-{stamp}.png"));
                            let target_img = if fs::copy(&out_path, &persistent_path).is_ok() { persistent_path } else { out_path.clone() };
                            match apply_custom_image(&target_img, &format!("{title} (AI 超分)")) {
                                Ok(_) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                    msg_type: "app.toast".into(),
                                    payload: json!({ "message": "已将 AI 超分高清壁纸设为桌面" }),
                                    request_id: rq,
                                }),
                                Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
                            }
                        }
                        "import-library" => {
                            let safe = get_safe_file_name(&format!("{title} (AI超分)"), "upscaled");
                            let stamp = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
                            let stage_dir = cache_root().join("upscaled").join(format!(".import-stage-{stamp}-{}", std::process::id()));
                            let src_to_import = if fs::create_dir_all(&stage_dir).is_ok() {
                                let named = stage_dir.join(format!("{safe}.{ext}"));
                                if fs::copy(&out_path, &named).is_ok() { named } else { out_path.clone() }
                            } else {
                                out_path.clone()
                            };
                            let res = import_local_wallpaper_file(&src_to_import);
                            let _ = fs::remove_dir_all(&stage_dir);
                            match res {
                                Ok((dir, _)) => {
                                    let scanned = scan_single_imported_dir(&dir, use_hw);
                                    let metas = compute_items_meta(&scanned, &export_dir);
                                    send_ui(&tx, hwnd, UiCommand::LocalWallpapersImported { request_id: None, items: scanned, metas, emit_import_result: false });
                                    send_ui(&tx, hwnd, UiCommand::PostJson {
                                        msg_type: "wallpapers.action.result".into(),
                                        payload: json!({ "message": format!("已将「{title}」超分高清版收入本机壁纸库"), "destination": dir.to_string_lossy() }),
                                        request_id: rq,
                                    });
                                }
                                Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson { msg_type: "error".into(), payload: json!({ "message": e }), request_id: rq }),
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
                                    Ok(_) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                        msg_type: "wallpapers.action.result".into(),
                                        payload: json!({
                                            "message": if is_video { "AI 超分高清视频已保存" } else { "AI 超分高清图已保存" },
                                            "destination": final_dest.to_string_lossy(),
                                        }),
                                        request_id: rq,
                                    }),
                                    Err(e) => send_ui(&tx, hwnd, UiCommand::PostJson {
                                        msg_type: "error".into(),
                                        payload: json!({ "message": format!("保存超分文件失败：{e}") }),
                                        request_id: rq,
                                    }),
                                }
                            }
                        }
                    }
                });
                Ok(())
            }
            "wallpapers.open-folder.request" => {
                let id = read_id(payload);
                self.find_wallpaper(id.as_deref())
                    .and_then(|w| open_wallpaper_folder(Path::new(&w.source_path)))
                    .map(|_| {
                        self.post_json(
                            "wallpapers.action.result",
                            json!({ "message": "已在资源管理器中定位解析后的原文件" }),
                            req_id.as_deref(),
                        );
                    })
            }
            "wallpapers.open-workshop.request" => {
                let id = read_id(payload);
                self.find_wallpaper(id.as_deref())
                    .and_then(|w| open_steam_workshop_page(&w.workshop_id))
                    .map(|_| {
                        self.post_json(
                            "wallpapers.action.result",
                            json!({ "message": "已在 Steam 打开创意工坊详情页" }),
                            req_id.as_deref(),
                        );
                    })
            }
            "wallpapers.copy.request" => {
                let id = read_id(payload);
                let idx = payload
                    .and_then(|p| p.get("assetIndex"))
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize);
                let w = self.find_wallpaper(id.as_deref())?;
                let target = resolve_wallpaper_asset_path(&w, idx);
                let is_img = w.item_type == "image";
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || match copy_media_to_clipboard(Path::new(&target), is_img) {
                    Ok(()) => send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "wallpapers.action.result".into(),
                            payload: json!({
                                "message": if is_img {
                                    "已复制原图到剪贴板，可直接 Ctrl+V 发送"
                                } else {
                                    "已复制原视频到剪贴板，可直接 Ctrl+V 发送"
                                }
                            }),
                            request_id: rq,
                        },
                    ),
                    Err(msg) => send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "error".into(),
                            payload: json!({ "message": msg }),
                            request_id: rq,
                        },
                    ),
                });
                Ok(())
            }
            "wallpapers.set-desktop.request" => {
                let id = read_id(payload);
                let idx = payload
                    .and_then(|p| p.get("assetIndex"))
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize);
                let w = self.find_wallpaper(id.as_deref())?;
                self.note_manual_desktop_applied(w.clone(), idx);
                let title = self
                    .settings
                    .custom_titles
                    .get(&w.id)
                    .cloned()
                    .unwrap_or_else(|| w.title.clone());
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let result = apply_wallpaper_item(&w, idx);
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::SetDesktopCompleted {
                            request_id: rq,
                            title,
                            result,
                        },
                    );
                });
                Ok(())
            }
            "wallpapers.export.request" => {
                let ids = read_ids(payload);
                let fmt = payload
                    .and_then(|p| p.get("format"))
                    .and_then(|f| f.as_str())
                    .map(ToString::to_string);
                let asset_idx = payload
                    .and_then(|p| p.get("assetIndex"))
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize);
                let dest = PathBuf::from(&self.settings.export_directory);
                self.start_export_job(ids, dest, fmt, asset_idx, req_id)?;
                Ok(())
            }
            "wallpapers.export-as.request" => {
                let ids = read_ids(payload);
                let fmt = payload
                    .and_then(|p| p.get("format"))
                    .and_then(|f| f.as_str())
                    .map(ToString::to_string);
                let asset_idx = payload
                    .and_then(|p| p.get("assetIndex"))
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize);
                self.notify_ui(UiCommand::ExportWithPicker {
                    request_id: req_id.clone(),
                    ids,
                    format: fmt,
                    asset_index: asset_idx,
                });
                Ok(())
            }
            "wallpapers.export-audio.request" => {
                let id = read_id(payload);
                let track_idx = payload
                    .and_then(|p| p.get("trackIndex"))
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize);
                let w = self.find_wallpaper(id.as_deref())?;
                let export_dir = self.settings.export_directory.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let audio_dest = Path::new(&export_dir)
                    .join("音频")
                    .to_string_lossy()
                    .into_owned();
                std::thread::spawn(move || match export_wallpaper_audio(&w, track_idx, &export_dir) {
                    Ok((count, last_name)) => {
                        let msg = if count == 1 {
                            format!("已导出原声音乐：{}", last_name.unwrap_or_default())
                        } else {
                            format!("已导出 {count} 首壁纸原声到 音频 文件夹")
                        };
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.action.result".into(),
                                payload: json!({ "message": msg, "destination": audio_dest }),
                                request_id: rq,
                            },
                        );
                    }
                    Err(msg) => send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "error".into(),
                            payload: json!({ "message": msg }),
                            request_id: rq,
                        },
                    ),
                });
                Ok(())
            }
            "wallpapers.scene-studio.open" => self.start_studio_open(read_id(payload), req_id.clone()),
            "wallpapers.scene-studio.preview" => {
                self.start_studio_preview(payload, req_id.clone());
                Ok(())
            }
            "wallpapers.scene-studio.export" => self.handle_studio_export(payload, req_id.clone()),
            "wallpapers.scene-studio.close" => {
                self.close_studio_internal();
                Ok(())
            }
            "wallpapers.duplicates.scan" => {
                let snap: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let items_payloads: HashMap<String, WallpaperPayloadItem> = snap
                    .iter()
                    .filter_map(|w| self.build_payload_item(w).map(|p| (w.id.clone(), p)))
                    .collect();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let res = analyze_duplicates(&snap, |w| items_payloads.get(&w.id).cloned());
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "wallpapers.duplicates.result".into(),
                            payload: json!({
                                "groups": res.groups,
                                "totalReclaimableBytes": res.total_reclaimable_bytes,
                                "scannedCount": res.scanned_count,
                            }),
                            request_id: rq,
                        },
                    );
                });
                Ok(())
            }
            "wallpapers.recycle-workshop.request" => {
                let ids = read_ids(payload);
                if ids.is_empty() {
                    Err("请先选择要清理的冗余壁纸。".to_string())
                } else {
                    let mut allowed: Vec<String> = append_managed_roots(
                        self.detected_roots
                            .iter()
                            .chain(
                                resolve_configured_workshop_roots(
                                    self.settings.workshop_root.as_deref(),
                                )
                                .iter(),
                            )
                            .cloned()
                            .collect(),
                    );
                    for extra in collect_offline_and_local_project_roots(
                        &self.settings.export_directory,
                        self.settings.workshop_root.as_deref(),
                    ) {
                        if !allowed.iter().any(|r| r.eq_ignore_ascii_case(&extra)) {
                            allowed.push(extra);
                        }
                    }
                    let targets: Vec<WallpaperItem> = ids
                        .iter()
                        .filter_map(|id| self.wallpapers.get(id).cloned())
                        .collect();
                    let also_delete_vault = payload
                        .and_then(|p| p.get("alsoDeleteVault"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let export_dir = self.settings.export_directory.clone();
                    let tx = self.tx.clone();
                    let hwnd = self.hwnd.0 as isize;
                    let rq = req_id.clone();
                    std::thread::spawn(move || {
                        match recycle_workshop_wallpapers(&targets, &allowed, &export_dir, also_delete_vault) {
                            Ok((deleted_dirs, recycled_count, total_targets, freed_bytes)) => {
                                send_ui(
                                    &tx,
                                    hwnd,
                                    UiCommand::DeleteCompleted {
                                        request_id: rq,
                                        deleted_dirs,
                                        recycled_count,
                                        total_targets,
                                        freed_bytes,
                                    },
                                );
                            }
                            Err(msg) => send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "error".into(),
                                    payload: json!({ "message": msg }),
                                    request_id: rq,
                                },
                            ),
                        }
                    });
                    Ok(())
                }
            }
            "toolbox.task.cancel" => {
                if self.toolbox_busy.load(Ordering::SeqCst) {
                    self.toolbox_cancel.store(true, Ordering::SeqCst);
                    self.post_json(
                        "toolbox.progress",
                        json!({
                            "taskKind": "cancelling",
                            "message": "正在安全停止当前任务并清理临时文件…",
                            "currentIndex": 0,
                            "totalCount": 0,
                            "cancellable": false,
                        }),
                        None,
                    );
                }
                Ok(())
            }
            "wallpapers.archive-offline.request" => {
                if self
                    .toolbox_busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("已有后台工具箱任务正在运行，请等待当前任务完成。".to_string());
                }
                self.toolbox_cancel.store(false, Ordering::SeqCst);
                let raw_ids = read_ids(payload);
                let ids = if raw_ids.is_empty() {
                    self.settings.favorite_ids.clone()
                } else {
                    raw_ids
                };
                let items = resolve_target_items(&ids, &self.wallpapers);
                let export_dir = self.settings.export_directory.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let busy = self.toolbox_busy.clone();
                let cancel = self.toolbox_cancel.clone();
                std::thread::spawn(move || {
                    let res = archive_wallpapers_offline(&items, &export_dir, Some(&cancel), |prog| {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.progress".into(),
                                payload: serde_json::to_value(prog).unwrap_or_else(|_| json!({})),
                                request_id: None,
                            },
                        );
                    });
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok((archived_ids, dest_dir, into_we)) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::ArchiveOfflineCompleted {
                                request_id: rq,
                                items,
                                archived_ids,
                                dest_dir,
                                into_we,
                            },
                        ),
                        Err(msg) if msg == CANCELLED_ERR => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.cancelled".into(),
                                payload: json!({ "message": "已安全停止离线典藏任务" }),
                                request_id: rq,
                            },
                        ),
                        Err(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "wallpapers.slim-videos.request" => {
                if self
                    .toolbox_busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("已有后台工具箱任务正在运行，请等待当前任务完成。".to_string());
                }
                self.toolbox_cancel.store(false, Ordering::SeqCst);
                let ids = read_ids(payload);
                let mut seen_paths = HashSet::new();
                let mut targets: Vec<WallpaperItem> = Vec::new();
                for w in self.wallpapers.values() {
                    if !(ids.is_empty() || ids.contains(&w.id))
                        || w.item_type != "video"
                        || !w.source_path.to_ascii_lowercase().ends_with(".mp4")
                        || (!ids.is_empty() && w.file_size < 0)
                        || (ids.is_empty() && w.file_size < 35 * 1024 * 1024)
                        || !Path::new(&w.source_path).is_file()
                    {
                        continue;
                    }
                    let key = clean_path_str(Path::new(&w.source_path)).to_ascii_lowercase();
                    if seen_paths.insert(key) {
                        targets.push(w.clone());
                    }
                }
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let busy = self.toolbox_busy.clone();
                let cancel = self.toolbox_cancel.clone();
                std::thread::spawn(move || {
                    let res = slim_workshop_videos(&targets, Some(&cancel), |prog| {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.progress".into(),
                                payload: serde_json::to_value(prog).unwrap_or_else(|_| json!({})),
                                request_id: None,
                            },
                        );
                    });
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok((slimmed, saved)) => {
                            let msg = if slimmed > 0 {
                                format!(
                                    "已无损感瘦身 {slimmed} 个视频，共节省 {}（原文件已在回收站）",
                                    format_byte_size(saved)
                                )
                            } else {
                                "所选视频本身已高度压缩，未继续二次压制以保护画质".to_string()
                            };
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "wallpapers.action.result".into(),
                                    payload: json!({ "message": msg }),
                                    request_id: rq,
                                },
                            );
                            if slimmed > 0 {
                                send_ui(
                                    &tx,
                                    hwnd,
                                    UiCommand::RefreshScanRequested {
                                        request_id: None,
                                        force: false,
                                    },
                                );
                            }
                        }
                        Err(msg) if msg == CANCELLED_ERR => {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "toolbox.cancelled".into(),
                                    payload: json!({ "message": "已安全停止视频压缩，临时文件已清理" }),
                                    request_id: rq,
                                },
                            );
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::RefreshScanRequested {
                                    request_id: None,
                                    force: false,
                                },
                            );
                        }
                        Err(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "toolbox.migration.status" => {
                let all_vals: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let status = get_migration_status(&self.settings, &self.detected_roots, &all_vals);
                let mut status_val = serde_json::to_value(&status).unwrap_or_else(|_| json!({}));
                if let Some(obj) = status_val.as_object_mut() {
                    obj.insert(
                        "archiveDirectory".to_string(),
                        json!(clean_path_str(&resolve_archive_directory(
                            &self.settings,
                            &self.detected_roots,
                            &all_vals,
                        ))),
                    );
                }
                self.post_json("toolbox.migration.status", status_val, req_id.as_deref());
                Ok(())
            }
            "wallpapers.open-archive-dir.request" => {
                let all_vals: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let archive_dir = resolve_archive_directory(
                    &self.settings,
                    &self.detected_roots,
                    &all_vals,
                );
                fs::create_dir_all(&archive_dir)
                    .map_err(|e| format!("无法创建典藏目录：{e}"))?;
                open_explorer_path(&archive_dir.to_string_lossy())?;
                self.post_json(
                    "wallpapers.action.result",
                    json!({ "message": "已打开典藏壁纸目录" }),
                    req_id.as_deref(),
                );
                Ok(())
            }
            "toolbox.migration.execute" => {
                let Some(primary_root) =
                    resolve_primary_workshop_root(&self.settings, &self.detected_roots)
                else {
                    return Err("未检测到可迁移的 Steam 创意工坊 431960 目录。".to_string());
                };
                if self
                    .toolbox_busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("已有后台工具箱任务正在运行，请等待当前任务完成。".to_string());
                }
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let busy = self.toolbox_busy.clone();
                std::thread::spawn(move || {
                    if let Some(dest) = rfd::FileDialog::new().pick_folder() {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::ExecuteJunctionMigration {
                                request_id: rq,
                                primary_root,
                                dest_dir: dest,
                            },
                        );
                    } else {
                        busy.store(false, Ordering::SeqCst);
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.idle".into(),
                                payload: json!({}),
                                request_id: rq,
                            },
                        );
                    }
                });
                Ok(())
            }
            "wallpapers.we-properties.get" => {
                let id = read_id(payload);
                self.find_wallpaper(id.as_deref()).map(|w| {
                    let mut extra = self.get_cached_extra(&w);
                    if let Some(saved) = crate::live_scene::load_scene_properties(&w.workshop_id) {
                        for prop in &mut extra.properties {
                            if let Some(val) = saved.get(&prop.key) {
                                prop.default_value = val.clone();
                            }
                        }
                    }
                    self.post_json(
                        "wallpapers.we-properties.value",
                        json!({
                            "id": w.id,
                            "properties": extra.properties,
                        }),
                        req_id.as_deref(),
                    );
                })
            }
            "wallpapers.we-properties.preview" => {
                let id = read_id(payload);
                let props_val = payload
                    .and_then(|p| p.get("properties"))
                    .filter(|v| v.is_object())
                    .ok_or_else(|| "缺少要应用的壁纸属性参数。".to_string())?;
                self.find_wallpaper(id.as_deref()).and_then(|w| {
                    crate::live_scene::save_scene_properties(&w.workshop_id, props_val)?;
                    if let Some(m) = self
                        .precomputed_meta
                        .get_mut(&w.workshop_directory.to_ascii_lowercase())
                    {
                        m.live_poster_path = crate::live_scene::existing_scene_live_poster(
                            &w.workshop_id,
                            Path::new(&w.workshop_directory),
                        );
                    }
                    self.live_scenes.invalidate(&w.id);
                    crate::scene_card_cache::invalidate_scene_card_clip(&w.workshop_id);
                    self.scene_card_clips.forget_item(&w.id);
                    if !self.self_test && self.settings.enable_2d_live_render {
                        self.scene_card_clips.enqueue(w.clone(), true);
                    }
                    self.post_json(
                        "wallpapers.scene-live.invalidate",
                        json!({ "ids": [w.id] }),
                        req_id.as_deref(),
                    );
                    Ok(())
                })
            }
            "wallpapers.scene-clip.prioritize" => {
                if !self.self_test && self.settings.enable_2d_live_render {
                    let ids = read_ids(payload);
                    for id in ids.into_iter().rev() {
                        if let Some(w) = self.wallpapers.get(&id)
                            && crate::live_scene::is_runnable_scene_project(w)
                        {
                            self.scene_card_clips.enqueue(w.clone(), true);
                        }
                    }
                }
                Ok(())
            }
            "wallpapers.we-properties.apply" => {
                let id = read_id(payload);
                let props_val = payload
                    .and_then(|p| p.get("properties"))
                    .filter(|v| v.is_object())
                    .ok_or_else(|| "缺少要同步的壁纸属性参数。".to_string())?;
                self.find_wallpaper(id.as_deref()).and_then(|w| {
                    crate::live_scene::save_scene_properties(&w.workshop_id, props_val)?;
                    if let Some(m) = self
                        .precomputed_meta
                        .get_mut(&w.workshop_directory.to_ascii_lowercase())
                    {
                        m.live_poster_path = crate::live_scene::existing_scene_live_poster(
                            &w.workshop_id,
                            Path::new(&w.workshop_directory),
                        );
                    }
                    self.live_scenes.invalidate(&w.id);
                    crate::scene_card_cache::invalidate_scene_card_clip(&w.workshop_id);
                    self.scene_card_clips.forget_item(&w.id);
                    if !self.self_test && self.settings.enable_2d_live_render {
                        self.scene_card_clips.enqueue(w.clone(), true);
                    }
                    self.post_json(
                        "wallpapers.scene-live.invalidate",
                        json!({ "ids": [w.id] }),
                        None,
                    );
                    let synced = apply_wallpaper_properties(&w, &props_val.to_string())?;
                    let msg = if synced {
                        format!("已实时生效并同步「{}」的隐藏开关到 Wallpaper Engine", w.title)
                    } else {
                        format!("已在软件内保存并实时生效（「{}」当前未设为桌面，未更改桌面壁纸）", w.title)
                    };
                    self.post_json(
                        "wallpapers.action.result",
                        json!({ "message": msg }),
                        req_id.as_deref(),
                    );
                    Ok(())
                })
            }
            "shell.open-path.request" => {
                let path = payload
                    .and_then(|p| p.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                open_explorer_path(path)
            }
            "shell.open-folder.request" => {
                let path = payload
                    .and_then(|p| p.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                open_explorer_path(path)
            }
            "wallpapers.open-workshop-dir.request" => {
                let raw_path = payload
                    .and_then(|p| p.get("path"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let ws_id = payload
                    .and_then(|p| p.get("workshopId"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
                let mut allowed =
                    resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
                for extra in crate::actions::collect_offline_and_local_project_roots(
                    &self.settings.export_directory,
                    self.settings.workshop_root.as_deref(),
                ) {
                    if !allowed.iter().any(|r| r.eq_ignore_ascii_case(&extra)) {
                        allowed.push(extra);
                    }
                }
                let is_under_allowed = |cand: &Path| -> bool {
                    if !cand.is_dir() {
                        return false;
                    }
                    let ck = crate::models::canonical_path_key(&cand.to_string_lossy());
                    allowed.iter().any(|r| {
                        let rk = crate::models::canonical_path_key(r);
                        (!rk.is_empty() && (ck == rk || ck.starts_with(&format!("{rk}\\"))))
                            || fs::canonicalize(cand)
                                .ok()
                                .zip(fs::canonicalize(r).ok())
                                .is_some_and(|(cc, rc)| cc.starts_with(&rc))
                    })
                };
                let mut resolved = raw_path
                    .map(PathBuf::from)
                    .filter(|p| is_under_allowed(p));
                if resolved.is_none()
                    && let Some(id) = ws_id
                {
                    resolved = self
                        .wallpapers
                        .values()
                        .find(|w| w.workshop_id == id)
                        .map(|w| PathBuf::from(&w.workshop_directory))
                        .filter(|p| is_under_allowed(p))
                        .or_else(|| {
                            allowed
                                .iter()
                                .map(|r| Path::new(r).join(id))
                                .find(|p| p.is_dir())
                        });
                }
                match resolved {
                    Some(dir) => open_explorer_path(&clean_path_str(&dir)),
                    None => Err("未找到对应的壁纸目录。".to_string()),
                }
            }
            "shell.open-url.request" => {
                let url = payload
                    .and_then(|p| p.get("url"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let copy_text = payload
                    .and_then(|p| p.get("copyText"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let toast_message = payload
                    .and_then(|p| p.get("toastMessage"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);

                open_external_url(url)?;
                let mut copied_ok = true;
                if let Some(ref text) = copy_text
                    && copy_text_to_clipboard(text).is_err() {
                        copied_ok = false;
                    }
                if let Some(msg) = toast_message {
                    let final_msg = if copy_text.is_some() && !copied_ok {
                        format!(
                            "已打开交流反馈链接（剪贴板暂被占用，群号：{}）",
                            copy_text.as_deref().unwrap_or("")
                        )
                    } else {
                        msg
                    };
                    self.post_json("app.toast", json!({ "message": final_msg }), req_id.as_deref());
                }
                Ok(())
            }
            "app.check-update.request" => {
                let current_version = payload
                    .and_then(|p| p.get("currentVersion"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(env!("CARGO_PKG_VERSION"))
                    .to_string();
                let silent = payload
                    .and_then(|p| p.get("silent"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    match crate::updater::fetch_latest_release(&current_version) {
                        Ok(info) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "app.update.info".into(),
                                payload: json!({ "info": info, "silent": silent }),
                                request_id: rq,
                            },
                        ),
                        Err(err_msg) => {
                            if !silent {
                                send_ui(
                                    &tx,
                                    hwnd,
                                    UiCommand::PostJson {
                                        msg_type: "error".into(),
                                        payload: json!({ "message": err_msg }),
                                        request_id: rq,
                                    },
                                );
                            }
                        }
                    }
                });
                Ok(())
            }
            "app.update.download.request" => {
                let download_url = payload
                    .and_then(|p| p.get("downloadUrl"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "当前版本未附带 Windows 可执行安装包，请前往 GitHub 发布页手动下载。"
                            .to_string()
                    })?
                    .to_string();
                let sha256_url = payload
                    .and_then(|p| p.get("sha256Url"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                let asset_size = payload
                    .and_then(|p| p.get("assetSize"))
                    .and_then(|v| v.as_u64());
                if self
                    .update_busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("已有云更新正在下载中，请稍候。".to_string());
                }
                self.update_cancel.store(false, Ordering::SeqCst);
                let busy = self.update_busy.clone();
                let cancel = self.update_cancel.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let res = crate::updater::download_and_apply_update(
                        &download_url,
                        sha256_url.as_deref(),
                        asset_size,
                        &cancel,
                        |p| {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "app.update.progress".into(),
                                    payload: serde_json::to_value(p).unwrap_or_default(),
                                    request_id: None,
                                },
                            );
                        },
                    );
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok(exe_path) => {
                            send_ui(&tx, hwnd, UiCommand::ApplyCloudUpdateRestart { exe_path });
                        }
                        Err(m) if m == CANCELLED_ERR => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "app.update.cancelled".into(),
                                payload: json!({ "message": "已取消云更新下载" }),
                                request_id: rq,
                            },
                        ),
                        Err(m) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "app.update.error".into(),
                                payload: json!({ "message": m }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "app.update.cancel.request" => {
                if self.update_busy.load(Ordering::SeqCst) {
                    self.update_cancel.store(true, Ordering::SeqCst);
                }
                Ok(())
            }
            "wallpapers.import-local.pick" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let use_hw = self.active_hw_accel == "gpu";
                let export_dir = self.settings.export_directory.clone();
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let paths = pick_local_wallpaper_files();
                    if paths.is_empty() {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.import-local.idle".into(),
                                payload: json!({}),
                                request_id: rq,
                            },
                        );
                        return;
                    }
                    let jobs = paths
                        .into_iter()
                        .map(|p| {
                            let name = p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("wallpaper")
                                .to_string();
                            let ext = p
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(str::to_ascii_uppercase)
                                .unwrap_or_default();
                            let media_type =
                                if crate::media::detect_media_type(&p) == Some("video") {
                                    "video"
                                } else {
                                    "image"
                                };
                            (
                                name,
                                ext,
                                media_type,
                                Box::new(move || import_local_wallpaper_file(&p))
                                    as Box<dyn FnOnce() -> Result<(PathBuf, String), String>>,
                            )
                        })
                        .collect();
                    run_local_import_batch(&tx, hwnd, use_hw, &export_dir, rq, jobs);
                });
                Ok(())
            }
            "wallpapers.import-local.drop" => {
                let entries: Vec<(String, String)> = payload
                    .and_then(|p| p.get("files"))
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|it| {
                                Some((
                                    it.get("name")?.as_str()?.to_string(),
                                    it.get("dataBase64")?.as_str()?.to_string(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if entries.is_empty() {
                    return Err("未检测到可导入的文件内容。".to_string());
                }
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let use_hw = self.active_hw_accel == "gpu";
                let export_dir = self.settings.export_directory.clone();
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let jobs = entries
                        .into_iter()
                        .map(|(name, b64)| {
                            let ext = Path::new(&name)
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(str::to_ascii_uppercase)
                                .unwrap_or_default();
                            let media_type = if matches!(
                                ext.as_str(),
                                "MP4" | "WEBM" | "MKV" | "MOV" | "AVI" | "M4V"
                            ) {
                                "video"
                            } else {
                                "image"
                            };
                            let n_clone = name.clone();
                            (
                                name,
                                ext,
                                media_type,
                                Box::new(move || {
                                    decode_base64_bytes(&b64)
                                        .and_then(|bytes| import_local_wallpaper_bytes(&n_clone, &bytes))
                                })
                                    as Box<dyn FnOnce() -> Result<(PathBuf, String), String>>,
                            )
                        })
                        .collect();
                    run_local_import_batch(&tx, hwnd, use_hw, &export_dir, rq, jobs);
                });
                Ok(())
            }
            "wallpapers.health.scan" => {
                let check_online = payload
                    .and_then(|p| p.get("checkOnline"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let roots = self.all_workshop_roots();
                let items: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
                let export_dir = self.settings.export_directory.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let report = crate::scanner::inspect_workshop_health(
                        &roots,
                        &items,
                        &export_dir,
                        check_online,
                    );
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "wallpapers.health.result".into(),
                            payload: serde_json::to_value(report).unwrap_or_default(),
                            request_id: rq,
                        },
                    );
                });
                Ok(())
            }
            "wallpapers.health.clean-zombies" => {
                let dirs: Vec<String> = payload
                    .and_then(|p| p.get("dirs"))
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                if dirs.is_empty() {
                    return Err("请先选择要清理的残留僵尸目录。".to_string());
                }
                let export_dir = self.settings.export_directory.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || match recycle_zombie_directories(&dirs, &export_dir) {
                    Ok((count, freed, cleaned_keys)) => {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::ZombiesCleaned {
                                request_id: rq,
                                count,
                                freed,
                                cleaned_keys,
                            },
                        );
                    }
                    Err(e) => send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "error".into(),
                            payload: json!({ "message": e }),
                            request_id: rq,
                        },
                    ),
                });
                Ok(())
            }
            "toolbox.media.pick" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let files = pick_toolbox_media_files();
                    if !files.is_empty() {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.media.picked".into(),
                                payload: json!({ "files": files }),
                                request_id: rq,
                            },
                        );
                    }
                });
                Ok(())
            }
            "toolbox.media.convert" => {
                let paths: Vec<String> = payload
                    .and_then(|p| p.get("paths"))
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if paths.is_empty() {
                    return Err("请先添加要转换的文件。".to_string());
                }
                if self
                    .toolbox_busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("已有后台工具箱任务正在运行，请等待当前任务完成。".to_string());
                }
                self.toolbox_cancel.store(false, Ordering::SeqCst);
                let target_fmt = payload
                    .and_then(|p| p.get("targetFormat"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("png")
                    .to_string();
                let strip_meta = payload
                    .and_then(|p| p.get("stripMetadata"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let trim_alpha = payload
                    .and_then(|p| p.get("trimTransparency"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let export_dir = self.settings.export_directory.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let busy = self.toolbox_busy.clone();
                let cancel = self.toolbox_cancel.clone();
                std::thread::spawn(move || {
                    let res = convert_toolbox_media(
                        &paths,
                        &target_fmt,
                        strip_meta,
                        trim_alpha,
                        &export_dir,
                        Some(&cancel),
                        |prog| {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "toolbox.progress".into(),
                                    payload: serde_json::to_value(prog).unwrap_or_else(|_| json!({})),
                                    request_id: None,
                                },
                            );
                        },
                    );
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok((count, out_folder)) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.action.result".into(),
                                payload: json!({
                                    "message": format!("格式转换完成：已输出 {count} 个文件"),
                                    "destination": out_folder,
                                }),
                                request_id: rq,
                            },
                        ),
                        Err(msg) if msg == CANCELLED_ERR => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.cancelled".into(),
                                payload: json!({ "message": "已安全停止格式转换，临时文件已清理" }),
                                request_id: rq,
                            },
                        ),
                        Err(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "toolbox.packages.unpack" => {
                if self
                    .toolbox_busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("已有后台工具箱任务正在运行，请等待当前任务完成。".to_string());
                }
                self.toolbox_cancel.store(false, Ordering::SeqCst);
                let export_dir = self.settings.export_directory.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let busy = self.toolbox_busy.clone();
                let cancel = self.toolbox_cancel.clone();
                std::thread::spawn(move || {
                    let res = unpack_external_packages(&export_dir, Some(&cancel), |prog| {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.progress".into(),
                                payload: serde_json::to_value(prog).unwrap_or_else(|_| json!({})),
                                request_id: None,
                            },
                        );
                    });
                    busy.store(false, Ordering::SeqCst);
                    match res {
                        Ok(Some((files, texs, dest))) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.action.result".into(),
                                payload: json!({
                                    "message": format!("解包完成：已提取 {files} 个文件（含 {texs} 张 PNG 贴图）"),
                                    "destination": dest,
                                }),
                                request_id: rq,
                            },
                        ),
                        Ok(None) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.idle".into(),
                                payload: json!({}),
                                request_id: rq,
                            },
                        ),
                        Err(msg) if msg == CANCELLED_ERR => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "toolbox.cancelled".into(),
                                payload: json!({ "message": "已安全停止外部解包任务" }),
                                request_id: rq,
                            },
                        ),
                        Err(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "settings.clear-cache.request" => {
                self.live_scenes.clear();
                self.post_json("settings.cache-clearing", serde_json::json!({}), req_id.as_deref());
                self.clear_dynamic_media_hosts();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    let (freed_mb, after_bytes) = clear_media_cache();
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::ClearCacheCompleted {
                            request_id: rq,
                            freed_mb,
                            after_bytes,
                        },
                    );
                });
                Ok(())
            }
            "settings.get.request" => {
                self.post_json("settings.value", &self.settings, req_id.as_deref());
                Ok(())
            }
            "settings.update.request" => {
                let p = payload.ok_or_else(|| "设置内容为空。".to_string())?;
                let parsed: AppSettings = serde_json::from_value(p.clone())
                    .map_err(|_| "设置内容无效。".to_string())?;
                let prev = self.settings.clone();
                let mut next = sanitize_settings(parsed);
                next.localsend_device_id = self.settings.localsend_device_id.clone();
                next.localsend_pair_pin = self.settings.localsend_pair_pin.clone();
                next.localsend_trusted_peers = self.settings.localsend_trusted_peers.clone();
                self.settings = next;
                let ffmpeg_changed = prev.custom_ffmpeg_path != self.settings.custom_ffmpeg_path;
                let cache_changed = prev.custom_cache_directory != self.settings.custom_cache_directory;
                let watcher_changed = prev.workshop_root != self.settings.workshop_root
                    || prev.export_directory != self.settings.export_directory;
                let localsend_cfg_changed = prev.localsend_enabled != self.settings.localsend_enabled
                    || prev.localsend_alias != self.settings.localsend_alias
                    || prev.export_directory != self.settings.export_directory;
                let favorites_changed = prev.favorite_ids != self.settings.favorite_ids;
                let theme_changed = prev.theme_mode != self.settings.theme_mode;
                let boss_key_changed = prev.boss_key_enabled != self.settings.boss_key_enabled
                    || prev.boss_key_shortcut != self.settings.boss_key_shortcut;
                let hw_accel_changed = prev.hardware_acceleration_mode != self.settings.hardware_acceleration_mode;

                if hw_accel_changed && !self.self_test {
                    crate::settings::sync_windows_gpu_preference(self.settings.hardware_acceleration_mode != "cpu");
                }

                if boss_key_changed {
                    let st = self.sync_boss_key_hotkey();
                    self.post_json(
                        "boss-key.status",
                        serde_json::to_value(st).unwrap_or_default(),
                        None,
                    );
                }

                if ffmpeg_changed {
                    set_custom_ffmpeg_override(self.settings.custom_ffmpeg_path.as_deref());
                }
                if cache_changed {
                    self.live_scenes.clear();
                    set_custom_cache_override(self.settings.custom_cache_directory.as_deref());
                    self.clear_dynamic_media_hosts();
                    self.map_initial_media_roots();
                    self.spawn_cache_size_refresh();
                } else if prev.enable_2d_live_render && !self.settings.enable_2d_live_render {
                    self.live_scenes.clear();
                }
                self.settings_saver.enqueue(self.settings.clone());
                if watcher_changed {
                    self.map_initial_media_roots();
                    self.sync_watcher_roots();
                }
                if localsend_cfg_changed {
                    self.localsend.update_config(
                        self.settings.localsend_enabled,
                        &self.settings.localsend_alias,
                        &self.settings.export_directory,
                    );
                }
                if favorites_changed {
                    self.localsend.set_favorite_ids(&self.settings.favorite_ids);
                }
                if theme_changed {
                    self.apply_window_theme(self.settings.theme_mode == "dark");
                }
                self.post_json("settings.value", &self.settings, req_id.as_deref());
                if ffmpeg_changed {
                    let ffmpeg_status =
                        detect_ffmpeg_status(self.settings.custom_ffmpeg_path.as_deref());
                    self.post_json("ffmpeg.status", &ffmpeg_status, req_id.as_deref());
                }
                if localsend_cfg_changed || favorites_changed {
                    self.post_json(
                        "localsend.status",
                        self.localsend.status_snapshot(),
                        req_id.as_deref(),
                    );
                }
                Ok(())
            }
            "settings.pick-workshop.request" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let picked = rfd::FileDialog::new()
                        .pick_folder()
                        .map(|p| p.to_string_lossy().into_owned());
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PickedWorkshopRoot {
                            request_id: rq,
                            path: picked,
                        },
                    );
                });
                Ok(())
            }
            "settings.pick-export.request" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let picked = rfd::FileDialog::new()
                        .pick_folder()
                        .map(|p| p.to_string_lossy().into_owned());
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PickedExportDir {
                            request_id: rq,
                            path: picked,
                        },
                    );
                });
                Ok(())
            }
            "settings.pick-cache.request" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let picked = rfd::FileDialog::new()
                        .pick_folder()
                        .map(|p| p.to_string_lossy().into_owned());
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PickedCacheDir {
                            request_id: rq,
                            path: picked,
                        },
                    );
                });
                Ok(())
            }
            "settings.reset-cache-dir.request" | "settings.reset-cache.request" => {
                self.apply_custom_cache_dir(None, req_id.as_deref());
                Ok(())
            }
            "settings.open-cache-dir.request" => {
                let dir = cache_root();
                let _ = fs::create_dir_all(&dir);
                open_explorer_path(&clean_path_str(&dir))
            }
            "settings.detect-workshop.request" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let detected = locate_workshop_roots(None);
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::DetectWorkshopCompleted {
                            request_id: rq,
                            detected,
                        },
                    );
                });
                Ok(())
            }
            "localsend.status.request" => {
                self.post_json(
                    "localsend.status",
                    self.localsend.status_snapshot(),
                    req_id.as_deref(),
                );
                Ok(())
            }
            "localsend.scan.request" => {
                self.localsend.refresh_discovery();
                self.post_json(
                    "localsend.status",
                    self.localsend.status_snapshot(),
                    req_id.as_deref(),
                );
                Ok(())
            }
            "localsend.rotate-pin.request" => {
                let new_pin = self.localsend.rotate_pair_pin();
                self.settings.localsend_pair_pin = new_pin.clone();
                self.settings_saver.enqueue(self.settings.clone());
                self.post_json(
                    "localsend.status",
                    self.localsend.status_snapshot(),
                    req_id.as_deref(),
                );
                self.post_json(
                    "wallpapers.action.result",
                    json!({ "message": format!("已刷新配对码：{new_pin}") }),
                    req_id.as_deref(),
                );
                Ok(())
            }
            "localsend.unpair-all.request" => {
                let cleared = self.localsend.clear_trusted_peers();
                self.settings.localsend_trusted_peers = cleared;
                self.settings_saver.enqueue(self.settings.clone());
                self.post_json(
                    "localsend.status",
                    self.localsend.status_snapshot(),
                    req_id.as_deref(),
                );
                self.post_json(
                    "wallpapers.action.result",
                    json!({ "message": "已解除所有局域网设备配对，下次连接需重新输入配对码" }),
                    req_id.as_deref(),
                );
                Ok(())
            }
            "localsend.pair.request" => {
                let peer_fp = payload
                    .and_then(|p| p.get("peerFingerprint"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let pin = payload
                    .and_then(|p| p.get("pin"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let Some(peer) = self.localsend.find_peer(peer_fp.as_deref()) else {
                    return Err("未找到要配对的目标设备，请刷新局域网扫描后重试。".to_string());
                };
                let ls = self.localsend.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let fp_ret = peer.fingerprint.clone();
                std::thread::spawn(move || {
                    match ls.pair_with_peer(&peer, &pin) {
                        Ok(msg) => {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "localsend.pair.result".into(),
                                    payload: json!({ "ok": true, "peerFingerprint": fp_ret, "message": msg }),
                                    request_id: rq,
                                },
                            );
                        }
                        Err(err) => {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "localsend.pair.result".into(),
                                    payload: json!({ "ok": false, "peerFingerprint": fp_ret, "message": err }),
                                    request_id: rq,
                                },
                            );
                        }
                    }
                });
                Ok(())
            }
            "localsend.send.request" => {
                let ids = read_ids(payload);
                if ids.is_empty() {
                    return Err("请先选择要发送到平板的壁纸。".to_string());
                }
                let asset_idx = payload
                    .and_then(|p| p.get("assetIndex"))
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize);
                let peer_fp = payload
                    .and_then(|p| p.get("peerFingerprint"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let target_mode = payload
                    .and_then(|p| p.get("targetMode"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("vault")
                    .to_string();

                let Some(peer) = self.localsend.find_peer(peer_fp.as_deref()) else {
                    self.localsend.refresh_discovery();
                    return Err("未在局域网发现已打开的 WallPull iPad 设备，请确认设备处于同一 Wi-Fi 后重试。".to_string());
                };
                let raw_items = resolve_target_items(&ids, &self.wallpapers);
                if raw_items.is_empty() {
                    return Err("未找到对应的有效壁纸文件。".to_string());
                }
                let raw_count = raw_items.len();
                let mut items: Vec<WallpaperItem> = raw_items
                    .into_iter()
                    .filter(|w| {
                        if target_mode == "clipboard" && w.item_type != "image" {
                            return false;
                        }
                        let resolved = resolve_wallpaper_asset_path(
                            w,
                            if raw_count == 1 { asset_idx } else { None },
                        );
                        Path::new(&resolved).is_file()
                    })
                    .collect();
                if items.is_empty() {
                    return Err(if target_mode == "clipboard" {
                        "所选壁纸不是可推入剪贴板的静态图片或文件不存在。".to_string()
                    } else {
                        "未找到对应的有效壁纸文件。".to_string()
                    });
                }
                // Small-to-large scheduling: send light images before heavy videos to keep transfers responsive
                items.sort_by(|a, b| {
                    let a_vid = u8::from(a.item_type == "video");
                    let b_vid = u8::from(b.item_type == "video");
                    a_vid
                        .cmp(&b_vid)
                        .then_with(|| a.file_size.cmp(&b.file_size))
                });
                let est_total_bytes: u64 = items.iter().map(|w| w.file_size.max(0) as u64).sum();
                let ls = self.localsend.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                let ids_for_retry = ids;
                std::thread::spawn(move || {
                    let total_items = items.len();
                    let mut out_files = Vec::new();
                    for (idx, w) in items.iter().enumerate() {
                        let resolved = resolve_wallpaper_asset_path(w, if raw_count == 1 { asset_idx } else { None });
                        let raw_p = PathBuf::from(&resolved);
                        if !raw_p.is_file() {
                            continue;
                        }
                        let (p, file_name, mime_type) = if w.item_type == "video" {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "localsend.progress".into(),
                                    payload: json!(SendProgressInfo {
                                        title: w.title.clone(),
                                        stage: "preparing".into(),
                                        current: idx + 1,
                                        total: total_items,
                                        bytes_sent: 0,
                                        total_bytes: est_total_bytes,
                                        bytes_per_second: 0,
                                    }),
                                    request_id: None,
                                },
                            );
                            let converted = match crate::localsend::ensure_ios_compatible_mp4(
                                &w.id,
                                &raw_p,
                                None,
                            ) {
                                Ok(p) => p,
                                Err(err) => {
                                    send_ui(
                                        &tx,
                                        hwnd,
                                        UiCommand::PostJson {
                                            msg_type: "localsend.progress".into(),
                                            payload: Value::Null,
                                            request_id: None,
                                        },
                                    );
                                    send_ui(
                                        &tx,
                                        hwnd,
                                        UiCommand::PostJson {
                                            msg_type: "error".into(),
                                            payload: json!({ "message": err }),
                                            request_id: rq,
                                        },
                                    );
                                    return;
                                }
                            };
                            let raw_name = converted
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| format!("{}.mp4", crate::actions::get_safe_file_name(&w.title, &w.workshop_id)));
                            (converted.clone(), raw_name, mime_for_path(&converted, &w.item_type))
                        } else {
                            let raw_name = raw_p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| format!("{}.png", crate::actions::get_safe_file_name(&w.title, &w.workshop_id)));
                            (raw_p.clone(), raw_name, mime_for_path(&raw_p, &w.item_type))
                        };
                        let content_rating = if !w.workshop_directory.is_empty() {
                            Some(crate::scanner::inspect_workshop_extra(&w.workshop_directory).content_rating)
                        } else {
                            None
                        };
                        out_files.push(OutgoingTransferFile {
                            id: format!("wp-{}", w.id),
                            file_name,
                            mime_type,
                            source: TransferSource::File(p),
                            wallpull_target: target_mode.clone(),
                            wallpull_kind: "wallpaper".to_string(),
                            wallpull_title: w.title.clone(),
                            wallpull_resolution: w.resolution.clone(),
                            wallpull_item_id: Some(w.id.clone()),
                            wallpull_has_scene_layers: w.item_type == "image"
                                && !w.workshop_directory.is_empty()
                                && has_inspectable_2d_scene(&w.workshop_directory),
                            wallpull_content_rating: content_rating,
                        });
                    }
                    let res = if out_files.is_empty() {
                        Err(SendTransferError::Message(
                            "所选壁纸不是可推入剪贴板的静态图片或文件不存在。".to_string(),
                        ))
                    } else {
                        ls.send_files_to_peer_with_progress(&peer, &out_files, |prog| {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "localsend.progress".into(),
                                    payload: json!(prog),
                                    request_id: None,
                                },
                            );
                        })
                    };
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "localsend.progress".into(),
                            payload: Value::Null,
                            request_id: None,
                        },
                    );
                    match res {
                        Ok(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.action.result".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                        Err(SendTransferError::PairingRequired) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "localsend.pairing.required".into(),
                                payload: json!({
                                    "peerFingerprint": peer.fingerprint,
                                    "peerAlias": peer.alias,
                                    "ids": ids_for_retry,
                                    "assetIndex": asset_idx,
                                    "targetMode": target_mode,
                                    "isStudio": false,
                                }),
                                request_id: rq,
                            },
                        ),
                        Err(SendTransferError::Message(msg)) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "localsend.send-studio.request" => {
                let Some((cur_id, session, _)) = &self.studio_session else {
                    return Err("透视拆解台尚未打开任何壁纸。".to_string());
                };
                let wallpaper = self.find_wallpaper(Some(cur_id))?;
                let visible_set = read_layer_index_set(payload);
                let visible_for_retry: Vec<usize> = visible_set.iter().copied().collect();
                let trim_bounds = payload
                    .and_then(|p| p.get("trimBounds"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let include_bg = payload
                    .and_then(|p| p.get("includeBackground"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let peer_fp = payload
                    .and_then(|p| p.get("peerFingerprint"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let target_mode = payload
                    .and_then(|p| p.get("targetMode"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("vault")
                    .to_string();
                let Some(peer) = self.localsend.find_peer(peer_fp.as_deref()) else {
                    self.localsend.refresh_discovery();
                    return Err("未在局域网发现已打开的 WallPull iPad 设备。".to_string());
                };

                let session_arc = session.clone();
                let ls = self.localsend.clone();
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let res = (|| -> Result<String, SendTransferError> {
                        let (bytes, r) = session_arc
                            .render_subset_to_png_bytes(
                                &visible_set,
                                0,
                                !include_bg,
                                !include_bg && trim_bounds,
                            )
                            .map_err(SendTransferError::Message)?;
                        if !r.has_pixels {
                            return Err(SendTransferError::Message(
                                "当前勾选图层画面为空，请至少保留一个可见图层。".to_string(),
                            ));
                        }
                        let safe_title = crate::actions::get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id);
                        let suffix = if include_bg { "自定义合成" } else { "透明立绘" };
                        let content_rating = if !wallpaper.workshop_directory.is_empty() {
                            Some(crate::scanner::inspect_workshop_extra(&wallpaper.workshop_directory).content_rating)
                        } else {
                            None
                        };
                        let out = vec![OutgoingTransferFile {
                            id: format!("studio-{}", wallpaper.id),
                            file_name: format!("{safe_title} - {suffix}.png"),
                            mime_type: "image/png".to_string(),
                            source: TransferSource::Memory(Arc::new(bytes)),
                            wallpull_target: target_mode.clone(),
                            wallpull_kind: if include_bg { "wallpaper" } else { "cutout" }.to_string(),
                            wallpull_title: format!("{} · {suffix}", wallpaper.title),
                            wallpull_resolution: Some(format!("{} × {}", r.width, r.height)),
                            wallpull_item_id: Some(wallpaper.id.clone()),
                            wallpull_has_scene_layers: false,
                            wallpull_content_rating: content_rating,
                        }];
                        ls.send_files_to_peer_with_progress(&peer, &out, |prog| {
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: "localsend.progress".into(),
                                    payload: json!(prog),
                                    request_id: None,
                                },
                            );
                        })
                    })();
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "localsend.progress".into(),
                            payload: Value::Null,
                            request_id: None,
                        },
                    );
                    match res {
                        Ok(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.action.result".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                        Err(SendTransferError::PairingRequired) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "localsend.pairing.required".into(),
                                payload: json!({
                                    "peerFingerprint": peer.fingerprint,
                                    "peerAlias": peer.alias,
                                    "isStudio": true,
                                    "visibleLayerIndices": visible_for_retry,
                                    "trimBounds": trim_bounds,
                                    "includeBackground": include_bg,
                                    "targetMode": target_mode,
                                }),
                                request_id: rq,
                            },
                        ),
                        Err(SendTransferError::Message(msg)) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "ffmpeg.status.request" => {
                let status = detect_ffmpeg_status(self.settings.custom_ffmpeg_path.as_deref());
                self.post_json("ffmpeg.status", &status, req_id.as_deref());
                Ok(())
            }
            "ffmpeg.open-tools-dir.request" => {
                let dir = preferred_tools_dir();
                fs::create_dir_all(&dir).map_err(|e| format!("创建 Tools 目录失败：{e}"))?;
                open_explorer_path(&dir.to_string_lossy())
            }
            "ffmpeg.pick-exe.request" => {
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();
                std::thread::spawn(move || {
                    let picked = rfd::FileDialog::new()
                        .add_filter("FFmpeg 可执行文件", &["exe"])
                        .pick_file()
                        .map(|p| p.to_string_lossy().into_owned());
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PickedFfmpegPath {
                            request_id: rq,
                            path: picked,
                        },
                    );
                });
                Ok(())
            }
            "ffmpeg.clear-custom.request" => {
                self.settings.custom_ffmpeg_path = None;
                set_custom_ffmpeg_override(None);
                self.settings_saver.enqueue(self.settings.clone());
                let status = detect_ffmpeg_status(None);
                self.post_json("settings.value", &self.settings, req_id.as_deref());
                self.post_json("ffmpeg.status", &status, req_id.as_deref());
                Ok(())
            }
            "ffmpeg.download.request" => {
                if self.ffmpeg_dl_busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                    self.post_json("ffmpeg.download.error", json!({ "message": "正在下载 FFmpeg 组件，请等待完成或先取消。" }), req_id.as_deref());
                    return Ok(());
                }
                self.ffmpeg_dl_cancel.store(false, Ordering::SeqCst);
                if self.settings.custom_ffmpeg_path.is_some()
                    && !detect_ffmpeg_status(self.settings.custom_ffmpeg_path.as_deref()).available
                {
                    self.settings.custom_ffmpeg_path = None;
                    set_custom_ffmpeg_override(None);
                    self.settings_saver.enqueue(self.settings.clone());
                    self.post_json("settings.value", &self.settings, None);
                }
                let custom_path = self.settings.custom_ffmpeg_path.clone();
                let (busy, cancel, tx, hwnd, rq) = (
                    self.ffmpeg_dl_busy.clone(),
                    self.ffmpeg_dl_cancel.clone(),
                    self.tx.clone(),
                    self.hwnd.0 as isize,
                    req_id.clone(),
                );
                std::thread::spawn(move || {
                    struct BusyReset(Arc<AtomicBool>);
                    impl Drop for BusyReset {
                        fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
                    }
                    let _busy_guard = BusyReset(busy);
                    let res = crate::upscaler::download_and_install_ffmpeg(&cancel, custom_path.as_deref(), |p| {
                        send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "ffmpeg.download.progress".into(),
                            payload: serde_json::to_value(p).unwrap_or_default(),
                            request_id: None,
                        });
                    });
                    match res {
                        Ok(status) => {
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "ffmpeg.status".into(),
                                payload: serde_json::to_value(&status).unwrap_or_default(),
                                request_id: None,
                            });
                            send_ui(&tx, hwnd, UiCommand::PostJson {
                                msg_type: "ffmpeg.download.result".into(),
                                payload: json!({ "status": status }),
                                request_id: rq,
                            });
                        }
                        Err(m) if m == CANCELLED_ERR => send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "ffmpeg.download.cancelled".into(),
                            payload: json!({ "message": "已取消 FFmpeg 下载" }),
                            request_id: rq,
                        }),
                        Err(m) => send_ui(&tx, hwnd, UiCommand::PostJson {
                            msg_type: "ffmpeg.download.error".into(),
                            payload: json!({ "message": m }),
                            request_id: rq,
                        }),
                    }
                });
                Ok(())
            }
            "ffmpeg.download.cancel" => {
                if self.ffmpeg_dl_busy.load(Ordering::SeqCst) {
                    self.ffmpeg_dl_cancel.store(true, Ordering::SeqCst);
                }
                Ok(())
            }
            "media.png-action.request" => {
                let data_url = payload
                    .and_then(|p| p.get("dataUrl"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "缺少图片数据。".to_string())?
                    .to_string();
                let mode = payload
                    .and_then(|p| p.get("mode"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("copy")
                    .to_string();
                let stem = payload
                    .and_then(|p| p.get("stem"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("wallpull-capture")
                    .to_string();
                let export_dir = PathBuf::from(&self.settings.export_directory);
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();

                std::thread::spawn(move || {
                    let res: Result<Value, String> = (|| {
                        let png_bytes = decode_base64_png_data_url(&data_url)?;
                        match mode.as_str() {
                            "copy" => {
                                copy_png_bytes_to_clipboard(&png_bytes, &stem)?;
                                Ok(json!({ "message": "已将高清 PNG 复制到剪贴板，可直接 Ctrl+V 粘贴发送" }))
                            }
                            "save" => {
                                let dest = save_png_bytes_to_dir(&png_bytes, &export_dir, &stem)?;
                                Ok(json!({
                                    "message": format!("已保存 PNG 到导出目录：{}", dest.file_name().and_then(|n| n.to_str()).unwrap_or("capture.png")),
                                    "destination": clean_path_str(&dest),
                                }))
                            }
                            "save-as" => {
                                let _ = fs::create_dir_all(&export_dir);
                                let safe_name = format!("{}.png", sanitize_png_stem(&stem));
                                let Some(dest) = rfd::FileDialog::new()
                                    .add_filter("PNG 图像", &["png"])
                                    .set_directory(&export_dir)
                                    .set_file_name(safe_name)
                                    .save_file()
                                else {
                                    return Ok(json!({ "cancelled": true }));
                                };
                                fs::write(&dest, &png_bytes).map_err(|e| format!("保存 PNG 失败：{e}"))?;
                                Ok(json!({
                                    "message": format!("已保存 PNG：{}", dest.file_name().and_then(|n| n.to_str()).unwrap_or("capture.png")),
                                    "destination": clean_path_str(&dest),
                                }))
                            }
                            _ => Err("不支持的 PNG 操作模式。".to_string()),
                        }
                    })();
                    match res {
                        Ok(payload_val) => {
                            if payload_val.get("cancelled").and_then(|v| v.as_bool()) != Some(true) {
                                send_ui(
                                    &tx,
                                    hwnd,
                                    UiCommand::PostJson {
                                        msg_type: "wallpapers.action.result".into(),
                                        payload: payload_val,
                                        request_id: rq,
                                    },
                                );
                            }
                        }
                        Err(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            "media.crop-action.request" => {
                let source_kind = payload
                    .and_then(|p| p.get("sourceKind"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("wallpaper")
                    .to_string();
                let mode = payload
                    .and_then(|p| p.get("mode"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("copy")
                    .to_string();
                let stem = payload
                    .and_then(|p| p.get("stem"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("wallpull-crop")
                    .to_string();
                let rect = payload.and_then(|p| p.get("rect"));
                let rx = rect.and_then(|r| r.get("x")).and_then(|v| v.as_f64()).unwrap_or(0.0);
                let ry = rect.and_then(|r| r.get("y")).and_then(|v| v.as_f64()).unwrap_or(0.0);
                let rw = rect.and_then(|r| r.get("w")).and_then(|v| v.as_f64()).unwrap_or(1.0);
                let rh = rect.and_then(|r| r.get("h")).and_then(|v| v.as_f64()).unwrap_or(1.0);

                let wallpaper_path = if source_kind == "wallpaper" {
                    let wid = payload
                        .and_then(|p| p.get("wallpaperId"))
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| "缺少壁纸 ID，无法读取原文件。".to_string())?;
                    let w = self
                        .wallpapers
                        .get(wid)
                        .ok_or_else(|| "未在库中找到该壁纸，请重新扫描后重试。".to_string())?;
                    let asset_idx = payload
                        .and_then(|p| p.get("assetIndex"))
                        .and_then(|v| v.as_u64())
                        .map(|n| n as usize);
                    let is_decodable_img = |p: &Path| {
                        p.is_file() && crate::media::detect_media_type(p) == Some("image")
                    };
                    let primary = resolve_wallpaper_asset_path(w, asset_idx);
                    let chosen = if !primary.is_empty() && is_decodable_img(Path::new(&primary)) {
                        Some(PathBuf::from(primary))
                    } else if let Some(first_asset) = w
                        .asset_paths
                        .as_ref()
                        .and_then(|assets| assets.iter().find(|a| is_decodable_img(Path::new(a))))
                    {
                        Some(PathBuf::from(first_asset))
                    } else if !w.preview_path.is_empty() && is_decodable_img(Path::new(&w.preview_path)) {
                        Some(PathBuf::from(&w.preview_path))
                    } else {
                        None
                    };
                    Some(chosen.ok_or_else(|| {
                        "该壁纸暂无可直接裁切的图片原文件，请尝试从「透视拆解台」进入裁切。".to_string()
                    })?)
                } else {
                    None
                };

                let studio_task = if source_kind == "studio" {
                    let (_, session, _) = self
                        .studio_session
                        .as_ref()
                        .ok_or_else(|| "拆解台会话已关闭，请重新打开后再裁切。".to_string())?;
                    let visible_set: HashSet<usize> = payload
                        .and_then(|p| p.get("layerIndices"))
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|n| n.as_u64().map(|x| x as usize))
                                .collect()
                        })
                        .unwrap_or_default();
                    let trim_bounds = payload
                        .and_then(|p| p.get("trimBounds"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let include_bg = payload
                        .and_then(|p| p.get("includeBackground"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    Some((session.clone(), visible_set, include_bg, !include_bg && trim_bounds))
                } else {
                    None
                };

                let data_url_opt = if source_kind == "dataUrl" {
                    Some(
                        payload
                            .and_then(|p| p.get("dataUrl"))
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| "缺少截帧图片数据。".to_string())?
                            .to_string(),
                    )
                } else {
                    None
                };

                let export_dir = PathBuf::from(&self.settings.export_directory);
                let tx = self.tx.clone();
                let hwnd = self.hwnd.0 as isize;
                let rq = req_id.clone();

                std::thread::spawn(move || {
                    let res: Result<Value, String> = (|| {
                        let (png_bytes, cw, ch) = if let Some(path) = wallpaper_path {
                            crop_image_file_normalized(&path, rx, ry, rw, rh)?
                        } else if let Some((session, vis_set, include_bg, trim)) = studio_task {
                            let (full_png, r) = session.render_subset_to_png_bytes(
                                &vis_set,
                                0,
                                !include_bg,
                                trim,
                            )?;
                            if !r.has_pixels {
                                return Err("当前勾选图层画面为空，请至少保留一个可见图层。".to_string());
                            }
                            crop_png_bytes_normalized(&full_png, rx, ry, rw, rh)?
                        } else if let Some(data_url) = data_url_opt {
                            let raw_png = decode_base64_png_data_url(&data_url)?;
                            crop_png_bytes_normalized(&raw_png, rx, ry, rw, rh)?
                        } else {
                            return Err("不支持的裁切图片来源类型。".to_string());
                        };

                        match mode.as_str() {
                            "copy" => {
                                copy_png_bytes_to_clipboard(&png_bytes, &stem)?;
                                Ok(json!({
                                    "message": format!("已将原分辨率裁切 PNG（{cw} × {ch}）复制到剪贴板，可直接 Ctrl+V 粘贴发送")
                                }))
                            }
                            "save" => {
                                let dest = save_png_bytes_to_dir(&png_bytes, &export_dir, &stem)?;
                                Ok(json!({
                                    "message": format!("已保存原分辨率裁切 PNG（{cw} × {ch}）：{}", dest.file_name().and_then(|n| n.to_str()).unwrap_or("crop.png")),
                                    "destination": clean_path_str(&dest),
                                }))
                            }
                            "save-as" => {
                                let _ = fs::create_dir_all(&export_dir);
                                let safe_name = format!("{}.png", sanitize_png_stem(&stem));
                                let Some(dest) = rfd::FileDialog::new()
                                    .add_filter("PNG 图像", &["png"])
                                    .set_directory(&export_dir)
                                    .set_file_name(safe_name)
                                    .save_file()
                                else {
                                    return Ok(json!({ "cancelled": true }));
                                };
                                fs::write(&dest, &png_bytes).map_err(|e| format!("保存裁切 PNG 失败：{e}"))?;
                                Ok(json!({
                                    "message": format!("已保存原分辨率裁切 PNG（{cw} × {ch}）：{}", dest.file_name().and_then(|n| n.to_str()).unwrap_or("crop.png")),
                                    "destination": clean_path_str(&dest),
                                }))
                            }
                            _ => Err("不支持的 PNG 操作模式。".to_string()),
                        }
                    })();
                    match res {
                        Ok(payload_val) => {
                            let msg_type = if payload_val.get("cancelled").and_then(|v| v.as_bool()) == Some(true) {
                                "media.crop-action.cancelled"
                            } else {
                                "wallpapers.action.result"
                            };
                            send_ui(
                                &tx,
                                hwnd,
                                UiCommand::PostJson {
                                    msg_type: msg_type.into(),
                                    payload: payload_val,
                                    request_id: rq,
                                },
                            );
                        }
                        Err(msg) => send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": msg }),
                                request_id: rq,
                            },
                        ),
                    }
                });
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn spawn_cache_size_refresh(&self) {
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let bytes = calculate_cache_size_bytes();
            send_ui(&tx, hwnd, UiCommand::ApplyCacheSize(bytes));
        });
    }

    fn start_export_job(
        &mut self,
        ids: Vec<String>,
        dest: PathBuf,
        fmt: Option<String>,
        asset_index: Option<usize>,
        req_id: Option<String>,
    ) -> Result<(), String> {
        if self
            .export_busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("已有导出任务正在进行，请稍候。".to_string());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.export_cancel = cancel.clone();
        let next_gen = self.export_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let mut targets = resolve_target_items(&ids, &self.wallpapers);
        if targets.len() == 1
            && let Some(idx) = asset_index {
                let has_multi = targets[0].asset_paths.as_ref().map(|a| a.len() > 1).unwrap_or(false);
                if has_multi {
                    let chosen = resolve_wallpaper_asset_path(&targets[0], Some(idx));
                    targets[0].source_path = chosen.clone();
                    targets[0].asset_paths = Some(vec![chosen]);
                    if idx > 0 {
                        targets[0].title = format!("{} ({})", targets[0].title, idx + 1);
                    }
                }
            }
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as isize;
        let gen_ref = self.export_gen.clone();
        let busy_ref = self.export_busy.clone();
        std::thread::spawn(move || {
            run_export_thread(&tx, hwnd, targets, dest, fmt, req_id, cancel, gen_ref, next_gen);
            busy_ref.store(false, Ordering::SeqCst);
        });
        Ok(())
    }

    fn start_scan(&mut self, request_id: Option<String>, force: bool) {
        self.scan_busy.store(true, Ordering::SeqCst);
        let next_gen = self.scan_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.scan_cancel.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.watcher_cancel.lock()
            && let Some(wc) = guard.as_ref() {
                wc.store(true, Ordering::SeqCst);
            }
        let cancel = Arc::new(AtomicBool::new(false));
        self.scan_cancel = cancel.clone();
        self.active_scan_req = request_id.clone();

        self.post_json(
            "wallpapers.scan.status",
            json!({
                "message": if force {
                    "正在重新扫描本机创意工坊与原媒体…"
                } else {
                    "正在解析创意工坊中的原图与原视频…"
                }
            }),
            request_id.as_deref(),
        );

        let custom_roots = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
        let parse_scenes = self.settings.parse_scenes;
        let use_hw_decode = self.active_hw_accel == "gpu";
        let export_dir = self.settings.export_directory.clone();
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as isize;
        let gen_ref = self.scan_gen.clone();

        std::thread::spawn(move || {
            let detected = locate_workshop_roots(None);
            let mut roots = append_managed_roots(if custom_roots.is_empty() {
                detected.clone()
            } else {
                custom_roots
            });
            for extra in collect_offline_and_local_project_roots(&export_dir, detected.first().map(String::as_str)) {
                if !roots.iter().any(|r| r.eq_ignore_ascii_case(&extra)) {
                    roots.push(extra);
                }
            }

            let req_progress = request_id.clone();
            let req_batch = request_id.clone();
            let batched_metas = Arc::new(std::sync::Mutex::new(HashMap::<String, ItemPrecomputedMeta>::new()));
            let batched_ref = batched_metas.clone();
            let res = scan_wallpapers_with_progress(
                &roots,
                parse_scenes,
                force,
                true,
                use_hw_decode,
                None,
                Some(&cancel),
                |info| {
                    if !cancel.load(Ordering::SeqCst) && gen_ref.load(Ordering::SeqCst) == next_gen {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "wallpapers.scan.status".into(),
                                payload: json!({
                                    "message": info.message,
                                    "phase": info.phase,
                                    "current": info.current,
                                    "total": info.total,
                                }),
                                request_id: req_progress.clone(),
                            },
                        );
                    }
                },
                |batch| {
                    if !cancel.load(Ordering::SeqCst)
                        && gen_ref.load(Ordering::SeqCst) == next_gen
                        && !batch.is_empty()
                    {
                        let metas = compute_items_meta(batch, &export_dir);
                        if let Ok(mut guard) = batched_ref.lock() {
                            guard.extend(metas.clone());
                        }
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::ScanBatch {
                                request_id: req_batch.clone(),
                                scan_gen: next_gen,
                                items: batch.to_vec(),
                                metas,
                            },
                        );
                    }
                },
            );

            if !cancel.load(Ordering::SeqCst) && gen_ref.load(Ordering::SeqCst) == next_gen {
                let mut metas = batched_metas
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                let missing: Vec<WallpaperItem> = res
                    .items
                    .iter()
                    .filter(|w| {
                        !w.workshop_directory.trim().is_empty()
                            && !metas.contains_key(&w.workshop_directory.to_ascii_lowercase())
                    })
                    .cloned()
                    .collect();
                if !missing.is_empty() {
                    metas.extend(compute_items_meta(&missing, &export_dir));
                }
                send_ui(
                    &tx,
                    hwnd,
                    UiCommand::ScanCompleted {
                        request_id,
                        scan_gen: next_gen,
                        items: res.items,
                        metas,
                        report: res.report,
                        detected_roots: detected,
                    },
                );
            }
        });
    }

    fn start_studio_open(&mut self, id: Option<String>, request_id: Option<String>) -> Result<(), String> {
        let wallpaper = self.find_wallpaper(id.as_deref())?;
        let scene_pkg = Path::new(&wallpaper.workshop_directory).join("scene.pkg");
        if !scene_pkg.is_file() {
            return Err("该壁纸不是可拆解的 2D scene.pkg 壁纸包。".to_string());
        }
        self.cleanup_studio_session(None);
        let studio_gen = self.studio_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let gen_ref = self.studio_gen.clone();
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as isize;
        let wp_id = wallpaper.id.clone();
        let title = wallpaper.title.clone();
        let mem_slot = self.studio_preview_bytes.clone();
        let base_slot = self.studio_baseline_bytes.clone();

        std::thread::spawn(move || {
            if gen_ref.load(Ordering::SeqCst) != studio_gen {
                return;
            }
            let Some(session) = open_studio_session(&scene_pkg) else {
                if gen_ref.load(Ordering::SeqCst) == studio_gen {
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "error".into(),
                            payload: json!({ "message": "未能从该壁纸包解析出可编辑的 2D 图层。" }),
                            request_id,
                        },
                    );
                }
                return;
            };
            if gen_ref.load(Ordering::SeqCst) != studio_gen {
                return;
            }

            let default_set: HashSet<usize> = session
                .manifest
                .layers
                .iter()
                .filter(|l| l.default_visible)
                .map(|l| l.index)
                .collect();

            match session.render_subset_to_png_bytes(&default_set, 1440, true, false) {
                Ok((png_bytes, r)) => {
                    if gen_ref.load(Ordering::SeqCst) != studio_gen {
                        return;
                    }
                    let shared_png = Arc::new(png_bytes);
                    if let Ok(mut guard) = base_slot.lock()
                        && gen_ref.load(Ordering::SeqCst) == studio_gen {
                            *guard = Some((studio_gen, shared_png.clone()));
                        }
                    if let Ok(mut guard) = mem_slot.lock()
                        && gen_ref.load(Ordering::SeqCst) == studio_gen {
                            *guard = Some((studio_gen, shared_png));
                        }
                    if gen_ref.load(Ordering::SeqCst) != studio_gen {
                        return;
                    }
                    let preview_url =
                        format!("https://studio-mem.wallpapervault/preview-{studio_gen}.png");
                    let baseline_url =
                        format!("https://studio-mem.wallpapervault/baseline-{studio_gen}.png");
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::StudioOpened {
                            request_id,
                            studio_gen,
                            wallpaper_id: wp_id,
                            title,
                            session: Arc::new(session),
                            preview_url,
                            baseline_url,
                            width: r.width,
                            height: r.height,
                            has_pixels: r.has_pixels,
                        },
                    );
                }
                Err(e) => {
                    if gen_ref.load(Ordering::SeqCst) == studio_gen {
                        send_ui(
                            &tx,
                            hwnd,
                            UiCommand::PostJson {
                                msg_type: "error".into(),
                                payload: json!({ "message": e }),
                                request_id,
                            },
                        );
                    }
                }
            }
        });
        Ok(())
    }

    fn start_studio_preview(&mut self, payload: Option<&Value>, request_id: Option<String>) {
        let Some((cur_id, session, _)) = &self.studio_session else {
            self.post_json(
                "error",
                json!({ "message": "透视拆解台尚未打开或已关闭。" }),
                request_id.as_deref(),
            );
            return;
        };
        if let Some(req_wp) = payload.and_then(|p| p.get("id")).and_then(|v| v.as_str())
            && !req_wp.is_empty() && req_wp != cur_id {
                self.post_json(
                    "wallpapers.scene-studio.preview",
                    json!({
                        "wallpaperId": req_wp,
                        "stale": true,
                        "hasPixels": false,
                    }),
                    request_id.as_deref(),
                );
                return;
            }
        let visible_set = read_layer_index_set(payload);
        let studio_gen = self.studio_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let sess = session.clone();
        let wp_id = cur_id.clone();
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as isize;
        let mem_slot = self.studio_preview_bytes.clone();
        let gen_ref = self.studio_gen.clone();

        std::thread::spawn(move || {
            match sess.render_subset_to_png_bytes(&visible_set, 1440, true, false) {
                Ok((png_bytes, r)) => {
                    if gen_ref.load(Ordering::SeqCst) != studio_gen {
                        return;
                    }
                    if let Ok(mut guard) = mem_slot.lock() {
                        *guard = Some((studio_gen, Arc::new(png_bytes)));
                    }
                    let preview_url =
                        format!("https://studio-mem.wallpapervault/preview-{studio_gen}.png");
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::StudioPreviewReady {
                            request_id,
                            studio_gen,
                            wallpaper_id: wp_id,
                            preview_url,
                            width: r.width,
                            height: r.height,
                            has_pixels: r.has_pixels,
                        },
                    );
                }
                Err(msg) => {
                    send_ui(
                        &tx,
                        hwnd,
                        UiCommand::PostJson {
                            msg_type: "wallpapers.scene-studio.preview".into(),
                            payload: json!({
                                "wallpaperId": wp_id,
                                "error": msg,
                            }),
                            request_id,
                        },
                    );
                }
            }
        });
    }

    fn handle_studio_export(
        &self,
        payload: Option<&Value>,
        request_id: Option<String>,
    ) -> Result<(), String> {
        let Some((cur_id, session, _)) = &self.studio_session else {
            return Err("透视拆解台尚未打开任何壁纸。".to_string());
        };
        let wallpaper = self.find_wallpaper(Some(cur_id))?;
        let visible_set = read_layer_index_set(payload);
        let mode = payload
            .and_then(|p| p.get("mode"))
            .and_then(|v| v.as_str())
            .unwrap_or("composite")
            .to_string();
        let group_key = payload
            .and_then(|p| p.get("groupKey"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let trim_bounds = payload
            .and_then(|p| p.get("trimBounds"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let include_bg = payload
            .and_then(|p| p.get("includeBackground"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let session_arc = session.clone();
        let export_dir = self.settings.export_directory.clone();
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as isize;

        std::thread::spawn(move || {
            let result = execute_studio_export_task(
                &session_arc,
                &wallpaper,
                &visible_set,
                &mode,
                group_key.as_deref(),
                trim_bounds,
                include_bg,
                &export_dir,
            );
            send_ui(
                &tx,
                hwnd,
                UiCommand::StudioExportCompleted { request_id, result },
            );
        });
        Ok(())
    }

    pub fn close_studio_internal(&mut self) {
        self.cleanup_studio_session(None);
    }

    fn cleanup_studio_session_keep_mem(&mut self) {
        if let Some((_, _, last_prev)) = self.studio_session.take()
            && let Some(p) = last_prev {
                let _ = fs::remove_file(p);
            }
        let cache_dir = cache_root().join("layer-studio");
        cleanup_studio_cache_dir(&cache_dir, None);
    }

    fn cleanup_studio_session(&mut self, keep_path: Option<&Path>) {
        self.studio_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.studio_preview_bytes.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.studio_baseline_bytes.lock() {
            *guard = None;
        }
        if let Some((_, _, last_prev)) = self.studio_session.take()
            && let Some(p) = last_prev {
                let keep_it = keep_path.is_some_and(|kp| is_same_studio_path(Path::new(&p), kp));
                if !keep_it {
                    let _ = fs::remove_file(p);
                }
            }
        let cache_dir = cache_root().join("layer-studio");
        cleanup_studio_cache_dir(&cache_dir, keep_path);
    }

    fn find_wallpaper(&self, id: Option<&str>) -> Result<WallpaperItem, String> {
        id.and_then(|k| self.wallpapers.get(k))
            .cloned()
            .ok_or_else(|| "没有找到对应的壁纸项目。".to_string())
    }

    fn get_cached_extra(&mut self, item: &WallpaperItem) -> WorkshopExtraMetadata {
        let key = clean_path_str(Path::new(&item.workshop_directory)).to_ascii_lowercase();
        if let Some(meta) = self.precomputed_meta.get(&key) {
            return meta.extra.clone();
        }
        let extra = inspect_workshop_extra(&item.workshop_directory);
        let archived = is_archived_offline(item, &self.settings.export_directory);
        let has_scene_layers = item.item_type == "image"
            && has_inspectable_2d_scene(&item.workshop_directory);
        let ws_path = Path::new(&item.workshop_directory);
        let is_vault_only = is_dir_inside_offline_vault(ws_path);
        let is_we_local_project = is_dir_inside_we_local_projects(ws_path);
        let can_run_original = crate::live_scene::is_runnable_scene_project(item);
        let live_poster_path = if can_run_original {
            crate::live_scene::existing_scene_live_poster(&item.workshop_id, ws_path)
        } else {
            None
        };
        self.precomputed_meta.insert(
            key,
            ItemPrecomputedMeta {
                has_scene_layers,
                can_run_original,
                is_archived_offline: archived || is_vault_only,
                is_vault_only,
                is_we_local_project,
                live_poster_path,
                extra: extra.clone(),
            },
        );
        extra
    }

    fn build_payload_item(&mut self, item: &WallpaperItem) -> Option<WallpaperPayloadItem> {
        let media_url = self.try_build_media_url(&item.source_path)?;
        let preview_video_url = item
            .preview_video_path
            .as_deref()
            .and_then(|p| self.try_build_media_url(p));
        let asset_urls: Vec<String> = item
            .asset_paths
            .as_deref()
            .unwrap_or(std::slice::from_ref(&item.source_path))
            .iter()
            .filter_map(|p| self.try_build_media_url(p))
            .collect();
        let mut audio_tracks = Vec::new();
        if let Some(tracks) = &item.audio_paths {
            for p in tracks {
                let path = Path::new(p);
                if !path.is_file() {
                    continue;
                }
                if let Some(url) = self.try_build_media_url(p) {
                    let size = fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
                    let is_video_src = crate::media::detect_media_type(path) == Some("video");
                    audio_tracks.push(AudioTrackPayload {
                        name: if is_video_src {
                            format!("{} (视频原声)", item.title)
                        } else {
                            clean_track_title(p)
                        },
                        url,
                        size,
                    });
                }
            }
        }

        let meta_key = clean_path_str(Path::new(&item.workshop_directory)).to_ascii_lowercase();
        let meta = if let Some(cached) = self.precomputed_meta.get(&meta_key) {
            cached.clone()
        } else {
            let ws_path = Path::new(&item.workshop_directory);
            let is_vault_only = is_dir_inside_offline_vault(ws_path);
            let is_we_local_project = is_dir_inside_we_local_projects(ws_path);
            let can_run_original = crate::live_scene::is_runnable_scene_project(item);
            let live_poster_path = if can_run_original {
                crate::live_scene::existing_scene_live_poster(&item.workshop_id, ws_path)
            } else {
                None
            };
            let computed = ItemPrecomputedMeta {
                has_scene_layers: item.item_type == "image"
                    && has_inspectable_2d_scene(&item.workshop_directory),
                can_run_original,
                is_archived_offline: is_archived_offline(item, &self.settings.export_directory)
                    || is_vault_only,
                is_vault_only,
                is_we_local_project,
                live_poster_path,
                extra: inspect_workshop_extra(&item.workshop_directory),
            };
            self.precomputed_meta.insert(meta_key, computed.clone());
            computed
        };

        let poster_override = meta
            .live_poster_path
            .as_deref()
            .filter(|p| Path::new(p).is_file())
            .and_then(|p| self.try_build_media_url(p));
        let preview_url = poster_override.or_else(|| {
            if item.has_preview {
                self.try_build_media_url(&item.preview_path)
            } else {
                None
            }
        });

        let scene_card_clip_url = if self.settings.enable_2d_live_render && meta.can_run_original && item.item_type != "video" {
            let existing = crate::scene_card_cache::existing_scene_card_clip(
                &item.workshop_id,
                Path::new(&item.workshop_directory),
            );
            if let Some(ref p) = existing {
                self.try_build_media_url(p)
            } else {
                if !self.self_test {
                    self.scene_card_clips.enqueue(item.clone(), false);
                }
                None
            }
        } else {
            None
        };

        let card_preview_url = if item.item_type != "video" && meta.can_run_original {
            crate::live_scene::existing_scene_card_poster(&item.workshop_id, Path::new(&item.workshop_directory))
                .and_then(|p| self.try_build_media_url(&p))
        } else {
            None
        };

        let has_audio = !audio_tracks.is_empty();
        let asset_count = asset_urls.len().max(1);

        Some(WallpaperPayloadItem {
            id: item.id.clone(),
            workshop_id: item.workshop_id.clone(),
            title: item.title.clone(),
            item_type: item.item_type.clone(),
            original_type: item.original_type.clone(),
            has_preview: preview_url.is_some(),
            preview_url,
            card_preview_url,
            preview_video_url,
            scene_card_clip_url,
            media_url,
            asset_urls,
            resolution: item.resolution.clone(),
            duration: item.duration.clone(),
            file_size: item.file_size,
            folder_size: if item.folder_size > 0 {
                item.folder_size
            } else {
                item.file_size
            },
            audio_tracks,
            has_audio,
            has_scene_layers: item.item_type == "image" && meta.has_scene_layers,
            can_run_original: meta.can_run_original,
            asset_count,
            content_rating: meta.extra.content_rating,
            tags: meta.extra.tags,
            customizable_count: meta.extra.properties.len(),
            is_archived_offline: meta.is_archived_offline,
            is_vault_only: meta.is_vault_only,
            is_we_local_project: meta.is_we_local_project,
            is_slimmable_mp4: item.item_type == "video"
                && item.source_path.to_ascii_lowercase().ends_with(".mp4"),
            color_bucket: item.color_bucket.clone(),
            subscribed_at: item.subscribed_at,
        })
    }

    fn apply_custom_cache_dir(&mut self, next: Option<String>, req_id: Option<&str>) {
        if self.toolbox_busy.load(Ordering::SeqCst) || self.export_busy.load(Ordering::SeqCst) {
            self.post_json(
                "error",
                json!({ "message": "后台任务正在运行，请先等待完成或停止后再切换缓存目录。" }),
                req_id,
            );
            return;
        }
        self.settings.custom_cache_directory = next;
        self.settings = sanitize_settings(self.settings.clone());
        set_custom_cache_override(self.settings.custom_cache_directory.as_deref());
        self.settings_saver.enqueue(self.settings.clone());
        self.clear_dynamic_media_hosts();
        self.map_initial_media_roots();
        self.spawn_cache_size_refresh();
        self.post_json("settings.value", &self.settings, req_id);
        self.post_json(
            "cache.dir.updated",
            json!({
                "defaultCacheDirectory": clean_path_str(&default_cache_root()),
                "activeCacheDirectory": clean_path_str(&cache_root()),
            }),
            req_id,
        );
    }

    fn map_initial_media_roots(&mut self) {
        let mut roots = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
        if roots.is_empty() {
            roots = self.detected_roots.clone();
        }
        for extra in collect_offline_and_local_project_roots(
            &self.settings.export_directory,
            self.settings.workshop_root.as_deref(),
        ) {
            if !roots.iter().any(|r| r.eq_ignore_ascii_case(&extra)) {
                roots.push(extra);
            }
        }
        for root_dir in &roots {
            let key = crate::models::canonical_path_key(root_dir);
            if key.is_empty() {
                continue;
            }
            let digest = hex::encode(Sha256::digest(key.as_bytes()));
            self.map_media_root(&format!("root-{}.wallpapervault", &digest[..12]), root_dir);
        }
        let imported_dir = imported_wallpapers_root();
        let _ = fs::create_dir_all(&imported_dir);
        self.map_media_root("imported-vault.wallpapervault", &clean_path_str(&imported_dir));

        let cache = cache_root();
        for (sub, host) in [
            ("scenes", "scenes.wallpapervault"),
            ("video-previews", "video-previews.wallpapervault"),
            ("video-clips", "video-clips.wallpapervault"),
            ("layer-studio", "layer-studio.wallpapervault"),
            ("scene-live-posters", "scene-live-posters.wallpapervault"),
            ("scene-card-clips", "scene-card-clips.wallpapervault"),
            ("upscaled", "upscaled.wallpapervault"),
        ] {
            let dir = cache.join(sub);
            let _ = fs::create_dir_all(&dir);
            self.map_media_root(host, &dir.to_string_lossy());
        }
    }

    fn map_media_root(&mut self, host: &str, directory: &str) {
        let norm = clean_path_str(Path::new(directory))
            .trim_end_matches(['\\', '/'])
            .to_string();
        if norm.is_empty() {
            return;
        }
        if let Some(existing) = self.mapped_hosts.get(host)
            && existing.eq_ignore_ascii_case(&norm) {
                return;
            }
        if let Some(wv) = &self.webview
            && let Ok(wv3) = wv.cast::<ICoreWebView2_3>() {
                let res = unsafe {
                    wv3.SetVirtualHostNameToFolderMapping(
                        &HSTRING::from(host),
                        &HSTRING::from(&norm),
                        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
                    )
                };
                if res.is_ok() {
                    self.mapped_hosts.insert(host.to_string(), norm);
                }
            }
    }

    pub fn focus_webview(&self) {
        if let Some(ctrl) = &self.controller {
            unsafe {
                let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
    }

    fn clear_dynamic_media_hosts(&mut self) {
        let dyn_hosts: Vec<String> = self
            .mapped_hosts
            .keys()
            .filter(|h| h.starts_with("media-"))
            .cloned()
            .collect();
        if let Some(wv) = &self.webview
            && let Ok(wv3) = wv.cast::<ICoreWebView2_3>() {
                for host in &dyn_hosts {
                    unsafe {
                        let _ = wv3.ClearVirtualHostNameToFolderMapping(&HSTRING::from(host.as_str()));
                    }
                }
            }
        for host in dyn_hosts {
            self.mapped_hosts.remove(&host);
        }
    }

    fn try_build_media_url(&mut self, path_str: &str) -> Option<String> {
        let clean_input = strip_verbatim_prefix(path_str);
        if clean_input.is_empty() {
            return None;
        }
        let path = Path::new(&clean_input);
        if !path.is_file() {
            return None;
        }
        let full_str = clean_path_str(path);

        for (host, root) in &self.mapped_hosts {
            if let Some(rel) = strip_root_case_insensitive(&full_str, root) {
                let encoded = encode_url_path(rel);
                return Some(format!("https://{host}/{encoded}"));
            }
        }

        let dir = Path::new(&full_str).parent()?;
        let dir_str = clean_path_str(dir).trim_end_matches(['\\', '/']).to_string();
        let mut hasher = Sha256::new();
        hasher.update(dir_str.to_lowercase().as_bytes());
        let hex_digest = hex::encode(hasher.finalize());
        let host = format!("media-{}.wallpapervault", &hex_digest[..16]);
        self.map_media_root(&host, &dir_str);
        let file_name = Path::new(&full_str).file_name()?.to_string_lossy();
        Some(format!("https://{host}/{}", urlencoding::encode(&file_name)))
    }

    fn all_workshop_roots(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for r in resolve_configured_workshop_roots(self.settings.workshop_root.as_deref())
            .into_iter()
            .chain(self.detected_roots.iter().cloned())
        {
            let k = crate::models::canonical_path_key(&r);
            if !k.is_empty() && seen.insert(k) {
                out.push(r);
            }
        }
        out
    }

    fn sync_watcher_roots(&self) {
        let configured = resolve_configured_workshop_roots(self.settings.workshop_root.as_deref());
        let target = append_managed_roots(if configured.is_empty() {
            self.detected_roots.clone()
        } else {
            configured
        });
        if let Ok(mut guard) = self.watcher_roots.lock() {
            *guard = target;
        }
        if let Ok(mut guard) = self.watcher_export_dir.lock() {
            *guard = self.settings.export_directory.clone();
        }
    }

    fn update_localsend_catalog(&self) {
        let list: Vec<WallpaperItem> = self.wallpapers.values().cloned().collect();
        self.localsend.update_catalog(&list);
    }
}

fn default_group_indices(
    session: &SceneStudioSession,
    group: &crate::models::SceneLayerGroup,
) -> HashSet<usize> {
    let default_set: HashSet<usize> = session
        .manifest
        .layers
        .iter()
        .filter(|l| l.default_visible)
        .map(|l| l.index)
        .collect();
    let filtered: HashSet<usize> = group
        .layer_indices
        .iter()
        .copied()
        .filter(|i| default_set.contains(i))
        .collect();
    if filtered.is_empty() {
        group.layer_indices.iter().copied().collect()
    } else {
        filtered
    }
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
    let safe_title = crate::actions::get_safe_file_name(&wallpaper.title, &wallpaper.workshop_id);

    match mode {
        "all-characters" => {
            fs::create_dir_all(&studio_folder).map_err(|e| e.to_string())?;
            let targets: Vec<_> = session
                .manifest
                .groups
                .iter()
                .filter(|g| matches!(g.role.as_str(), "character" | "subject"))
                .collect();
            if targets.is_empty() {
                return Err("当前壁纸未识别到独立的人物/主体分组，可直接自定义勾选图层后导出。".to_string());
            }
            let mut count = 0usize;
            for group in targets {
                let safe_g = crate::actions::get_safe_file_name(&group.title, &group.key);
                let dest = crate::actions::get_unique_destination_path(
                    &studio_folder,
                    &format!("{safe_title} - {safe_g}.png"),
                );
                let mut indices: HashSet<usize> = group
                    .layer_indices
                    .iter()
                    .copied()
                    .filter(|i| visible_set.contains(i))
                    .collect();
                if indices.is_empty() {
                    indices = default_group_indices(session, group);
                }
                let r = session.render_subset_to_png(&dest, &indices, 0, true, trim_bounds)?;
                if !r.has_pixels {
                    let _ = fs::remove_file(&dest);
                    continue;
                }
                count += 1;
            }
            Ok(format!("已批量导出 {count} 张 4K 透明角色立绘到「立绘拆解」文件夹"))
        }
        "group" => {
            let gk = group_key.ok_or_else(|| "找不到对应的图层分组。".to_string())?;
            let group = session
                .manifest
                .groups
                .iter()
                .find(|g| g.key == gk)
                .ok_or_else(|| "找不到对应的图层分组。".to_string())?;
            fs::create_dir_all(&studio_folder).map_err(|e| e.to_string())?;
            let safe_g = crate::actions::get_safe_file_name(&group.title, &group.key);
            let dest = crate::actions::get_unique_destination_path(
                &studio_folder,
                &format!("{safe_title} - {safe_g}.png"),
            );
            let mut indices: HashSet<usize> = group
                .layer_indices
                .iter()
                .copied()
                .filter(|i| visible_set.contains(i))
                .collect();
            if indices.is_empty() {
                indices = default_group_indices(session, group);
            }
            let r = session.render_subset_to_png(&dest, &indices, 0, true, trim_bounds)?;
            if !r.has_pixels {
                let _ = fs::remove_file(&dest);
                return Err(format!("分组「{}」当前没有可见像素。", group.title));
            }
            Ok(format!(
                "已导出「{}」({}×{} 透明 PNG)",
                group.title, r.width, r.height
            ))
        }
        "set-desktop" => {
            let desk_dir = crate::settings::local_app_data_root().join("AppliedDesktop");
            let _ = fs::create_dir_all(&desk_dir);
            if let Ok(entries) = fs::read_dir(&desk_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("desktop-"))
                        .unwrap_or(false)
                    {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let desk_path = desk_dir.join(format!("desktop-{}-{stamp}.png", wallpaper.workshop_id));
            session.render_subset_to_png(&desk_path, visible_set, 0, false, false)?;
            let synced = apply_custom_image(&desk_path, &format!("{} - 拆解画面", wallpaper.title))?;
            Ok(if synced {
                "已将当前拆解画面联动 Wallpaper Engine 设为桌面壁纸".to_string()
            } else {
                "已将当前拆解画面设为 Windows 桌面壁纸".to_string()
            })
        }
        "copy" => {
            let cache_dir = cache_root().join("layer-studio");
            let _ = fs::create_dir_all(&cache_dir);
            let copy_path = cache_dir.join(format!("studio-clip-{safe_title}.png"));
            let r = session.render_subset_to_png(
                &copy_path,
                visible_set,
                0,
                !include_bg,
                !include_bg && trim_bounds,
            )?;
            if !r.has_pixels {
                return Err("当前勾选图层画面为空，请至少保留一个可见图层。".to_string());
            }
            copy_media_to_clipboard(&copy_path, true)?;
            Ok(format!(
                "已复制拆解图 ({}×{} PNG) 到剪贴板",
                r.width, r.height
            ))
        }
        _ => {
            fs::create_dir_all(&studio_folder).map_err(|e| e.to_string())?;
            let suffix = if include_bg { "自定义合成" } else { "透明立绘" };
            let dest = crate::actions::get_unique_destination_path(
                &studio_folder,
                &format!("{safe_title} - {suffix}.png"),
            );
            let r = session.render_subset_to_png(
                &dest,
                visible_set,
                0,
                !include_bg,
                !include_bg && trim_bounds,
            )?;
            if !r.has_pixels {
                let _ = fs::remove_file(&dest);
                return Err("当前勾选图层画面为空，无法导出。".to_string());
            }
            let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("");
            Ok(format!("已导出 4K 拆解文件：{name} ({}×{})", r.width, r.height))
        }
    }
}

fn encode_url_path(rel: &str) -> String {
    rel.split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .map(|seg| urlencoding::encode(seg).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn calculate_distinct_workshop_bytes(items: &[WallpaperItem]) -> i64 {
    let mut seen = HashSet::new();
    let mut sum = 0i64;
    for item in items {
        if seen.insert(item.workshop_id.as_str()) {
            sum += if item.folder_size > 0 {
                item.folder_size
            } else {
                item.file_size
            };
        }
    }
    sum
}

#[allow(clippy::too_many_arguments)]
fn run_export_thread(
    tx: &mpsc::Sender<UiCommand>,
    hwnd: isize,
    targets: Vec<WallpaperItem>,
    dest: PathBuf,
    fmt: Option<String>,
    req_id: Option<String>,
    cancel: Arc<AtomicBool>,
    gen_ref: Arc<AtomicU64>,
    my_gen: u64,
) {
    match export_wallpapers(&targets, &dest, fmt.as_deref(), Some(&cancel), |msg| {
        if !cancel.load(Ordering::SeqCst) && gen_ref.load(Ordering::SeqCst) == my_gen {
            send_ui(
                tx,
                hwnd,
                UiCommand::PostJson {
                    msg_type: "wallpapers.action.result".into(),
                    payload: json!({ "message": msg }),
                    request_id: req_id.clone(),
                },
            );
        }
    }) {
        Ok((file_cnt, out_dir)) => {
            if !cancel.load(Ordering::SeqCst) && gen_ref.load(Ordering::SeqCst) == my_gen {
                send_ui(
                    tx,
                    hwnd,
                    UiCommand::PostJson {
                        msg_type: "wallpapers.action.result".into(),
                        payload: json!({
                            "message": format!("已导出 {file_cnt} 个文件到 {out_dir}"),
                            "exported": targets.len(),
                            "destination": out_dir,
                        }),
                        request_id: req_id,
                    },
                );
            }
        }
        Err(msg) => {
            if !cancel.load(Ordering::SeqCst) && gen_ref.load(Ordering::SeqCst) == my_gen {
                send_ui(
                    tx,
                    hwnd,
                    UiCommand::PostJson {
                        msg_type: "error".into(),
                        payload: json!({ "message": msg }),
                        request_id: req_id,
                    },
                );
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ProjectDirStamp {
    has_project_json: bool,
    entry_count: usize,
    total_bytes: u64,
    max_mtime_nanos: u128,
}

fn stamp_project_dir(project_dir: &Path) -> ProjectDirStamp {
    let mut has_project_json = false;
    let mut entry_count = 0usize;
    let mut total_bytes = 0u64;
    let mut max_mtime_nanos = 0u128;

    let mut stack = vec![(project_dir.to_path_buf(), 0u32)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if crate::models::is_reparse_point(&p) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            entry_count += 1;
            if let Ok(mt) = meta.modified()
                && let Ok(dur) = mt.duration_since(std::time::UNIX_EPOCH) {
                    max_mtime_nanos = max_mtime_nanos.max(dur.as_nanos());
                }
            if meta.is_dir() {
                if depth < 2 {
                    stack.push((p, depth + 1));
                }
            } else if meta.is_file() {
                total_bytes = total_bytes.saturating_add(meta.len());
                if depth == 0
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.eq_ignore_ascii_case("project.json"))
                        .unwrap_or(false)
                {
                    has_project_json = true;
                }
            }
        }
    }

    ProjectDirStamp {
        has_project_json,
        entry_count,
        total_bytes,
        max_mtime_nanos,
    }
}

fn snapshot_workshop_dirs(roots: &[String]) -> HashMap<String, ProjectDirStamp> {
    let mut map = HashMap::new();
    for root in roots {
        if let Ok(entries) = fs::read_dir(root) {
            for e in entries.flatten() {
                let p = e.path();
                if !p.is_dir() {
                    continue;
                }
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let key = format!("{}\\{}", root.trim_end_matches(['\\', '/']), name);
                map.insert(key, stamp_project_dir(&p));
            }
        }
    }
    map
}

#[allow(clippy::too_many_arguments)]
fn start_watcher_thread(
    tx: mpsc::Sender<UiCommand>,
    hwnd: isize,
    roots_lock: Arc<Mutex<Vec<String>>>,
    export_dir_lock: Arc<Mutex<String>>,
    use_hw_decode: bool,
    scan_busy: Arc<AtomicBool>,
    scan_gen: Arc<AtomicU64>,
    watcher_cancel_slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    watcher_stop: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let mut confirmed_snapshot: Option<HashMap<String, ProjectDirStamp>> = None;
        let mut pending_snapshot: Option<(HashMap<String, ProjectDirStamp>, std::time::Instant)> =
            None;

        loop {
            std::thread::sleep(std::time::Duration::from_millis(2000));
            if watcher_stop.load(Ordering::SeqCst) {
                break;
            }
            if scan_busy.load(Ordering::SeqCst) {
                pending_snapshot = None;
                continue;
            }
            let roots = roots_lock.lock().map(|g| g.clone()).unwrap_or_default();
            if roots.is_empty() {
                continue;
            }
            let cur_snapshot = snapshot_workshop_dirs(&roots);
            let Some(confirmed) = &confirmed_snapshot else {
                confirmed_snapshot = Some(cur_snapshot);
                continue;
            };
            if *confirmed == cur_snapshot {
                pending_snapshot = None;
                continue;
            }

            // Require two identical polling windows (and project.json presence for brand-new folders up to 20s)
            // before triggering a watcher scan so mid-download Steam transfers are never misread.
            let stabilized = match &pending_snapshot {
                Some((prev_pend, first_seen)) if *prev_pend == cur_snapshot => {
                    let missing_new_pj = cur_snapshot.iter().any(|(k, stamp)| {
                        !confirmed.contains_key(k) && !stamp.has_project_json
                    });
                    !missing_new_pj || first_seen.elapsed().as_secs() >= 20
                }
                _ => {
                    pending_snapshot = Some((cur_snapshot, std::time::Instant::now()));
                    continue;
                }
            };
            if !stabilized {
                continue;
            }

            if scan_busy
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                continue;
            }
            let gen_at_start = scan_gen.load(Ordering::SeqCst);
            let w_cancel = Arc::new(AtomicBool::new(false));
            if let Ok(mut guard) = watcher_cancel_slot.lock() {
                *guard = Some(w_cancel.clone());
            }

            let detected = locate_workshop_roots(None);
            let res = scan_wallpapers(
                &roots,
                true,
                false,
                true,
                use_hw_decode,
                None,
                Some(&w_cancel),
                |_| {},
                |_| {},
            );

            if let Ok(mut guard) = watcher_cancel_slot.lock() {
                *guard = None;
            }

            let aborted = w_cancel.load(Ordering::SeqCst)
                || watcher_stop.load(Ordering::SeqCst)
                || scan_gen.load(Ordering::SeqCst) != gen_at_start;
            if aborted {
                if scan_gen.load(Ordering::SeqCst) == gen_at_start {
                    scan_busy.store(false, Ordering::SeqCst);
                }
                pending_snapshot = None;
                continue;
            }

            let export_dir = export_dir_lock
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let metas = compute_items_meta(&res.items, &export_dir);
            confirmed_snapshot = Some(cur_snapshot);
            pending_snapshot = None;
            send_ui(
                &tx,
                hwnd,
                UiCommand::WatcherSyncCompleted {
                    scan_gen: gen_at_start,
                    items: res.items,
                    metas,
                    report: res.report,
                    detected_roots: detected,
                },
            );
        }
    });
}

fn strip_root_case_insensitive<'a>(full_str: &'a str, root: &str) -> Option<&'a str> {
    let root_clean = root.trim_end_matches(['\\', '/']);
    if root_clean.is_empty() {
        return None;
    }
    let mut f_chars = full_str.char_indices();
    for rc in root_clean.chars() {
        let (_, fc) = f_chars.next()?;
        let eq = fc == rc
            || ((fc == '\\' || fc == '/') && (rc == '\\' || rc == '/'))
            || fc.to_lowercase().eq(rc.to_lowercase());
        if !eq {
            return None;
        }
    }
    let (_, sep) = f_chars.next()?;
    if sep != '\\' && sep != '/' {
        return None;
    }
    let next_idx = f_chars.next().map(|(i, _)| i).unwrap_or(full_str.len());
    Some(&full_str[next_idx..])
}

fn validate_upscaled_output_path(raw: &str, upscaled_root: &Path) -> Result<PathBuf, String> {
    let root_canon = fs::canonicalize(upscaled_root).map_err(|_| "超分缓存目录无效。".to_string())?;
    let cand = fs::canonicalize(Path::new(raw.trim())).map_err(|_| "超分结果文件已失效，请重新运行超分。".to_string())?;
    if (!cand.is_file() && !cand.is_dir()) || !cand.starts_with(&root_canon) || cand == root_canon {
        return Err("超分结果路径超出受控缓存目录，拒绝访问。".into());
    }
    Ok(PathBuf::from(clean_path_str(&cand)))
}

#[allow(clippy::too_many_arguments)]
fn send_scene_in_place_updated(
    tx: &mpsc::Sender<UiCommand>, hwnd_raw: isize, ws_dir: &Path, use_hw: bool, export_dir: &str,
    request_id: Option<String>, wallpaper_id: String, message: String, apply_desktop: bool, restored: bool,
) {
    let items = scan_single_imported_dir(ws_dir, use_hw);
    let metas = compute_items_meta(&items, export_dir);
    send_ui(tx, hwnd_raw, UiCommand::SceneInPlaceUpdated { request_id, wallpaper_id, items, metas, message, apply_desktop, restored });
}

fn send_ui(tx: &mpsc::Sender<UiCommand>, hwnd_raw: isize, cmd: UiCommand) {
    let _ = tx.send(cmd);
    let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_UI_COMMAND, WPARAM(0), LPARAM(0));
    }
}

fn hash_embedded_dir(dir: &Dir<'_>, hasher: &mut Sha256) {
    for entry in dir.entries() {
        match entry {
            include_dir::DirEntry::Dir(sub) => hash_embedded_dir(sub, hasher),
            include_dir::DirEntry::File(file) => {
                let rel = file.path().to_string_lossy().replace('\\', "/");
                hasher.update(rel.as_bytes());
                hasher.update([0]);
                hasher.update((file.contents().len() as u64).to_le_bytes());
                hasher.update(file.contents());
            }
        }
    }
}

fn write_embedded_dir(dir: &Dir<'_>, target_root: &Path) -> Result<(), String> {
    for entry in dir.entries() {
        match entry {
            include_dir::DirEntry::Dir(sub) => write_embedded_dir(sub, target_root)?,
            include_dir::DirEntry::File(file) => {
                let out_path = target_root.join(file.path());
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("创建内置资源目录失败：{e}"))?;
                }
                fs::write(&out_path, file.contents())
                    .map_err(|e| format!("写入内置资源失败（{}）：{e}", out_path.display()))?;
            }
        }
    }
    Ok(())
}

fn ensure_embedded_web_assets() -> Result<PathBuf, String> {
    let mut hasher = Sha256::new();
    hash_embedded_dir(&DIST_DIR, &mut hasher);
    let full_hex = hex::encode(hasher.finalize());
    let ver_dir_name = format!("v-{}", &full_hex[..16]);

    let web_assets_root = crate::settings::local_app_data_root().join("WebAssets");
    let target = web_assets_root.join(&ver_dir_name);
    if target.join(".ready").is_file() && target.join("index.html").is_file() {
        return Ok(target);
    }

    let _ = fs::create_dir_all(&web_assets_root);
    if let Ok(entries) = fs::read_dir(&web_assets_root) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("v-") && n != ver_dir_name)
                    .unwrap_or(false)
            {
                let _ = fs::remove_dir_all(p);
            }
        }
    }

    write_embedded_dir(&DIST_DIR, &target)?;
    fs::write(target.join(".ready"), b"ok")
        .map_err(|e| format!("写入前端资源就绪标记失败：{e}"))?;
    Ok(target)
}

fn create_wv_environment(user_data_dir: &Path, browser_args: &str) -> Result<ICoreWebView2Environment, String> {
    let opts: ICoreWebView2EnvironmentOptions = {
        let raw = CoreWebView2EnvironmentOptions::default();
        unsafe {
            raw.set_additional_browser_arguments(browser_args.to_string());
        }
        raw.into()
    };

    let (tx, rx) = mpsc::channel();
    let dir_h = HSTRING::from(user_data_dir.to_string_lossy().as_ref());
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &dir_h,
                &opts,
                &handler,
            )
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |hr, env| {
            hr?;
            let _ = tx.send(env.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            Ok(())
        }),
    )
    .map_err(|e| format!("WebView2 初始化失败（请确认本机已安装 WebView2 Runtime）：{e}"))?;

    rx.recv()
        .map_err(|_| "WebView2 环境创建通道异常。".to_string())?
        .map_err(|e| format!("WebView2 环境创建错误：{e}"))
}

fn create_wv_controller(
    env: &ICoreWebView2Environment,
    hwnd: HWND,
) -> Result<ICoreWebView2Controller, String> {
    let (tx, rx) = mpsc::channel();
    let env_clone = env.clone();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            env_clone
                .CreateCoreWebView2Controller(hwnd, &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |hr, ctrl| {
            hr?;
            let _ = tx.send(ctrl.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            Ok(())
        }),
    )
    .map_err(|e| format!("WebView2 Controller 创建失败：{e}"))?;

    rx.recv()
        .map_err(|_| "WebView2 Controller 通道异常。".to_string())?
        .map_err(|e| format!("WebView2 Controller 错误：{e}"))
}

fn has_other_running_instance() -> bool {
    let cur = std::process::id();
    let Ok(snap) = (unsafe {
        windows::Win32::System::Diagnostics::ToolHelp::CreateToolhelp32Snapshot(
            windows::Win32::System::Diagnostics::ToolHelp::TH32CS_SNAPPROCESS,
            0,
        )
    }) else {
        return false;
    };
    let mut entry = windows::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W {
        dwSize: size_of::<windows::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = false;
    unsafe {
        if windows::Win32::System::Diagnostics::ToolHelp::Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID != cur {
                    let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
                    if name == "wallpull.exe" || name == "wallpapervault.exe" {
                        found = true;
                        break;
                    }
                }
                if windows::Win32::System::Diagnostics::ToolHelp::Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
    found
}

fn cleanup_stale_webview_sessions(wv_root: &Path) {
    let Ok(entries) = fs::read_dir(wv_root) else {
        return;
    };
    let cur = std::process::id();
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(pid_str) = name.strip_prefix("session-") else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == cur {
            continue;
        }
        let alive = unsafe {
            windows::Win32::System::Threading::OpenProcess(
                windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
            .ok()
            .map(|h| {
                let mut code = 0u32;
                let ok = windows::Win32::System::Threading::GetExitCodeProcess(h, &mut code).is_ok()
                    && code == 259; // STILL_ACTIVE
                let _ = windows::Win32::Foundation::CloseHandle(h);
                ok
            })
            .unwrap_or(false)
        };
        if !alive {
            let _ = fs::remove_dir_all(p);
        }
    }
}

fn read_id(payload: Option<&Value>) -> Option<String> {
    payload
        .and_then(|p| p.get("id"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
}

fn read_ids(payload: Option<&Value>) -> Vec<String> {
    let Some(p) = payload else {
        return Vec::new();
    };
    if let Some(arr) = p.get("ids").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .filter_map(|v| v.as_str().map(str::trim))
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
    }
    if let Some(single) = p.get("id").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        return vec![single.to_string()];
    }
    Vec::new()
}

fn read_layer_index_set(payload: Option<&Value>) -> HashSet<usize> {
    let mut set = HashSet::new();
    let arr = payload.and_then(|p| {
        p.get("layerIndices")
            .or_else(|| p.get("visibleLayerIndices"))
            .and_then(|v| v.as_array())
    });
    if let Some(items) = arr {
        for v in items {
            if let Some(idx) = v.as_u64() {
                set.insert(idx as usize);
            }
        }
    }
    set
}

fn is_same_studio_path(a: &Path, b: &Path) -> bool {
    clean_path_str(a).eq_ignore_ascii_case(&clean_path_str(b))
}

fn cleanup_studio_cache_dir(cache_dir: &Path, keep_path: Option<&Path>) {
    if let Ok(entries) = fs::read_dir(cache_dir) {
        for e in entries.flatten() {
            let p = e.path();
            let is_studio_png = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| (n.starts_with("studio-") || n.starts_with("desktop-")) && n.ends_with(".png"))
                .unwrap_or(false);
            if !is_studio_png {
                continue;
            }
            if keep_path.is_some_and(|kp| is_same_studio_path(&p, kp)) {
                continue;
            }
            let _ = fs::remove_file(p);
        }
    }
}

type LocalImportJob = (
    String,
    String,
    &'static str,
    Box<dyn FnOnce() -> Result<(PathBuf, String), String>>,
);

fn run_local_import_batch(
    tx: &mpsc::Sender<UiCommand>,
    hwnd: isize,
    use_hw: bool,
    export_dir: &str,
    req_id: Option<String>,
    jobs: Vec<LocalImportJob>,
) {
    let total = jobs.len();
    let mut imported_items = Vec::new();
    let mut all_metas = HashMap::new();
    let mut first_err: Option<String> = None;
    for (idx, (name, ext, media_type, task)) in jobs.into_iter().enumerate() {
        send_ui(
            tx,
            hwnd,
            UiCommand::PostJson {
                msg_type: "wallpapers.import-local.progress".into(),
                payload: json!({
                    "current": idx + 1,
                    "total": total,
                    "fileName": name,
                    "ext": ext,
                    "mediaType": media_type,
                    "percent": ((idx as f64) / (total as f64) * 100.0).round(),
                }),
                request_id: None,
            },
        );
        match task() {
            Ok((dir, _)) => {
                let scanned = scan_single_imported_dir(&dir, use_hw);
                let metas = compute_items_meta(&scanned, export_dir);
                imported_items.extend(scanned);
                all_metas.extend(metas);
            }
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    if imported_items.is_empty() {
        send_ui(
            tx,
            hwnd,
            UiCommand::PostJson {
                msg_type: "error".into(),
                payload: json!({
                    "message": first_err.unwrap_or_else(|| "未导入任何有效壁纸文件。".to_string()),
                }),
                request_id: req_id,
            },
        );
    } else {
        send_ui(
            tx,
            hwnd,
            UiCommand::LocalWallpapersImported {
                request_id: req_id,
                items: imported_items,
                metas: all_metas,
                emit_import_result: true,
            },
        );
    }
}

#[allow(dead_code)]
fn _unused_helpers_check() {
    let _ = find_executable("ffmpeg.exe");
    let _ = is_recognized_media_path(Path::new("a.png"));
    let _ = probe_or_fallback(Path::new("a.png"), None);
    let _ = extract_scene_assets;
}

#[cfg(test)]
mod tests {
    use super::{cleanup_studio_cache_dir, strip_root_case_insensitive};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn unicode_prefix_strip_handles_non_ascii_without_panic() {
        assert_eq!(
            strip_root_case_insensitive(
                r"D:\Straße\WALLPULL\431960\file.png",
                r"D:\STRASSE\wallpull"
            ),
            None
        );
        assert_eq!(
            strip_root_case_insensitive(
                r"D:\壁纸库\Über\Preview.jpg",
                r"d:\壁纸库\über"
            ),
            Some("Preview.jpg")
        );
        assert_eq!(
            strip_root_case_insensitive(r"C:\foo_bar\a.png", r"C:\foo"),
            None
        );
    }

    #[test]
    fn cleanup_studio_session_preserves_keep_path_and_removes_stale_pngs() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("wallpull_studio_cleanup_{stamp}"));
        fs::create_dir_all(&dir).expect("create temp dir");

        let keep_file = dir.join("studio-2343060304-new.png");
        let stale_file = dir.join("studio-2343060304-old.png");
        let unrelated_file = dir.join("notes.txt");
        fs::write(&keep_file, b"keep").unwrap();
        fs::write(&stale_file, b"stale").unwrap();
        fs::write(&unrelated_file, b"other").unwrap();

        cleanup_studio_cache_dir(&dir, Some(&keep_file));

        assert!(keep_file.is_file(), "newly generated preview must be preserved");
        assert!(!stale_file.exists(), "stale studio png must be removed");
        assert!(unrelated_file.is_file(), "unrelated files must remain untouched");

        cleanup_studio_cache_dir(&dir, None);
        assert!(!keep_file.exists(), "cleanup with keep_path=None removes all studio pngs");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_upscaled_output_path_blocks_escape() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let root = std::env::temp_dir().join(format!("wallpull_up_guard_{stamp}"));
        let outside = std::env::temp_dir().join(format!("wallpull_up_out_{stamp}.png"));
        let inside = root.join("ok.png");
        fs::create_dir_all(&root).unwrap();
        fs::write(&inside, b"ok").unwrap();
        fs::write(&outside, b"bad").unwrap();

        let validated = super::validate_upscaled_output_path(&inside.to_string_lossy(), &root).unwrap();
        assert!(validated.ends_with("ok.png"));
        assert!(super::validate_upscaled_output_path(&outside.to_string_lossy(), &root).is_err());

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_file(&outside);
    }
}
