use crate::actions::{format_byte_size, get_safe_file_name};
use crate::image_capture::load_oriented_image;
use crate::models::{ToolboxProgressPayload, clean_path_str};
use crate::process_runner::{CANCELLED_ERR, assign_child_to_job, remove_file_with_retry};
use crate::settings::{cache_root, local_app_data_root};
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageBuffer, Rgb};
use ort::ep::DirectML;
use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::System::LibraryLoader::SetDllDirectoryW;
use windows::core::PCWSTR;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;
use zip::ZipArchive;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
static UPSCALE_SEQ: AtomicU64 = AtomicU64::new(1);
static ORT_ENV_LOCK: OnceLock<Mutex<Option<ort::environment::Environment>>> = OnceLock::new();

const REALCUGAN_ZIP_URL: &str = "https://github.com/nihui/realcugan-ncnn-vulkan/releases/download/20220728/realcugan-ncnn-vulkan-20220728-windows.zip";
const UPSCAYL_BIN_ZIP_URL: &str = "https://github.com/upscayl/upscayl-ncnn/releases/download/20251207-174704/upscayl-bin-20251207-174704-windows.zip";
const ULTRASHARP_BIN_URL: &str = "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/ultrasharp-4x.bin";
const ULTRASHARP_PARAM_URL: &str = "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/ultrasharp-4x.param";
const NOMOS8K_BIN_URL: &str = "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xNomos8kSC.bin";
const NOMOS8K_PARAM_URL: &str = "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xNomos8kSC.param";

const ORT_DML_NUPKG_URL: &str = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg";
const DIRECTML_NUPKG_URL: &str = "https://api.nuget.org/v3-flatcontainer/microsoft.ai.directml/1.15.4/microsoft.ai.directml.1.15.4.nupkg";

const ONNX_ANIMESHARP_URL: &str = "https://huggingface.co/yuvraj108c/ComfyUI-Upscaler-Onnx/resolve/main/4x-AnimeSharp.onnx";
const ONNX_USV2_LITE_URL: &str = "https://huggingface.co/Kim2091/UltraSharpV2/resolve/main/4x-UltraSharpV2_Lite_fp32_op17.onnx";
const ONNX_USV2_FULL_URL: &str = "https://huggingface.co/Kim2091/UltraSharpV2/resolve/main/4x-UltraSharpV2_fp32_op17.onnx";
const ONNX_NOMOS2_HQ_URL: &str = "https://huggingface.co/notaneimu/onnx-image-models/resolve/main/4xNomos2_hq_dat2_fp32.onnx";

const VIDEO2X_ZIP_URL: &str = "https://github.com/k4yt3x/video2x/releases/download/6.4.0/video2x-windows-amd64.zip";
const VONNX_ANIMEVIDEO_V3_URL: &str = "https://huggingface.co/tidus2102/Real-ESRGAN/resolve/main/RealESR-AnimeVideo-v3_x4.onnx";
const VONNX_LIVEACTION_SPAN_URL: &str = "https://huggingface.co/notaneimu/onnx-image-models/resolve/main/2xLiveActionV1_SPAN_490000.onnx";
const VONNX_NOMOS_COMPACT_URL: &str = "https://huggingface.co/notaneimu/onnx-image-models/resolve/main/2xNomosUni_compact_otf_medium.onnx";
const VONNX_CLEAR_REALITY_URL: &str = "https://huggingface.co/notaneimu/onnx-image-models/resolve/main/4x-ClearRealityV1-fp32-opset17.onnx";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscalerModelInfo {
    pub id: String,
    pub engine: String,     // "vulkan" | "onnx" | "video2x" | "vonnx"
    pub media_kind: String, // "image" | "video"
    pub name: String,
    pub specialty: String,
    pub description: String,
    pub size_mb: u32,
    pub native_scale: u32,
    pub installed: bool,
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscalerStatus {
    pub tools_dir: String,
    pub vulkan_realcugan_ready: bool,
    pub vulkan_upscayl_ready: bool,
    pub onnx_runtime_ready: bool,
    pub video2x_ready: bool,
    pub models: Vec<UpscalerModelInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscalerDownloadProgress {
    pub stage: String,
    pub current_item: String,
    pub completed_items: usize,
    pub total_items: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscaleResultInfo {
    pub output_path: String,
    pub cache_rel: String,
    pub is_video: bool,
    pub width: u32,
    pub height: u32,
    pub orig_width: u32,
    pub orig_height: u32,
    pub file_size: u64,
    pub elapsed_ms: u64,
    pub engine_label: String,
    pub model_name: String,
    pub fps: Option<f64>,
    pub frame_count: Option<usize>,
    pub before_frame_rel: Option<String>,
    pub after_frame_rel: Option<String>,
}

pub fn upscaler_root() -> PathBuf {
    local_app_data_root().join("Tools").join("upscaler")
}

fn vulkan_root() -> PathBuf { upscaler_root().join("vulkan") }
fn realcugan_dir() -> PathBuf { vulkan_root().join("realcugan") }
fn realcugan_exe() -> PathBuf { realcugan_dir().join("realcugan-ncnn-vulkan.exe") }
fn upscayl_dir() -> PathBuf { vulkan_root().join("upscayl") }
fn upscayl_exe() -> PathBuf { upscayl_dir().join("upscayl-bin.exe") }
fn vulkan_models_dir() -> PathBuf { vulkan_root().join("models") }
fn vulkan_custom_dir() -> PathBuf { vulkan_root().join("custom") }

fn onnx_root() -> PathBuf { upscaler_root().join("onnx") }
fn onnx_runtime_dir() -> PathBuf { onnx_root().join("runtime") }
fn onnx_runtime_dll() -> PathBuf { onnx_runtime_dir().join("onnxruntime.dll") }
fn onnx_models_dir() -> PathBuf { onnx_root().join("models") }
fn onnx_video_models_dir() -> PathBuf { onnx_root().join("video_models") }
fn onnx_custom_dir() -> PathBuf { onnx_root().join("custom") }
fn video2x_dir() -> PathBuf { upscaler_root().join("video2x") }

fn find_file_recursive(dir: &Path, target_lower: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() { return None; }
    let Ok(rd) = fs::read_dir(dir) else { return None };
    let mut subdirs = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(target_lower)) {
                return Some(p);
            }
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }
    for sub in subdirs {
        if let Some(found) = find_file_recursive(&sub, target_lower, depth - 1) {
            return Some(found);
        }
    }
    None
}

fn find_video2x_exe() -> Option<PathBuf> {
    find_file_recursive(&video2x_dir(), "video2x.exe", 3)
}

fn is_video2x_ready() -> bool { find_video2x_exe().is_some() }

fn has_ncnn_pair(dir: &Path, stem: &str) -> bool {
    dir.join(format!("{stem}.bin")).is_file() && dir.join(format!("{stem}.param")).is_file()
}

fn is_realcugan_ready() -> bool {
    realcugan_exe().is_file() && (realcugan_dir().join("models-pro").is_dir() || realcugan_dir().join("models-se").is_dir())
}

fn is_upscayl_ready() -> bool { upscayl_exe().is_file() }
fn is_onnx_runtime_ready() -> bool { onnx_runtime_dll().is_file() }

fn infer_scale_from_name(name: &str) -> u32 {
    let low = name.to_ascii_lowercase();
    if low.contains("2x") || low.contains("x2") { 2 }
    else if low.contains("3x") || low.contains("x3") { 3 }
    else { 4 }
}

pub fn get_upscaler_status() -> UpscalerStatus {
    let rc_ready = is_realcugan_ready();
    let up_ready = is_upscayl_ready();
    let ort_ready = is_onnx_runtime_ready();
    let v2x_ready = is_video2x_ready();

    let mut models = vec![
        UpscalerModelInfo {
            id: "vulkan:realcugan-pro".into(),
            engine: "vulkan".into(),
            media_kind: "image".into(),
            name: "Real-CUGAN Pro".into(),
            specialty: "二次元首选".into(),
            description: "动漫、插画壁纸闭眼选这个！线条干净不发糊，支持手动调降噪，几秒出图".into(),
            size_mb: 44,
            native_scale: 2,
            installed: rc_ready,
            custom: false,
        },
        UpscalerModelInfo {
            id: "vulkan:ultrasharp".into(),
            engine: "vulkan".into(),
            media_kind: "image".into(),
            name: "4x-UltraSharp".into(),
            specialty: "游戏 CG 首选".into(),
            description: "3D 渲染、游戏截图、厚涂画风最推荐，画面锐利通透，几秒搞定".into(),
            size_mb: 34,
            native_scale: 4,
            installed: up_ready && has_ncnn_pair(&vulkan_models_dir(), "ultrasharp-4x"),
            custom: false,
        },
        UpscalerModelInfo {
            id: "vulkan:nomos8k".into(),
            engine: "vulkan".into(),
            media_kind: "image".into(),
            name: "4xNomos8kSC".into(),
            specialty: "风景写真首选".into(),
            description: "真实照片、自然风景、人像壁纸专用，保留皮肤与草木纹理，放大不发塑料感".into(),
            size_mb: 34,
            native_scale: 4,
            installed: up_ready && has_ncnn_pair(&vulkan_models_dir(), "4xNomos8kSC"),
            custom: false,
        },
        UpscalerModelInfo {
            id: "onnx:ultrasharp-v2-lite".into(),
            engine: "onnx".into(),
            media_kind: "image".into(),
            name: "4x-UltraSharpV2 Lite".into(),
            specialty: "综合首选 · 快且清".into(),
            description: "不知道选哪个就选它！各类壁纸通吃，画质比极速引擎更细腻，速度也比较快".into(),
            size_mb: 30,
            native_scale: 4,
            installed: ort_ready && onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx").is_file(),
            custom: false,
        },
        UpscalerModelInfo {
            id: "onnx:animesharp".into(),
            engine: "onnx".into(),
            media_kind: "image".into(),
            name: "4x-AnimeSharp".into(),
            specialty: "精细二次元".into(),
            description: "专精高清动漫插画与厚涂光影，发丝、眼神光和衣服褶皱还原特别扎实".into(),
            size_mb: 70,
            native_scale: 4,
            installed: ort_ready && onnx_models_dir().join("4x-AnimeSharp.onnx").is_file(),
            custom: false,
        },
        UpscalerModelInfo {
            id: "onnx:ultrasharp-v2".into(),
            engine: "onnx".into(),
            media_kind: "image".into(),
            name: "4x-UltraSharpV2 满血版".into(),
            specialty: "全能画质天花板".into(),
            description: "画质最顶的通用精修模型，极细微纹理都能救回来，适合精选壁纸（耗时稍久）".into(),
            size_mb: 51,
            native_scale: 4,
            installed: ort_ready && onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx").is_file(),
            custom: false,
        },
        UpscalerModelInfo {
            id: "onnx:nomos2-hq".into(),
            engine: "onnx".into(),
            media_kind: "image".into(),
            name: "4xNomos2 HQ".into(),
            specialty: "写实画质天花板".into(),
            description: "真实摄影、风景和人物的顶级精修模型，放大后光影质感最自然（耗时稍久）".into(),
            size_mb: 52,
            native_scale: 4,
            installed: ort_ready && onnx_models_dir().join("4xNomos2_hq_dat2_fp32.onnx").is_file(),
            custom: false,
        },
        // --- Dedicated Video Super-Resolution & Frame Interpolation Engine 1: Video2X 6.4.0 ---
        UpscalerModelInfo {
            id: "video2x:anime4k-fast".into(),
            engine: "video2x".into(),
            media_kind: "video".into(),
            name: "Anime4K v4 极速版".into(),
            specialty: "最快 · 几秒出片".into(),
            description: "速度最快的动漫视频提清方案，几秒到十几秒就能跑完，适合日常快速变清晰".into(),
            size_mb: 188,
            native_scale: 2,
            installed: v2x_ready,
            custom: false,
        },
        UpscalerModelInfo {
            id: "video2x:anime4k-gan".into(),
            engine: "video2x".into(),
            media_kind: "video".into(),
            name: "Anime4K v4.1 GAN".into(),
            specialty: "极速首选 · 更立体".into(),
            description: "比极速版线条更利落、画面更有层次感，同时保持很快的速度，动漫动态壁纸推荐".into(),
            size_mb: 188,
            native_scale: 2,
            installed: v2x_ready,
            custom: false,
        },
        UpscalerModelInfo {
            id: "video2x:realesr-animevideo".into(),
            engine: "video2x".into(),
            media_kind: "video".into(),
            name: "RealESR-AnimeVideo v3".into(),
            specialty: "综合首选 · 稳且快".into(),
            description: "高清视频首选！画质提升大、画面稳不闪烁，速度比下方模型快 3 倍以上，动漫通用都好用".into(),
            size_mb: 188,
            native_scale: 2,
            installed: v2x_ready,
            custom: false,
        },
        UpscalerModelInfo {
            id: "video2x:realcugan".into(),
            engine: "video2x".into(),
            media_kind: "video".into(),
            name: "Real-CUGAN 视频版".into(),
            specialty: "二次元精修 · 可降噪".into(),
            description: "最适合线条清晰的动漫壁纸，支持手动选降噪强度来消噪点，画面干净柔和".into(),
            size_mb: 188,
            native_scale: 2,
            installed: v2x_ready,
            custom: false,
        },
        UpscalerModelInfo {
            id: "video2x:rife-2x".into(),
            engine: "video2x".into(),
            media_kind: "video".into(),
            name: "RIFE v4.25 补帧".into(),
            specialty: "30 帧变 60 帧".into(),
            description: "不改分辨率，专门把 30 帧的动态壁纸丝滑翻倍成 60 帧，画面流畅度肉眼飙升".into(),
            size_mb: 188,
            native_scale: 1,
            installed: v2x_ready,
            custom: false,
        },
        // --- Dedicated Video Super-Resolution Engine 2: Lightweight DirectML ONNX Stream ---
        UpscalerModelInfo {
            id: "vonnx:animevideo-v3".into(),
            engine: "vonnx".into(),
            media_kind: "video".into(),
            name: "AnimeVideo v3 精修版".into(),
            specialty: "二次元细节备选".into(),
            description: "遇到上面两款不兼容时优先用它，动漫线条锐利清晰，但渲染耗时较长".into(),
            size_mb: 3,
            native_scale: 4,
            installed: ort_ready && onnx_video_models_dir().join("RealESR-AnimeVideo-v3_x4.onnx").is_file(),
            custom: false,
        },
        UpscalerModelInfo {
            id: "vonnx:liveaction-span".into(),
            engine: "vonnx".into(),
            media_kind: "video".into(),
            name: "2xLiveAction 实拍版".into(),
            specialty: "写实风景快速提清".into(),
            description: "专攻实拍风景、人物与写实视频的轻量模型，不挑素材、画风自然不发假".into(),
            size_mb: 2,
            native_scale: 2,
            installed: ort_ready && onnx_video_models_dir().join("2xLiveActionV1_SPAN_490000.onnx").is_file(),
            custom: false,
        },
        UpscalerModelInfo {
            id: "vonnx:nomos-compact".into(),
            engine: "vonnx".into(),
            media_kind: "video".into(),
            name: "2xNomosUni 通用版".into(),
            specialty: "3D 游戏 / 去糊块".into(),
            description: "专门修复视频压缩造成的马赛克糊块和锯齿，3D 游戏与 CG 动态壁纸效果很好".into(),
            size_mb: 3,
            native_scale: 2,
            installed: ort_ready && onnx_video_models_dir().join("2xNomosUni_compact_otf_medium.onnx").is_file(),
            custom: false,
        },
        UpscalerModelInfo {
            id: "vonnx:clear-reality-span".into(),
            engine: "vonnx".into(),
            media_kind: "video".into(),
            name: "4x-ClearReality 救糊版".into(),
            specialty: "低清老视频救星".into(),
            description: "专门拯救很糊的低画质老视频和实拍素材，直接拉高到 4K 且细节自然不塑料（较慢）".into(),
            size_mb: 2,
            native_scale: 4,
            installed: ort_ready && onnx_video_models_dir().join("4x-ClearRealityV1-fp32-opset17.onnx").is_file(),
            custom: false,
        },
    ];

    // Auto-discover custom Vulkan NCNN (.param + .bin) models
    if let Ok(entries) = fs::read_dir(vulkan_custom_dir()) {
        let mut stems = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("param"))
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                && vulkan_custom_dir().join(format!("{stem}.bin")).is_file()
            {
                stems.push(stem.to_string());
            }
        }
        stems.sort();
        for stem in stems {
            let sz = fs::metadata(vulkan_custom_dir().join(format!("{stem}.bin"))).map(|m| (m.len() / 1_048_576).max(1) as u32).unwrap_or(1);
            models.push(UpscalerModelInfo {
                id: format!("vulkan:custom:{stem}"),
                engine: "vulkan".into(),
                media_kind: "image".into(),
                name: stem.clone(),
                specialty: "自定义 NCNN 模型".into(),
                description: "从本地导入的自定义 Vulkan NCNN 模型".into(),
                size_mb: sz,
                native_scale: infer_scale_from_name(&stem),
                installed: up_ready,
                custom: true,
            });
        }
    }

    // Auto-discover custom ONNX (.onnx) models
    if let Ok(entries) = fs::read_dir(onnx_custom_dir()) {
        let mut names = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("onnx"))
                && let Some(fname) = p.file_name().and_then(|s| s.to_str())
            {
                names.push(fname.to_string());
            }
        }
        names.sort();
        for fname in names {
            let stem = Path::new(&fname).file_stem().and_then(|s| s.to_str()).unwrap_or(&fname).to_string();
            let sz = fs::metadata(onnx_custom_dir().join(&fname)).map(|m| (m.len() / 1_048_576).max(1) as u32).unwrap_or(1);
            models.push(UpscalerModelInfo {
                id: format!("onnx:custom:{fname}"),
                engine: "onnx".into(),
                media_kind: "image".into(),
                name: stem.clone(),
                specialty: "自定义 ONNX 模型".into(),
                description: "从本地导入的自定义 DirectML ONNX 模型".into(),
                size_mb: sz,
                native_scale: infer_scale_from_name(&stem),
                installed: ort_ready,
                custom: true,
            });
        }
    }

    UpscalerStatus {
        tools_dir: clean_path_str(&upscaler_root()),
        vulkan_realcugan_ready: rc_ready,
        vulkan_upscayl_ready: up_ready,
        onnx_runtime_ready: ort_ready,
        video2x_ready: v2x_ready,
        models,
    }
}

fn has_modern_system_directml() -> bool {
    if !Path::new(r"C:\Windows\System32\DirectML.dll").is_file() {
        return false;
    }
    let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") else {
        return false;
    };
    let build: String = key.get_value("CurrentBuildNumber").unwrap_or_default();
    build.trim().parse::<u32>().is_ok_and(|n| n >= 26100)
}

fn build_download_agent(proxy_url: Option<&str>, connect_secs: u64) -> Option<ureq::Agent> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(connect_secs))
        .timeout_read(Duration::from_secs(120))
        .redirects(10)
        .user_agent("WallPull/1.0.7");
    if let Some(p) = proxy_url {
        let proxy = ureq::Proxy::new(p).ok()?;
        builder = builder.proxy(proxy);
    }
    Some(builder.build())
}

fn candidate_urls(primary: &str) -> Vec<String> {
    let mut urls = vec![primary.to_string()];
    if primary.starts_with("https://github.com/") {
        urls.push(format!("https://ghfast.top/{primary}"));
        urls.push(format!("https://gh-proxy.com/{primary}"));
    } else if let Some(rest) = primary.strip_prefix("https://raw.githubusercontent.com/") {
        urls.push(format!("https://ghfast.top/{primary}"));
        urls.push(format!("https://gh-proxy.com/{primary}"));
        let mut parts = rest.splitn(4, '/');
        if let (Some(owner), Some(repo), Some(branch), Some(path)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
            && !owner.is_empty() && !repo.is_empty() && !branch.is_empty() && !path.is_empty()
        {
            urls.push(format!("https://cdn.jsdelivr.net/gh/{owner}/{repo}@{branch}/{path}"));
        }
    } else if let Some(rest) = primary.strip_prefix("https://huggingface.co/") {
        urls.push(format!("https://hf-mirror.com/{rest}"));
    }
    urls
}

fn looks_like_html_error_page(prefix: &[u8]) -> bool {
    let trimmed: Vec<u8> = prefix.iter().copied().skip_while(|b| b.is_ascii_whitespace()).take(16).collect();
    let head = String::from_utf8_lossy(&trimmed).to_ascii_lowercase();
    head.starts_with("<!doctype") || head.starts_with("<html")
}

enum DownloadEvent {
    Bytes(u64, u64),
    Retrying(usize, usize),
}

fn download_file_with_fallback<F: FnMut(DownloadEvent)>(
    primary_url: &str,
    dest: &Path,
    cancel: &AtomicBool,
    preferred_host: &mut Option<String>,
    mut on_event: F,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建下载目录：{e}"))?;
    }

    let mut urls = candidate_urls(primary_url);
    // Prioritize whichever mirror host already succeeded earlier in this batch
    if let Some(ref pref) = *preferred_host
        && let Some(pos) = urls.iter().position(|u| u.contains(pref.as_str()))
        && pos > 0
    {
        let chosen = urls.remove(pos);
        urls.insert(0, chosen);
    }

    let sys_proxy = crate::updater::detect_system_proxy();
    let inactive_proxy = if sys_proxy.is_none() { crate::updater::detect_inactive_registry_proxy() } else { None };
    let direct_agent = build_download_agent(None, 15);
    let sys_proxy_agent = sys_proxy.as_deref().and_then(|p| build_download_agent(Some(p), 12));
    let inactive_proxy_agent = inactive_proxy.as_deref().and_then(|p| build_download_agent(Some(p), 5));

    const MAX_ROUNDS: usize = 3;
    let mut last_err = String::new();

    for round in 1..=MAX_ROUNDS {
        if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
        if round > 1 {
            on_event(DownloadEvent::Retrying(round, MAX_ROUNDS));
            let wait_ms = if round == 2 { 800 } else { 1800 };
            for _ in 0..(wait_ms / 100) {
                if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        let mut attempts: Vec<(&str, &str, &ureq::Agent)> = Vec::new();
        for (u_idx, url) in urls.iter().enumerate() {
            let is_primary = url == primary_url;
            if is_primary {
                if let Some(ref a) = sys_proxy_agent {
                    attempts.push((url.as_str(), "系统代理", a));
                }
                if let Some(ref a) = direct_agent {
                    attempts.push((url.as_str(), "直连", a));
                }
                if let Some(ref a) = inactive_proxy_agent {
                    attempts.push((url.as_str(), "本机代理", a));
                }
            } else {
                let tag = if u_idx == 0 { "优选镜像" } else { "加速镜像" };
                if let Some(ref a) = direct_agent {
                    attempts.push((url.as_str(), tag, a));
                }
                if let Some(ref a) = sys_proxy_agent {
                    attempts.push((url.as_str(), "代理镜像", a));
                }
            }
        }

        for (url, route, agent) in attempts {
            if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
            let part = dest.with_extension("part");
            remove_file_with_retry(&part);
            let resp = match agent.get(url).call() {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("[{route}] {e}");
                    continue;
                }
            };
            let total = resp.header("Content-Length").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            let mut reader = resp.into_reader();
            let mut file = File::create(&part).map_err(|e| format!("创建临时下载文件失败：{e}"))?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut header_sample = Vec::<u8>::with_capacity(64);
            let mut downloaded = 0u64;
            let mut last_tick = Instant::now() - Duration::from_secs(1);
            let copy_res: Result<(), String> = loop {
                if cancel.load(Ordering::SeqCst) { break Err(CANCELLED_ERR.to_string()); }
                match reader.read(&mut buf) {
                    Ok(0) => break Ok(()),
                    Ok(n) => {
                        if header_sample.len() < 64 {
                            let need = (64 - header_sample.len()).min(n);
                            header_sample.extend_from_slice(&buf[..need]);
                        }
                        if let Err(e) = file.write_all(&buf[..n]) { break Err(format!("写入下载数据失败：{e}")); }
                        downloaded += n as u64;
                        if last_tick.elapsed() >= Duration::from_millis(120) {
                            last_tick = Instant::now();
                            on_event(DownloadEvent::Bytes(downloaded, total));
                        }
                    }
                    Err(e) => break Err(format!("[{route}] 网络传输中断：{e}")),
                }
            };
            drop(file);
            if let Err(err) = copy_res {
                remove_file_with_retry(&part);
                if err == CANCELLED_ERR { return Err(CANCELLED_ERR.to_string()); }
                last_err = err;
                continue;
            }
            if downloaded == 0 || (total > 0 && downloaded < total) {
                remove_file_with_retry(&part);
                last_err = format!("[{route}] 文件下载不完整（{downloaded}/{total} 字节）");
                continue;
            }
            if downloaded < 65_536 && looks_like_html_error_page(&header_sample) {
                remove_file_with_retry(&part);
                last_err = format!("[{route}] 下载源返回了异常网页而非模型文件");
                continue;
            }
            on_event(DownloadEvent::Bytes(downloaded, total.max(downloaded)));
            if dest.exists() { remove_file_with_retry(dest); }
            fs::rename(&part, dest).or_else(|_| {
                fs::copy(&part, dest).map(|_| ()).inspect(|_| remove_file_with_retry(&part))
            }).map_err(|e| {
                remove_file_with_retry(&part);
                format!("保存下载文件失败：{e}")
            })?;
            // Remember winning mirror host for subsequent downloads in this batch
            for host in ["ghfast.top", "gh-proxy.com", "cdn.jsdelivr.net", "hf-mirror.com"] {
                if url.contains(host) {
                    *preferred_host = Some(host.to_string());
                    break;
                }
            }
            return Ok(());
        }
    }
    Err(if last_err.is_empty() {
        "下载模型失败，请检查网络或代理设置后重试。".to_string()
    } else {
        format!("下载失败（已自动重试 {MAX_ROUNDS} 轮并切换多线路）：{last_err}")
    })
}

fn extract_zip_strip_root(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建解压目录失败：{e}"))?;
    let file = File::open(zip_path).map_err(|e| format!("打开压缩包失败：{e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("解析压缩包失败：{e}"))?;

    // Check if all entries share a single top-level directory
    let mut top_dirs = HashSet::new();
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            let norm = entry.name().replace('\\', "/");
            if let Some(first) = norm.split('/').next().filter(|s| !s.is_empty()) {
                top_dirs.insert(first.to_string());
            }
        }
    }
    let strip_prefix = (top_dirs.len() == 1).then(|| format!("{}/", top_dirs.into_iter().next().unwrap_or_default()));

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("读取压缩条目失败：{e}"))?;
        let raw_name = entry.name().replace('\\', "/");
        let rel = if let Some(ref pfx) = strip_prefix {
            raw_name.strip_prefix(pfx).unwrap_or(&raw_name)
        } else {
            &raw_name
        };
        if rel.is_empty() || rel.starts_with('/') || rel.contains("..") { continue; }
        let out_path = dest_dir.join(rel);
        if entry.is_dir() {
            let _ = fs::create_dir_all(&out_path);
        } else {
            if let Some(p) = out_path.parent() { let _ = fs::create_dir_all(p); }
            let mut out_file = File::create(&out_path).map_err(|e| format!("解压写入失败：{e}"))?;
            std::io::copy(&mut entry, &mut out_file).map_err(|e| format!("解压复制失败：{e}"))?;
        }
    }
    Ok(())
}

fn extract_dll_from_nupkg(nupkg_path: &Path, dll_name: &str, dest_dll: &Path) -> Result<(), String> {
    if let Some(parent) = dest_dll.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建运行时目录失败：{e}"))?;
    }
    let file = File::open(nupkg_path).map_err(|e| format!("打开运行时包失败：{e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("解析运行时包失败：{e}"))?;
    let target_low = dll_name.to_ascii_lowercase();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("读取运行时条目失败：{e}"))?;
        let norm = entry.name().replace('\\', "/").to_ascii_lowercase();
        let is_win_x64 = norm.contains("win-x64") || norm.contains("x64/");
        if is_win_x64 && norm.ends_with(&format!("/{target_low}")) {
            let tmp = dest_dll.with_extension("dll.part");
            let mut out = File::create(&tmp).map_err(|e| format!("写入 {dll_name} 失败：{e}"))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| format!("提取 {dll_name} 失败：{e}"))?;
            drop(out);
            if dest_dll.exists() { remove_file_with_retry(dest_dll); }
            fs::rename(&tmp, dest_dll).map_err(|e| format!("替换 {dll_name} 失败：{e}"))?;
            return Ok(());
        }
    }
    Err(format!("在下载的运行时包中未找到 win-x64/{dll_name}。"))
}

enum DownloadJob {
    ZipExtract { label: String, url: String, dest_dir: PathBuf },
    NugetDll { label: String, url: String, dll_name: String, dest_dll: PathBuf },
    SingleFile { label: String, url: String, dest_file: PathBuf },
}

pub fn expand_download_targets(raw_targets: &[String]) -> Vec<String> {
    let mut set = HashSet::new();
    let mut out = Vec::new();
    let mut push = |id: &str| {
        if set.insert(id.to_string()) { out.push(id.to_string()); }
    };
    for raw in raw_targets {
        match raw.as_str() {
            "all" => {
                for id in [
                    "vulkan:realcugan-pro", "vulkan:ultrasharp", "vulkan:nomos8k",
                    "onnx:ultrasharp-v2-lite", "onnx:animesharp", "onnx:ultrasharp-v2", "onnx:nomos2-hq",
                ] { push(id); }
            }
            "engine:vulkan" => {
                for id in ["vulkan:realcugan-pro", "vulkan:ultrasharp", "vulkan:nomos8k"] { push(id); }
            }
            "engine:onnx" => {
                for id in ["onnx:ultrasharp-v2-lite", "onnx:animesharp", "onnx:ultrasharp-v2", "onnx:nomos2-hq"] { push(id); }
            }
            "engine:video2x" => {
                push("video2x:anime4k-fast");
            }
            "engine:vonnx" => {
                for id in ["vonnx:animevideo-v3", "vonnx:liveaction-span", "vonnx:nomos-compact", "vonnx:clear-reality-span"] { push(id); }
            }
            "video:all" => {
                for id in [
                    "video2x:anime4k-fast",
                    "vonnx:animevideo-v3", "vonnx:liveaction-span", "vonnx:nomos-compact", "vonnx:clear-reality-span",
                ] { push(id); }
            }
            other => push(other),
        }
    }
    out
}

pub fn download_upscaler_targets<F: FnMut(UpscalerDownloadProgress)>(
    raw_targets: &[String],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<UpscalerStatus, String> {
    let targets = expand_download_targets(raw_targets);
    if targets.is_empty() { return Err("请先选择要下载的超分引擎或模型。".to_string()); }

    let mut jobs: Vec<DownloadJob> = Vec::new();
    let need_upscayl_bin = targets.iter().any(|t| matches!(t.as_str(), "vulkan:ultrasharp" | "vulkan:nomos8k") || t.starts_with("vulkan:custom:"));
    let need_onnx_rt = targets.iter().any(|t| t.starts_with("onnx:") || t.starts_with("vonnx:"));
    let need_video2x = targets.iter().any(|t| t.starts_with("video2x:"));

    if need_upscayl_bin && !is_upscayl_ready() {
        jobs.push(DownloadJob::ZipExtract {
            label: "Vulkan 推理引擎 (upscayl-ncnn)".into(),
            url: UPSCAYL_BIN_ZIP_URL.into(),
            dest_dir: upscayl_dir(),
        });
    }
    if need_video2x && !is_video2x_ready() {
        jobs.push(DownloadJob::ZipExtract {
            label: "Video2X 6.4 原生视频超分/补帧引擎".into(),
            url: VIDEO2X_ZIP_URL.into(),
            dest_dir: video2x_dir(),
        });
    }
    if need_onnx_rt && !is_onnx_runtime_ready() {
        jobs.push(DownloadJob::NugetDll {
            label: "DirectML ONNX 运行时".into(),
            url: ORT_DML_NUPKG_URL.into(),
            dll_name: "onnxruntime.dll".into(),
            dest_dll: onnx_runtime_dll(),
        });
        if !onnx_runtime_dir().join("DirectML.dll").is_file() && !has_modern_system_directml() {
            jobs.push(DownloadJob::NugetDll {
                label: "Microsoft DirectML GPU 库".into(),
                url: DIRECTML_NUPKG_URL.into(),
                dll_name: "DirectML.dll".into(),
                dest_dll: onnx_runtime_dir().join("DirectML.dll"),
            });
        }
    }

    for id in &targets {
        match id.as_str() {
            "vulkan:realcugan-pro" if !is_realcugan_ready() => {
                jobs.push(DownloadJob::ZipExtract {
                    label: "Real-CUGAN Pro 引擎与二次元模型".into(),
                    url: REALCUGAN_ZIP_URL.into(),
                    dest_dir: realcugan_dir(),
                });
            }
            "vulkan:ultrasharp" if !has_ncnn_pair(&vulkan_models_dir(), "ultrasharp-4x") => {
                jobs.push(DownloadJob::SingleFile {
                    label: "4x-UltraSharp 模型结构".into(),
                    url: ULTRASHARP_PARAM_URL.into(),
                    dest_file: vulkan_models_dir().join("ultrasharp-4x.param"),
                });
                jobs.push(DownloadJob::SingleFile {
                    label: "4x-UltraSharp 模型权重".into(),
                    url: ULTRASHARP_BIN_URL.into(),
                    dest_file: vulkan_models_dir().join("ultrasharp-4x.bin"),
                });
            }
            "vulkan:nomos8k" if !has_ncnn_pair(&vulkan_models_dir(), "4xNomos8kSC") => {
                jobs.push(DownloadJob::SingleFile {
                    label: "4xNomos8kSC 模型结构".into(),
                    url: NOMOS8K_PARAM_URL.into(),
                    dest_file: vulkan_models_dir().join("4xNomos8kSC.param"),
                });
                jobs.push(DownloadJob::SingleFile {
                    label: "4xNomos8kSC 模型权重".into(),
                    url: NOMOS8K_BIN_URL.into(),
                    dest_file: vulkan_models_dir().join("4xNomos8kSC.bin"),
                });
            }
            "onnx:ultrasharp-v2-lite" if !onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "4x-UltraSharpV2 Lite (ONNX)".into(),
                    url: ONNX_USV2_LITE_URL.into(),
                    dest_file: onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx"),
                });
            }
            "onnx:animesharp" if !onnx_models_dir().join("4x-AnimeSharp.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "4x-AnimeSharp (ONNX)".into(),
                    url: ONNX_ANIMESHARP_URL.into(),
                    dest_file: onnx_models_dir().join("4x-AnimeSharp.onnx"),
                });
            }
            "onnx:ultrasharp-v2" if !onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "4x-UltraSharpV2 满血版 (DAT2)".into(),
                    url: ONNX_USV2_FULL_URL.into(),
                    dest_file: onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx"),
                });
            }
            "onnx:nomos2-hq" if !onnx_models_dir().join("4xNomos2_hq_dat2_fp32.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "4xNomos2 HQ (DAT2)".into(),
                    url: ONNX_NOMOS2_HQ_URL.into(),
                    dest_file: onnx_models_dir().join("4xNomos2_hq_dat2_fp32.onnx"),
                });
            }
            "vonnx:animevideo-v3" if !onnx_video_models_dir().join("RealESR-AnimeVideo-v3_x4.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "AnimeVideo v3 视频超分模型 (ONNX)".into(),
                    url: VONNX_ANIMEVIDEO_V3_URL.into(),
                    dest_file: onnx_video_models_dir().join("RealESR-AnimeVideo-v3_x4.onnx"),
                });
            }
            "vonnx:liveaction-span" if !onnx_video_models_dir().join("2xLiveActionV1_SPAN_490000.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "2xLiveAction SPAN 写实视频模型".into(),
                    url: VONNX_LIVEACTION_SPAN_URL.into(),
                    dest_file: onnx_video_models_dir().join("2xLiveActionV1_SPAN_490000.onnx"),
                });
            }
            "vonnx:nomos-compact" if !onnx_video_models_dir().join("2xNomosUni_compact_otf_medium.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "2xNomosUni Compact 通用视频模型".into(),
                    url: VONNX_NOMOS_COMPACT_URL.into(),
                    dest_file: onnx_video_models_dir().join("2xNomosUni_compact_otf_medium.onnx"),
                });
            }
            "vonnx:clear-reality-span" if !onnx_video_models_dir().join("4x-ClearRealityV1-fp32-opset17.onnx").is_file() => {
                jobs.push(DownloadJob::SingleFile {
                    label: "4x-ClearReality SPAN 视频模型".into(),
                    url: VONNX_CLEAR_REALITY_URL.into(),
                    dest_file: onnx_video_models_dir().join("4x-ClearRealityV1-fp32-opset17.onnx"),
                });
            }
            _ => {}
        }
    }

    let total_jobs = jobs.len();
    if total_jobs == 0 {
        return Ok(get_upscaler_status());
    }

    let tmp_dir = upscaler_root().join(".tmp_downloads");
    let _ = fs::create_dir_all(&tmp_dir);
    let mut preferred_host: Option<String> = None;

    for (idx, job) in jobs.into_iter().enumerate() {
        if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
        match job {
            DownloadJob::ZipExtract { label, url, dest_dir } => {
                let archive = tmp_dir.join(format!("pkg_{idx}.zip"));
                download_file_with_fallback(&url, &archive, cancel, &mut preferred_host, |ev| match ev {
                    DownloadEvent::Bytes(dl, tot) => {
                        let frac = if tot > 0 { dl as f64 / tot as f64 } else { 0.35 };
                        on_progress(UpscalerDownloadProgress {
                            stage: "downloading".into(),
                            current_item: label.clone(),
                            completed_items: idx,
                            total_items: total_jobs,
                            downloaded_bytes: dl,
                            total_bytes: tot,
                            percent: (((idx as f64 + frac * 0.9) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                        });
                    }
                    DownloadEvent::Retrying(round, max_r) => {
                        on_progress(UpscalerDownloadProgress {
                            stage: "retrying".into(),
                            current_item: format!("网络波动，正在自动重试 ({round}/{max_r}) · {label}"),
                            completed_items: idx,
                            total_items: total_jobs,
                            downloaded_bytes: 0,
                            total_bytes: 0,
                            percent: (((idx as f64) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                        });
                    }
                })?;
                on_progress(UpscalerDownloadProgress {
                    stage: "extracting".into(),
                    current_item: format!("正在解压 {label}…"),
                    completed_items: idx,
                    total_items: total_jobs,
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    percent: (((idx as f64 + 0.95) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                });
                extract_zip_strip_root(&archive, &dest_dir)?;
                remove_file_with_retry(&archive);
            }
            DownloadJob::NugetDll { label, url, dll_name, dest_dll } => {
                let nupkg = tmp_dir.join(format!("nuget_{idx}.nupkg"));
                download_file_with_fallback(&url, &nupkg, cancel, &mut preferred_host, |ev| match ev {
                    DownloadEvent::Bytes(dl, tot) => {
                        let frac = if tot > 0 { dl as f64 / tot as f64 } else { 0.35 };
                        on_progress(UpscalerDownloadProgress {
                            stage: "downloading".into(),
                            current_item: label.clone(),
                            completed_items: idx,
                            total_items: total_jobs,
                            downloaded_bytes: dl,
                            total_bytes: tot,
                            percent: (((idx as f64 + frac * 0.9) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                        });
                    }
                    DownloadEvent::Retrying(round, max_r) => {
                        on_progress(UpscalerDownloadProgress {
                            stage: "retrying".into(),
                            current_item: format!("网络波动，正在自动重试 ({round}/{max_r}) · {label}"),
                            completed_items: idx,
                            total_items: total_jobs,
                            downloaded_bytes: 0,
                            total_bytes: 0,
                            percent: (((idx as f64) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                        });
                    }
                })?;
                on_progress(UpscalerDownloadProgress {
                    stage: "extracting".into(),
                    current_item: format!("正在安装 {dll_name}…"),
                    completed_items: idx,
                    total_items: total_jobs,
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    percent: (((idx as f64 + 0.95) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                });
                extract_dll_from_nupkg(&nupkg, &dll_name, &dest_dll)?;
                remove_file_with_retry(&nupkg);
            }
            DownloadJob::SingleFile { label, url, dest_file } => {
                download_file_with_fallback(&url, &dest_file, cancel, &mut preferred_host, |ev| match ev {
                    DownloadEvent::Bytes(dl, tot) => {
                        let frac = if tot > 0 { dl as f64 / tot as f64 } else { 0.35 };
                        on_progress(UpscalerDownloadProgress {
                            stage: "downloading".into(),
                            current_item: label.clone(),
                            completed_items: idx,
                            total_items: total_jobs,
                            downloaded_bytes: dl,
                            total_bytes: tot,
                            percent: (((idx as f64 + frac) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                        });
                    }
                    DownloadEvent::Retrying(round, max_r) => {
                        on_progress(UpscalerDownloadProgress {
                            stage: "retrying".into(),
                            current_item: format!("网络波动，正在自动重试 ({round}/{max_r}) · {label}"),
                            completed_items: idx,
                            total_items: total_jobs,
                            downloaded_bytes: 0,
                            total_bytes: 0,
                            percent: (((idx as f64) / total_jobs as f64) * 100.0).clamp(1.0, 99.0),
                        });
                    }
                })?;
            }
        }
    }
    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(get_upscaler_status())
}

pub fn import_custom_upscaler_models() -> Result<(usize, UpscalerStatus), String> {
    let Some(paths) = rfd::FileDialog::new()
        .add_filter("超分模型 (.onnx / .param / .bin)", &["onnx", "param", "bin"])
        .pick_files()
    else {
        return Ok((0, get_upscaler_status()));
    };
    let mut imported = 0usize;
    for p in paths {
        if !p.is_file() { continue; }
        let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else { continue };
        match ext.as_str() {
            "onnx" => {
                let dir = onnx_custom_dir();
                fs::create_dir_all(&dir).map_err(|e| format!("创建 ONNX 自定义目录失败：{e}"))?;
                fs::copy(&p, dir.join(fname)).map_err(|e| format!("导入 {fname} 失败：{e}"))?;
                imported += 1;
            }
            "param" | "bin" => {
                let dir = vulkan_custom_dir();
                fs::create_dir_all(&dir).map_err(|e| format!("创建 NCNN 自定义目录失败：{e}"))?;
                fs::copy(&p, dir.join(fname)).map_err(|e| format!("导入 {fname} 失败：{e}"))?;
                // Also auto-copy companion .bin / .param from the same folder if present
                let sibling_ext = if ext == "param" { "bin" } else { "param" };
                let sibling = p.with_extension(sibling_ext);
                if sibling.is_file() && let Some(s_name) = sibling.file_name() {
                    let _ = fs::copy(&sibling, dir.join(s_name));
                }
                imported += 1;
            }
            _ => {}
        }
    }
    Ok((imported, get_upscaler_status()))
}

fn is_vulkan_info_noise(line: &str) -> bool {
    line.contains("queueC=")
        || line.contains("queueG=")
        || line.contains("fp16-p/s/a=")
        || line.contains("int8-p/s/a=")
        || line.contains("[FFmpeg] [libx264")
        || line.starts_with("frame=")
}

fn is_priority_engine_error(line: &str) -> bool {
    let low = line.to_ascii_lowercase();
    low.contains("[error]")
        || low.contains("[critical]")
        || low.contains("failed to")
        || low.contains("error parsing")
        || low.contains("not found")
        || low.contains("invalid")
        || low.contains("vk") && low.contains("fail")
}

fn push_capped_tail(buf: &mut VecDeque<String>, line: String, cap: usize) {
    if buf.len() >= cap {
        buf.pop_front();
    }
    buf.push_back(line);
}

fn normalize_realcugan_video_denoise(scale: u32, denoise_level: i32) -> i32 {
    // Video2X 6.4.0 models-se ships up2x with denoise 0/1/2/3 and up4x with denoise 0 (conservative) / 3 (denoise3x) only.
    if scale >= 4 {
        if denoise_level >= 2 { 3 } else { 0 }
    } else {
        denoise_level.clamp(0, 3)
    }
}

fn run_cli_upscaler<F: FnMut(f64)>(
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    cancel: &AtomicBool,
    mut on_pct: F,
) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(d) = cwd { cmd.current_dir(d); }
    let mut child = cmd.spawn().map_err(|e| format!("启动超分引擎失败：{e}"))?;
    assign_child_to_job(&child);

    let stderr = child.stderr.take();
    let err_lines = std::sync::Arc::new(Mutex::new(VecDeque::<String>::new()));
    let pct_bits = std::sync::Arc::new(AtomicU64::new(0));
    let reader_handle = stderr.and_then(|s| {
        let lines_arc = err_lines.clone();
        let pct_arc = pct_bits.clone();
        std::thread::Builder::new().name("wallpull-up-stderr".into()).spawn(move || {
            let mut reader = BufReader::new(s);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let trimmed = line.trim();
                if let Some(pos) = trimmed.find('%') {
                    let before = trimmed[..pos].trim();
                    let num_str: String = before.chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>().chars().rev().collect();
                    if let Ok(v) = num_str.parse::<f64>() && (0.0..=100.0).contains(&v) {
                        pct_arc.store(v.to_bits(), Ordering::Relaxed);
                    }
                } else if !trimmed.is_empty() && !is_vulkan_info_noise(trimmed)
                    && let Ok(mut g) = lines_arc.lock()
                {
                    push_capped_tail(&mut g, trimmed.to_string(), 8);
                }
                line.clear();
            }
        }).ok()
    });

    let started = Instant::now();
    let mut last_pct = 0.0f64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = reader_handle { let _ = h.join(); }
            return Err(CANCELLED_ERR.to_string());
        }
        if started.elapsed() > Duration::from_secs(600) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = reader_handle { let _ = h.join(); }
            return Err("AI 超分处理超时。".to_string());
        }
        let cur_pct = f64::from_bits(pct_bits.load(Ordering::Relaxed));
        if cur_pct > last_pct {
            last_pct = cur_pct;
            on_pct(cur_pct);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if let Some(h) = reader_handle { let _ = h.join(); }
                if status.success() { return Ok(()); }
                let detail = err_lines.lock().ok().map(|g| g.iter().cloned().collect::<Vec<_>>().join(" | ")).unwrap_or_default();
                return Err(if !detail.is_empty() { format!("超分引擎报错：{detail}") } else { "超分引擎异常退出。".to_string() });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("等待超分引擎失败：{e}"));
            }
        }
    }
}

fn ensure_onnx_env() -> Result<ort::environment::Environment, String> {
    let lock = ORT_ENV_LOCK.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().map_err(|_| "ONNX 环境锁异常。".to_string())?;
    if let Some(ref env) = *guard {
        return Ok(env.clone());
    }
    let rt_dir = onnx_runtime_dir();
    let dll = onnx_runtime_dll();
    if !dll.is_file() {
        return Err("尚未安装 DirectML ONNX 运行时，请先点击下载安装。".to_string());
    }
    // Add runtime folder to Win32 DLL search path so `onnxruntime.dll` resolves sibling `DirectML.dll`.
    let wide: Vec<u16> = rt_dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated UTF-16 valid for the call duration.
    unsafe { let _ = SetDllDirectoryW(PCWSTR(wide.as_ptr())); }

    let built = ort::init_from(&dll)
        .map_err(|e| format!("初始化 ONNX 运行时失败：{e}"))?
        .with_name("WallPullUpscaler")
        .build()
        .map_err(|e| format!("创建 ONNX 推理环境失败：{e}"))?;
    *guard = Some(built.clone());
    Ok(built)
}

fn build_onnx_directml_session(model_path: &Path) -> Result<Session, String> {
    let env = ensure_onnx_env()?;
    Session::builder(&env)
        .map_err(|e| format!("创建 ONNX 会话构建器失败：{e}"))?
        .with_memory_pattern(false)
        .map_err(|e| format!("配置 DirectML 显存模式失败：{e}"))?
        .with_parallel_execution(false)
        .map_err(|e| format!("配置 DirectML 顺序执行失败：{e}"))?
        .with_execution_providers([DirectML::default().build()])
        .map_err(|e| format!("启用 DirectML GPU 加速失败：{e}"))?
        .commit_from_file(model_path)
        .map_err(|e| format!("加载 ONNX 模型失败：{e}"))
}

fn run_onnx_tiled_with_session<F: FnMut(usize, usize)>(
    session: &mut Session,
    rgb: &ImageBuffer<Rgb<u8>, Vec<u8>>,
    tile_size: u32,
    cancel: &AtomicBool,
    mut on_tile: F,
) -> Result<ImageBuffer<Rgb<u8>, Vec<u8>>, String> {
    let (img_w, img_h) = rgb.dimensions();
    let tile = tile_size.clamp(128, 512);
    let pad = 16u32;

    let tiles_x = img_w.div_ceil(tile);
    let tiles_y = img_h.div_ceil(tile);
    let total_tiles = (tiles_x * tiles_y) as usize;

    let mut detected_scale: Option<u32> = None;
    let mut out_img: Option<ImageBuffer<Rgb<u8>, Vec<u8>>> = None;
    let mut done_tiles = 0usize;

    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERR.to_string());
            }
            let x0 = tx * tile;
            let y0 = ty * tile;
            let x1 = (x0 + tile).min(img_w);
            let y1 = (y0 + tile).min(img_h);

            let px0 = x0.saturating_sub(pad);
            let py0 = y0.saturating_sub(pad);
            let px1 = (x1 + pad).min(img_w);
            let py1 = (y1 + pad).min(img_h);
            let in_w = (px1 - px0) as usize;
            let in_h = (py1 - py0) as usize;

            let plane = in_h * in_w;
            let mut input_data = vec![0.0f32; 3 * plane];
            for r in 0..in_h {
                for c in 0..in_w {
                    let p = rgb.get_pixel(px0 + c as u32, py0 + r as u32);
                    let idx = r * in_w + c;
                    input_data[idx] = f32::from(p[0]) / 255.0;
                    input_data[plane + idx] = f32::from(p[1]) / 255.0;
                    input_data[2 * plane + idx] = f32::from(p[2]) / 255.0;
                }
            }

            let tensor = Tensor::from_array(([1usize, 3, in_h, in_w], input_data))
                .map_err(|e| format!("构建推理张量失败：{e}"))?;
            let outputs = session.run(ort::inputs![tensor])
                .map_err(|e| format!("ONNX DirectML 推理失败：{e}"))?;
            let (out_shape, out_data) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("读取推理输出失败：{e}"))?;

            if out_shape.len() != 4 || out_shape[1] < 3 {
                return Err("该 ONNX 模型输出格式不受支持（需要 NCHW RGB 图像超分模型）。".to_string());
            }
            let out_h = out_shape[2] as usize;
            let out_w = out_shape[3] as usize;
            let scale = *detected_scale.get_or_insert_with(|| ((out_w as f32 / in_w as f32).round() as u32).clamp(1, 8));
            let canvas = out_img.get_or_insert_with(|| ImageBuffer::new(img_w * scale, img_h * scale));

            let out_plane = out_h * out_w;
            let crop_x = (x0 - px0) * scale;
            let crop_y = (y0 - py0) * scale;
            let copy_w = (x1 - x0) * scale;
            let copy_h = (y1 - y0) * scale;

            for r in 0..copy_h {
                let sr = (crop_y + r) as usize;
                let dr = y0 * scale + r;
                if sr >= out_h || dr >= canvas.height() { continue; }
                for c in 0..copy_w {
                    let sc = (crop_x + c) as usize;
                    let dc = x0 * scale + c;
                    if sc >= out_w || dc >= canvas.width() { continue; }
                    let idx = sr * out_w + sc;
                    let r8 = (out_data[idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let g8 = (out_data[out_plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let b8 = (out_data[2 * out_plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    canvas.put_pixel(dc, dr, Rgb([r8, g8, b8]));
                }
            }

            done_tiles += 1;
            on_tile(done_tiles, total_tiles);
        }
    }

    out_img.ok_or_else(|| "推理未生成有效图像。".to_string())
}

fn run_onnx_tiled_upscale<F: FnMut(usize, usize)>(
    src_img: &DynamicImage,
    model_path: &Path,
    tile_size: u32,
    cancel: &AtomicBool,
    on_tile: F,
) -> Result<DynamicImage, String> {
    let mut session = build_onnx_directml_session(model_path)?;
    let rgb = src_img.to_rgb8();
    run_onnx_tiled_with_session(&mut session, &rgb, tile_size, cancel, on_tile)
        .map(DynamicImage::ImageRgb8)
}

pub fn run_ai_upscale<F: FnMut(ToolboxProgressPayload)>(
    source_image: &Path,
    model_id: &str,
    target_scale: u32,
    denoise_level: i32,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<UpscaleResultInfo, String> {
    if !source_image.is_file() {
        return Err("找不到要超分修复的源图片文件。".to_string());
    }
    let started = Instant::now();
    let src_img = load_oriented_image(source_image)?;
    let (orig_w, orig_h) = src_img.dimensions();
    let req_scale = if target_scale <= 2 { 2 } else { 4 };

    let out_dir = cache_root().join("upscaled");
    fs::create_dir_all(&out_dir).map_err(|e| format!("无法创建超分缓存目录：{e}"))?;
    let seq = UPSCALE_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = get_safe_file_name(source_image.file_stem().and_then(|s| s.to_str()).unwrap_or("wallpaper"), "wallpaper");
    let final_png = out_dir.join(format!("{stem}_up{req_scale}x_{}_{seq}.png", std::process::id()));
    let tmp_in = out_dir.join(format!(".in_{}_{seq}.png", std::process::id()));
    let tmp_raw_out = out_dir.join(format!(".raw_{}_{seq}.png", std::process::id()));

    let (engine_label, model_name): (&str, String) = if model_id.starts_with("vulkan:") {
        src_img.save(&tmp_in).map_err(|e| format!("准备临时输入图失败：{e}"))?;
        let run_res = match model_id {
            "vulkan:realcugan-pro" => {
                if !is_realcugan_ready() { return Err("尚未下载 Real-CUGAN Pro 引擎，请先点击下载。".to_string()); }
                let (model_folder, run_scale) = if req_scale == 2 && realcugan_dir().join("models-pro").is_dir() {
                    ("models-pro", 2)
                } else {
                    ("models-se", req_scale)
                };
                let n = denoise_level.clamp(-1, 3).to_string();
                let args = vec![
                    "-i".into(), tmp_in.to_string_lossy().into_owned(),
                    "-o".into(), tmp_raw_out.to_string_lossy().into_owned(),
                    "-s".into(), run_scale.to_string(),
                    "-n".into(), n,
                    "-m".into(), model_folder.into(),
                    "-f".into(), "png".into(),
                ];
                on_progress(ToolboxProgressPayload {
                    task_kind: "upscale".into(),
                    message: format!("Vulkan Real-CUGAN Pro 正在放大 ({req_scale}×)…"),
                    current_index: 0, total_count: 100, file_percent: Some(5.0), overall_percent: Some(5.0),
                    saved_bytes: None, eta_seconds: None, cancellable: true,
                });
                run_cli_upscaler(&realcugan_exe(), &args, Some(&realcugan_dir()), cancel, |pct| {
                    on_progress(ToolboxProgressPayload {
                        task_kind: "upscale".into(),
                        message: format!("Vulkan Real-CUGAN Pro 超分中 · {pct:.0}%"),
                        current_index: pct as usize, total_count: 100, file_percent: Some(pct), overall_percent: Some(pct.clamp(5.0, 96.0)),
                        saved_bytes: None, eta_seconds: None, cancellable: true,
                    });
                })?;
                ("Vulkan NCNN", "Real-CUGAN Pro".to_string())
            }
            "vulkan:ultrasharp" | "vulkan:nomos8k" => {
                if !is_upscayl_ready() { return Err("尚未下载 Vulkan 推理引擎，请先点击下载。".to_string()); }
                let (m_stem, m_label) = if model_id == "vulkan:ultrasharp" { ("ultrasharp-4x", "4x-UltraSharp") } else { ("4xNomos8kSC", "4xNomos8kSC") };
                if !has_ncnn_pair(&vulkan_models_dir(), m_stem) { return Err(format!("尚未下载 {m_label} 模型，请先点击下载。")); }
                let args = vec![
                    "-i".into(), tmp_in.to_string_lossy().into_owned(),
                    "-o".into(), tmp_raw_out.to_string_lossy().into_owned(),
                    "-m".into(), vulkan_models_dir().to_string_lossy().into_owned(),
                    "-n".into(), m_stem.into(),
                    "-s".into(), "4".into(),
                    "-f".into(), "png".into(),
                ];
                on_progress(ToolboxProgressPayload {
                    task_kind: "upscale".into(),
                    message: format!("Vulkan {m_label} 正在超分重建…"),
                    current_index: 0, total_count: 100, file_percent: Some(5.0), overall_percent: Some(5.0),
                    saved_bytes: None, eta_seconds: None, cancellable: true,
                });
                run_cli_upscaler(&upscayl_exe(), &args, Some(&upscayl_dir()), cancel, |pct| {
                    on_progress(ToolboxProgressPayload {
                        task_kind: "upscale".into(),
                        message: format!("Vulkan {m_label} 超分中 · {pct:.0}%"),
                        current_index: pct as usize, total_count: 100, file_percent: Some(pct), overall_percent: Some(pct.clamp(5.0, 94.0)),
                        saved_bytes: None, eta_seconds: None, cancellable: true,
                    });
                })?;
                ("Vulkan NCNN", m_label.to_string())
            }
            custom if custom.starts_with("vulkan:custom:") => {
                if !is_upscayl_ready() { return Err("尚未下载 Vulkan 推理引擎，请先点击下载。".to_string()); }
                let m_stem = custom.trim_start_matches("vulkan:custom:");
                if !has_ncnn_pair(&vulkan_custom_dir(), m_stem) { return Err(format!("找不到自定义 NCNN 模型：{m_stem}")); }
                let native_s = infer_scale_from_name(m_stem);
                let args = vec![
                    "-i".into(), tmp_in.to_string_lossy().into_owned(),
                    "-o".into(), tmp_raw_out.to_string_lossy().into_owned(),
                    "-m".into(), vulkan_custom_dir().to_string_lossy().into_owned(),
                    "-n".into(), m_stem.into(),
                    "-s".into(), native_s.to_string(),
                    "-f".into(), "png".into(),
                ];
                run_cli_upscaler(&upscayl_exe(), &args, Some(&upscayl_dir()), cancel, |pct| {
                    on_progress(ToolboxProgressPayload {
                        task_kind: "upscale".into(),
                        message: format!("Vulkan {m_stem} 超分中 · {pct:.0}%"),
                        current_index: pct as usize, total_count: 100, file_percent: Some(pct), overall_percent: Some(pct.clamp(5.0, 94.0)),
                        saved_bytes: None, eta_seconds: None, cancellable: true,
                    });
                })?;
                ("Vulkan NCNN", m_stem.to_string())
            }
            _ => return Err(format!("未知的超分模型：{model_id}")),
        };
        remove_file_with_retry(&tmp_in);

        let target_w = orig_w * req_scale;
        let target_h = orig_h * req_scale;
        let raw_img = image::open(&tmp_raw_out).map_err(|e| format!("读取超分输出图失败：{e}"))?;
        remove_file_with_retry(&tmp_raw_out);
        let final_img = if raw_img.dimensions() != (target_w, target_h) {
            raw_img.resize_exact(target_w, target_h, FilterType::Lanczos3)
        } else {
            raw_img
        };
        final_img.save(&final_png).map_err(|e| format!("保存超分结果失败：{e}"))?;
        run_res
    } else if model_id.starts_with("onnx:") {
        let (model_path, m_label, tile_sz): (PathBuf, String, u32) = match model_id {
            "onnx:ultrasharp-v2-lite" => (onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx"), "4x-UltraSharpV2 Lite".into(), 256),
            "onnx:animesharp" => (onnx_models_dir().join("4x-AnimeSharp.onnx"), "4x-AnimeSharp".into(), 256),
            "onnx:ultrasharp-v2" => (onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx"), "4x-UltraSharpV2 满血版".into(), 192),
            "onnx:nomos2-hq" => (onnx_models_dir().join("4xNomos2_hq_dat2_fp32.onnx"), "4xNomos2 HQ".into(), 192),
            custom if custom.starts_with("onnx:custom:") => {
                let fname = custom.trim_start_matches("onnx:custom:");
                let stem = Path::new(fname).file_stem().and_then(|s| s.to_str()).unwrap_or(fname).to_string();
                (onnx_custom_dir().join(fname), stem, 192)
            }
            _ => return Err(format!("未知的 ONNX 超分模型：{model_id}")),
        };
        if !model_path.is_file() {
            return Err(format!("尚未下载 {m_label} 模型，请先点击下载。"));
        }
        on_progress(ToolboxProgressPayload {
            task_kind: "upscale".into(),
            message: format!("DirectML {m_label} 正在初始化 GPU 分块推理…"),
            current_index: 0, total_count: 100, file_percent: Some(3.0), overall_percent: Some(3.0),
            saved_bytes: None, eta_seconds: None, cancellable: true,
        });
        let raw_img = run_onnx_tiled_upscale(&src_img, &model_path, tile_sz, cancel, |done, total| {
            let pct = ((done as f64 / total.max(1) as f64) * 93.0).clamp(4.0, 96.0);
            on_progress(ToolboxProgressPayload {
                task_kind: "upscale".into(),
                message: format!("DirectML {m_label} GPU 推理中 ({done}/{total} 块)"),
                current_index: done, total_count: total, file_percent: Some(pct), overall_percent: Some(pct),
                saved_bytes: None, eta_seconds: None, cancellable: true,
            });
        })?;
        let target_w = orig_w * req_scale;
        let target_h = orig_h * req_scale;
        let final_img = if raw_img.dimensions() != (target_w, target_h) {
            raw_img.resize_exact(target_w, target_h, FilterType::Lanczos3)
        } else {
            raw_img
        };
        final_img.save(&final_png).map_err(|e| format!("保存超分结果失败：{e}"))?;
        ("DirectML ONNX", m_label)
    } else {
        return Err(format!("不支持的超分模型：{model_id}"));
    };

    let (width, height) = image::image_dimensions(&final_png).unwrap_or((orig_w * req_scale, orig_h * req_scale));
    let file_size = fs::metadata(&final_png).map(|m| m.len()).unwrap_or(0);
    let rel = final_png.file_name().and_then(|n| n.to_str()).unwrap_or("out.png").to_string();
    let _ = format_byte_size(file_size as i64);

    Ok(UpscaleResultInfo {
        output_path: clean_path_str(&final_png),
        cache_rel: rel,
        is_video: false,
        width,
        height,
        orig_width: orig_w,
        orig_height: orig_h,
        file_size,
        elapsed_ms: started.elapsed().as_millis() as u64,
        engine_label: engine_label.to_string(),
        model_name,
        fps: None,
        frame_count: None,
        before_frame_rel: None,
        after_frame_rel: None,
    })
}

/// Computes orientation-aware even H.264 target video dimensions capped at 4K UHD
/// (3840x2160 landscape or 2160x3840 portrait) while preserving exact aspect ratio.
pub fn compute_video_upscale_dims(orig_w: u32, orig_h: u32, req_scale: u32) -> (u32, u32) {
    let w = orig_w.max(2);
    let h = orig_h.max(2);
    let scale = req_scale.clamp(1, 4);
    let raw_w = f64::from(w) * f64::from(scale);
    let raw_h = f64::from(h) * f64::from(scale);
    let (max_w, max_h) = if h > w { (2160.0, 3840.0) } else { (3840.0, 2160.0) };
    let clamp_ratio = (max_w / raw_w).min(max_h / raw_h).min(1.0);
    let out_w = ((raw_w * clamp_ratio).round() as u32 & !1).max(2);
    let out_h = ((raw_h * clamp_ratio).round() as u32 & !1).max(2);
    (out_w, out_h)
}

fn parse_fps_fraction(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "0/0" || trimmed.eq_ignore_ascii_case("N/A") {
        return None;
    }
    let val = if let Some((num, den)) = trimmed.split_once('/') {
        let n: f64 = num.trim().parse().ok()?;
        let d: f64 = den.trim().parse().ok()?;
        if d <= 0.0 { return None; }
        n / d
    } else {
        trimmed.parse::<f64>().ok()?
    };
    (val.is_finite() && (5.0..=240.0).contains(&val)).then_some(val)
}

fn probe_video_metrics(video_path: &Path, cancel: &AtomicBool) -> (u32, u32, f64, usize) {
    let ffprobe = crate::media::find_executable("ffprobe.exe");
    let info = crate::media::probe_or_fallback_cancellable(video_path, ffprobe.as_deref(), Some(cancel));
    let mut w = info.width.max(0) as u32;
    let mut h = info.height.max(0) as u32;
    let mut fps = 30.0f64;
    let mut dur = info.duration_seconds.unwrap_or(0.0);

    if let Some(fp) = ffprobe.as_deref() {
        let args: Vec<std::ffi::OsString> = [
            "-v", "error", "-select_streams", "v:0",
            "-show_entries", "stream=width,height,avg_frame_rate,r_frame_rate,nb_frames:format=duration",
            "-of", "json",
        ].into_iter().map(std::ffi::OsString::from).chain(std::iter::once(video_path.as_os_str().to_os_string())).collect();
        if let Ok(out) = crate::process_runner::run_output(fp, &args, None, Duration::from_secs(10), Some(cancel))
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout)
        {
            if let Some(stream) = val.get("streams").and_then(|s| s.as_array()).and_then(|a| a.first()) {
                if let Some(sw) = stream.get("width").and_then(|v| v.as_u64()) && sw >= 2 { w = sw as u32; }
                if let Some(sh) = stream.get("height").and_then(|v| v.as_u64()) && sh >= 2 { h = sh as u32; }
                if let Some(f) = stream.get("avg_frame_rate").and_then(|v| v.as_str()).and_then(parse_fps_fraction)
                    .or_else(|| stream.get("r_frame_rate").and_then(|v| v.as_str()).and_then(parse_fps_fraction))
                {
                    fps = f;
                }
                if let Some(nb) = stream.get("nb_frames").and_then(|v| v.as_str()).and_then(|s| s.parse::<usize>().ok())
                    && nb > 0
                {
                    return (w.max(2), h.max(2), fps, nb);
                }
            }
            if dur <= 0.0
                && let Some(d) = val.get("format").and_then(|f| f.get("duration")).and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok())
                && d.is_finite() && d > 0.0
            {
                dur = d;
            }
        }
    }
    let est_frames = if dur > 0.05 { (dur * fps).round().max(1.0) as usize } else { 0 };
    (w.max(2), h.max(2), fps, est_frames)
}

fn extract_video_first_frame(ffmpeg: &Path, video_path: &Path, dest_png: &Path) -> bool {
    let mut cmd = Command::new(ffmpeg);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(video_path)
        .args(["-frames:v", "1"])
        .arg(dest_png)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.status().is_ok_and(|s| s.success() && dest_png.is_file())
}

fn parse_video2x_progress_chunk(chunk: &str) -> Option<(usize, usize, f64, Option<f64>)> {
    // Format from video2x.cpp: "frame=120/360 (33.33%); fps=42.10; ..."
    let f_pos = chunk.find("frame=")?;
    let after = &chunk[f_pos + 6..];
    let slash = after.find('/')?;
    let cur: usize = after[..slash].trim().parse().ok()?;
    let rest = &after[slash + 1..];
    let tot_end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let tot: usize = rest[..tot_end].parse().ok()?;
    let pct = if let Some(p_open) = rest.find('(')
        && let Some(p_pct) = rest[p_open..].find('%')
        && let Ok(v) = rest[p_open + 1..p_open + p_pct].trim().parse::<f64>()
    {
        v.clamp(0.0, 100.0)
    } else if tot > 0 {
        ((cur as f64 / tot as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let fps = chunk.find("fps=").and_then(|pos| {
        let s = &chunk[pos + 4..];
        let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
        s[..end].parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.01)
    });
    Some((cur, tot, pct, fps))
}

fn run_video2x_cli<F: FnMut(usize, usize, f64, Option<f64>)>(
    exe: &Path,
    args: &[String],
    expected_output: &Path,
    cancel: &AtomicBool,
    mut on_prog: F,
) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(parent) = exe.parent() {
        cmd.current_dir(parent);
    }
    let mut child = cmd.spawn().map_err(|e| format!("启动 Video2X 引擎失败：{e}"))?;
    assign_child_to_job(&child);

    let prog_state = std::sync::Arc::new(Mutex::new((0usize, 0usize, 0.0f64, None::<f64>)));
    let saw_success = std::sync::Arc::new(AtomicBool::new(false));
    let priority_errs = std::sync::Arc::new(Mutex::new(VecDeque::<String>::new()));
    let tail_lines = std::sync::Arc::new(Mutex::new(VecDeque::<String>::new()));

    let record_line = |line: &str,
                       ok_flag: &AtomicBool,
                       perrs: &Mutex<VecDeque<String>>,
                       tails: &Mutex<VecDeque<String>>| {
        if line.contains("Video processed successfully") || line.contains("Output written to:") {
            ok_flag.store(true, Ordering::SeqCst);
            return;
        }
        if is_vulkan_info_noise(line) {
            return;
        }
        if is_priority_engine_error(line) {
            if let Ok(mut g) = perrs.lock() {
                push_capped_tail(&mut g, line.to_string(), 6);
            }
        } else if let Ok(mut g) = tails.lock() {
            push_capped_tail(&mut g, line.to_string(), 6);
        }
    };

    let stdout_handle = child.stdout.take().and_then(|mut out| {
        let ps = prog_state.clone();
        let ok_flag = saw_success.clone();
        let perrs = priority_errs.clone();
        let tails = tail_lines.clone();
        std::thread::Builder::new().name("wallpull-v2x-out".into()).spawn(move || {
            let mut buf = [0u8; 1024];
            let mut acc = String::new();
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 { break; }
                acc.push_str(&String::from_utf8_lossy(&buf[..n]));
                while let Some(pos) = acc.find(['\r', '\n']) {
                    let line = acc[..pos].trim().to_string();
                    acc.drain(..=pos);
                    if line.is_empty() { continue; }
                    if let Some(parsed) = parse_video2x_progress_chunk(&line) {
                        if let Ok(mut g) = ps.lock() { *g = parsed; }
                    } else {
                        record_line(&line, &ok_flag, &perrs, &tails);
                    }
                }
            }
            let rem = acc.trim();
            if !rem.is_empty() {
                if let Some(parsed) = parse_video2x_progress_chunk(rem) {
                    if let Ok(mut g) = ps.lock() { *g = parsed; }
                } else {
                    record_line(rem, &ok_flag, &perrs, &tails);
                }
            }
        }).ok()
    });

    let stderr_handle = child.stderr.take().and_then(|s| {
        let ps = prog_state.clone();
        let ok_flag = saw_success.clone();
        let perrs = priority_errs.clone();
        let tails = tail_lines.clone();
        std::thread::Builder::new().name("wallpull-v2x-err".into()).spawn(move || {
            let mut reader = BufReader::new(s);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let t = line.trim();
                if !t.is_empty() {
                    if let Some(parsed) = parse_video2x_progress_chunk(t) {
                        if let Ok(mut g) = ps.lock() { *g = parsed; }
                    } else {
                        record_line(t, &ok_flag, &perrs, &tails);
                    }
                }
                line.clear();
            }
        }).ok()
    });

    let started = Instant::now();
    let mut last_frame = 0usize;
    let mut last_pct = -1.0f64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_handle { let _ = h.join(); }
            if let Some(h) = stderr_handle { let _ = h.join(); }
            remove_file_with_retry(expected_output);
            return Err(CANCELLED_ERR.to_string());
        }
        if started.elapsed() > Duration::from_secs(3600) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_handle { let _ = h.join(); }
            if let Some(h) = stderr_handle { let _ = h.join(); }
            remove_file_with_retry(expected_output);
            return Err("视频 AI 超分处理超时。".to_string());
        }
        if let Ok(g) = prog_state.lock() {
            let (cur, tot, pct, fps) = *g;
            if cur > last_frame || (pct - last_pct).abs() >= 0.5 {
                last_frame = cur;
                last_pct = pct;
                on_prog(cur, tot, pct, fps);
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if let Some(h) = stdout_handle { let _ = h.join(); }
                if let Some(h) = stderr_handle { let _ = h.join(); }
                if status.success() { return Ok(()); }
                // Video2X 6.4.0 ncnn-vulkan processors (realesrgan/realcugan/rife) finish encoding and flush
                // the complete MP4 ("Video processed successfully"), then hit a known Vulkan ICD teardown
                // access violation (0xC0000005 / -1073741819) during ncnn.dll process-exit unload on newer
                // NVIDIA drivers (e.g. RTX 50-series). Treat verified finished output as success.
                let out_size = fs::metadata(expected_output).map(|m| m.len()).unwrap_or(0);
                if saw_success.load(Ordering::SeqCst) && out_size >= 4096 {
                    return Ok(());
                }
                remove_file_with_retry(expected_output);
                let perr = priority_errs.lock().ok().map(|g| g.iter().cloned().collect::<Vec<_>>().join(" | ")).unwrap_or_default();
                let detail = if !perr.is_empty() {
                    perr
                } else {
                    tail_lines.lock().ok().map(|g| g.iter().cloned().collect::<Vec<_>>().join(" | ")).unwrap_or_default()
                };
                return Err(if !detail.is_empty() {
                    format!("Video2X 引擎报错：{detail}")
                } else if let Some(code) = status.code() {
                    format!("Video2X 引擎异常退出（错误码 {code}），请尝试切换其他视频模型。")
                } else {
                    "Video2X 引擎异常退出，请尝试切换其他视频模型。".to_string()
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(120)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("等待 Video2X 引擎失败：{e}"));
            }
        }
    }
}

/// Zero-temp-PNG in-memory streaming video upscaler:
/// FFmpeg decode (raw RGB24 pipe) -> DirectML ONNX Session -> FFmpeg encode (H.264 MP4 + original audio).
#[allow(clippy::too_many_arguments)]
fn run_vonnx_stream_upscale<F: FnMut(usize, usize, f64)>(
    ffmpeg: &Path,
    source_video: &Path,
    model_path: &Path,
    orig_w: u32,
    orig_h: u32,
    target_w: u32,
    target_h: u32,
    fps: f64,
    est_frames: usize,
    out_mp4: &Path,
    before_png: &Path,
    after_png: &Path,
    cancel: &AtomicBool,
    mut on_frame: F,
) -> Result<usize, String> {
    let mut session = build_onnx_directml_session(model_path)?;

    let mut dec_cmd = Command::new(ffmpeg);
    dec_cmd.creation_flags(CREATE_NO_WINDOW)
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(source_video)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut dec = dec_cmd.spawn().map_err(|e| format!("启动视频解码管道失败：{e}"))?;
    assign_child_to_job(&dec);
    let mut dec_out = dec.stdout.take().ok_or("无法读取解码视频帧流。")?;

    let fps_str = format!("{fps:.4}");
    let size_str = format!("{target_w}x{target_h}");
    let mut enc_cmd = Command::new(ffmpeg);
    enc_cmd.creation_flags(CREATE_NO_WINDOW)
        .args([
            "-y", "-hide_banner", "-loglevel", "error",
            "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &size_str, "-r", &fps_str, "-i", "pipe:0",
            "-i",
        ])
        .arg(source_video)
        .args([
            "-map", "0:v:0", "-map", "1:a?",
            "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
            "-c:a", "aac", "-b:a", "192k", "-shortest",
        ])
        .arg(out_mp4)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut enc = enc_cmd.spawn().map_err(|e| {
        let _ = dec.kill();
        let _ = dec.wait();
        format!("启动视频编码管道失败：{e}")
    })?;
    assign_child_to_job(&enc);
    let mut enc_in = enc.stdin.take().ok_or("无法写入编码视频帧流。")?;

    let frame_bytes = (orig_w as usize).saturating_mul(orig_h as usize).saturating_mul(3);
    let mut raw_buf = vec![0u8; frame_bytes];
    let mut frame_idx = 0usize;
    let started = Instant::now();

    let stream_res: Result<(), String> = loop {
        if cancel.load(Ordering::SeqCst) {
            break Err(CANCELLED_ERR.to_string());
        }
        // Read exact RGB24 frame from decoder pipe (handling clean EOF)
        let mut read_total = 0usize;
        let read_eof = loop {
            match dec_out.read(&mut raw_buf[read_total..]) {
                Ok(0) => break true,
                Ok(n) => {
                    read_total += n;
                    if read_total == frame_bytes { break false; }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break true,
            }
        };
        if read_eof || read_total < frame_bytes {
            break Ok(());
        }

        let Some(in_rgb) = ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(orig_w, orig_h, raw_buf.clone()) else {
            break Err("构建解码视频帧缓冲失败。".to_string());
        };
        if frame_idx == 0 {
            let _ = in_rgb.save(before_png);
        }

        let up_rgb = match run_onnx_tiled_with_session(&mut session, &in_rgb, 512, cancel, |_, _| {}) {
            Ok(img) => img,
            Err(e) => break Err(e),
        };
        let final_rgb = if up_rgb.dimensions() != (target_w, target_h) {
            DynamicImage::ImageRgb8(up_rgb).resize_exact(target_w, target_h, FilterType::Lanczos3).to_rgb8()
        } else {
            up_rgb
        };
        if frame_idx == 0 {
            let _ = final_rgb.save(after_png);
        }
        if let Err(e) = enc_in.write_all(final_rgb.as_raw()) {
            break Err(format!("写入超分编码帧失败：{e}"));
        }
        frame_idx += 1;
        let elapsed_s = started.elapsed().as_secs_f64().max(0.05);
        let proc_fps = frame_idx as f64 / elapsed_s;
        on_frame(frame_idx, est_frames.max(frame_idx), proc_fps);
    };

    drop(enc_in);
    drop(dec_out);

    if let Err(err) = stream_res {
        let _ = dec.kill();
        let _ = enc.kill();
        let _ = dec.wait();
        let _ = enc.wait();
        remove_file_with_retry(out_mp4);
        return Err(err);
    }

    let _ = dec.wait();
    let enc_status = enc.wait_with_output().map_err(|e| format!("等待视频编码完成失败：{e}"))?;
    if !enc_status.status.success() || !out_mp4.is_file() || frame_idx == 0 {
        let detail = String::from_utf8_lossy(&enc_status.stderr).trim().to_string();
        remove_file_with_retry(out_mp4);
        return Err(if !detail.is_empty() { format!("视频封装失败：{detail}") } else { "视频超分编码未生成有效输出。".to_string() });
    }
    Ok(frame_idx)
}

pub fn run_ai_video_upscale<F: FnMut(ToolboxProgressPayload)>(
    source_video: &Path,
    model_id: &str,
    target_scale: u32,
    denoise_level: i32,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<UpscaleResultInfo, String> {
    if !source_video.is_file() {
        return Err("找不到要超分修复的源视频文件。".to_string());
    }
    let started = Instant::now();
    let (orig_w, orig_h, orig_fps, est_frames) = probe_video_metrics(source_video, cancel);
    let is_rife = model_id == "video2x:rife-2x";
    let req_scale = if is_rife { 1 } else if target_scale <= 2 { 2 } else { 4 };
    let (target_w, target_h) = compute_video_upscale_dims(orig_w, orig_h, req_scale);

    let out_dir = cache_root().join("upscaled");
    fs::create_dir_all(&out_dir).map_err(|e| format!("无法创建超分缓存目录：{e}"))?;
    let seq = UPSCALE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = get_safe_file_name(source_video.file_stem().and_then(|s| s.to_str()).unwrap_or("video"), "video");
    let final_mp4 = out_dir.join(format!("{stem}_{}_{pid}_{seq}.mp4", if is_rife { "rife2x".to_string() } else { format!("up{req_scale}x") }));
    let before_png = out_dir.join(format!("{stem}_vbefore_{pid}_{seq}.png"));
    let after_png = out_dir.join(format!("{stem}_vafter_{pid}_{seq}.png"));

    let (engine_label, model_name, out_fps, out_frames): (&str, String, f64, usize) = if model_id.starts_with("video2x:") {
        let exe = find_video2x_exe().ok_or_else(|| "尚未下载 Video2X 原生视频引擎，请先点击下载。".to_string())?;
        let mut args: Vec<String> = vec![
            "-i".into(), source_video.to_string_lossy().into_owned(),
            "-o".into(), final_mp4.to_string_lossy().into_owned(),
            "-c".into(), "libx264".into(),
            "--pix-fmt".into(), "yuv420p".into(),
            "-e".into(), "crf=18".into(),
            "-e".into(), "preset=fast".into(),
        ];
        let m_label = match model_id {
            "video2x:anime4k-fast" => {
                args.extend([
                    "-p".into(), "libplacebo".into(),
                    "--libplacebo-shader".into(), "anime4k-v4-a+a".into(),
                    "-w".into(), target_w.to_string(),
                    "-h".into(), target_h.to_string(),
                ]);
                "Anime4K v4 极速版"
            }
            "video2x:anime4k-gan" => {
                args.extend([
                    "-p".into(), "libplacebo".into(),
                    "--libplacebo-shader".into(), "anime4k-v4.1-gan".into(),
                    "-w".into(), target_w.to_string(),
                    "-h".into(), target_h.to_string(),
                ]);
                "Anime4K v4.1 GAN"
            }
            "video2x:realesr-animevideo" => {
                args.extend([
                    "-p".into(), "realesrgan".into(),
                    "--realesrgan-model".into(), "realesr-animevideov3".into(),
                    "-s".into(), req_scale.to_string(),
                ]);
                "RealESR-AnimeVideo v3"
            }
            "video2x:realcugan" => {
                let s_val = if req_scale == 2 { "2" } else { "4" };
                let n_val = normalize_realcugan_video_denoise(req_scale, denoise_level).to_string();
                args.extend([
                    "-p".into(), "realcugan".into(),
                    "--realcugan-model".into(), "models-se".into(),
                    "-s".into(), s_val.into(),
                    "-n".into(), n_val,
                ]);
                "Real-CUGAN 视频版"
            }
            "video2x:rife-2x" => {
                args.extend([
                    "-p".into(), "rife".into(),
                    "--rife-model".into(), "rife-v4.25-lite".into(),
                    "-m".into(), "2".into(),
                ]);
                "RIFE v4.25 补帧"
            }
            _ => return Err(format!("未知的 Video2X 视频模型：{model_id}")),
        };

        on_progress(ToolboxProgressPayload {
            task_kind: "upscale".into(),
            message: format!("{m_label} 正在启动显卡加速…"),
            current_index: 0, total_count: est_frames.max(1),
            file_percent: Some(3.0), overall_percent: Some(3.0),
            saved_bytes: None, eta_seconds: None, cancellable: true,
        });

        let mut last_tot = est_frames;
        run_video2x_cli(&exe, &args, &final_mp4, cancel, |cur, tot, pct, speed_fps| {
            if tot > 0 { last_tot = tot; }
            let eta = speed_fps.and_then(|sp| (tot > cur && sp > 0.05).then_some(((tot - cur) as f64 / sp).round() as u64));
            let speed_txt = speed_fps.map(|sp| format!(" · {sp:.1} fps")).unwrap_or_default();
            on_progress(ToolboxProgressPayload {
                task_kind: "upscale".into(),
                message: if tot > 0 {
                    format!("{m_label} 渲染中 · {cur}/{tot} 帧{speed_txt}")
                } else {
                    format!("{m_label} 渲染中 · {pct:.0}%{speed_txt}")
                },
                current_index: cur,
                total_count: tot.max(1),
                file_percent: Some(pct.clamp(3.0, 97.0)),
                overall_percent: Some(pct.clamp(3.0, 97.0)),
                saved_bytes: None,
                eta_seconds: eta,
                cancellable: true,
            });
        })?;

        if let Some(ffmpeg) = crate::media::find_executable("ffmpeg.exe") {
            let _ = extract_video_first_frame(&ffmpeg, source_video, &before_png);
            let _ = extract_video_first_frame(&ffmpeg, &final_mp4, &after_png);
        }
        let (v2x_w, v2x_h, actual_fps, actual_frames) = probe_video_metrics(&final_mp4, cancel);
        let out_sz = fs::metadata(&final_mp4).map(|m| m.len()).unwrap_or(0);
        if v2x_w < 2 || v2x_h < 2 || out_sz < 1024 {
            remove_file_with_retry(&final_mp4);
            return Err("视频超分输出异常，请尝试切换其他模型或放大倍率。".to_string());
        }
        ("Video2X", m_label.to_string(), actual_fps, actual_frames.max(last_tot))
    } else if model_id.starts_with("vonnx:") {
        let ffmpeg = crate::media::find_executable("ffmpeg.exe")
            .ok_or_else(|| "未检测到 FFmpeg，请先在「设置 → 工具目录」配置 ffmpeg.exe 后再使用 ONNX 视频流超分。".to_string())?;
        let (model_path, m_label): (PathBuf, String) = match model_id {
            "vonnx:animevideo-v3" => (onnx_video_models_dir().join("RealESR-AnimeVideo-v3_x4.onnx"), "AnimeVideo v3 精修版".into()),
            "vonnx:liveaction-span" => (onnx_video_models_dir().join("2xLiveActionV1_SPAN_490000.onnx"), "2xLiveAction 实拍版".into()),
            "vonnx:nomos-compact" => (onnx_video_models_dir().join("2xNomosUni_compact_otf_medium.onnx"), "2xNomosUni 通用版".into()),
            "vonnx:clear-reality-span" => (onnx_video_models_dir().join("4x-ClearRealityV1-fp32-opset17.onnx"), "4x-ClearReality 救糊版".into()),
            _ => return Err(format!("未知的 ONNX 视频模型：{model_id}")),
        };
        if !is_onnx_runtime_ready() || !model_path.is_file() {
            return Err(format!("尚未下载 {m_label} 模型或 ONNX 运行时，请先点击下载。"));
        }
        on_progress(ToolboxProgressPayload {
            task_kind: "upscale".into(),
            message: format!("{m_label} 正在启动显卡加速…"),
            current_index: 0, total_count: est_frames.max(1),
            file_percent: Some(3.0), overall_percent: Some(3.0),
            saved_bytes: None, eta_seconds: None, cancellable: true,
        });
        let done_frames = run_vonnx_stream_upscale(
            &ffmpeg,
            source_video,
            &model_path,
            orig_w,
            orig_h,
            target_w,
            target_h,
            orig_fps,
            est_frames,
            &final_mp4,
            &before_png,
            &after_png,
            cancel,
            |cur, tot, speed_fps| {
                let pct = if tot > 0 { ((cur as f64 / tot as f64) * 94.0 + 3.0).clamp(3.0, 97.0) } else { 50.0 };
                let eta = (tot > cur && speed_fps > 0.05).then_some(((tot - cur) as f64 / speed_fps).round() as u64);
                on_progress(ToolboxProgressPayload {
                    task_kind: "upscale".into(),
                    message: format!("{m_label} 渲染中 · {cur}/{tot} 帧 · {speed_fps:.1} fps"),
                    current_index: cur,
                    total_count: tot.max(1),
                    file_percent: Some(pct),
                    overall_percent: Some(pct),
                    saved_bytes: None,
                    eta_seconds: eta,
                    cancellable: true,
                });
            },
        )?;
        ("DirectML ONNX", m_label, orig_fps, done_frames)
    } else {
        return Err(format!("不支持的视频超分模型：{model_id}"));
    };

    let (actual_w, actual_h, _, _) = probe_video_metrics(&final_mp4, cancel);
    let final_w = if actual_w >= 2 { actual_w } else { target_w };
    let final_h = if actual_h >= 2 { actual_h } else { target_h };
    let file_size = fs::metadata(&final_mp4).map(|m| m.len()).unwrap_or(0);
    let rel = final_mp4.file_name().and_then(|n| n.to_str()).unwrap_or("out.mp4").to_string();
    let before_rel = before_png.is_file().then(|| before_png.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string()).filter(|s| !s.is_empty());
    let after_rel = after_png.is_file().then(|| after_png.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string()).filter(|s| !s.is_empty());

    Ok(UpscaleResultInfo {
        output_path: clean_path_str(&final_mp4),
        cache_rel: rel,
        is_video: true,
        width: final_w,
        height: final_h,
        orig_width: orig_w,
        orig_height: orig_h,
        file_size,
        elapsed_ms: started.elapsed().as_millis() as u64,
        engine_label: engine_label.to_string(),
        model_name,
        fps: Some((out_fps * 100.0).round() / 100.0),
        frame_count: Some(out_frames),
        before_frame_rel: before_rel,
        after_frame_rel: after_rel,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        candidate_urls, compute_video_upscale_dims, expand_download_targets, infer_scale_from_name,
        is_priority_engine_error, is_vulkan_info_noise, looks_like_html_error_page,
        normalize_realcugan_video_denoise, parse_video2x_progress_chunk,
    };

    #[test]
    fn hf_and_github_urls_include_mirror_fallbacks() {
        let hf = candidate_urls("https://huggingface.co/Kim2091/UltraSharpV2/resolve/main/model.onnx");
        assert_eq!(hf.len(), 2);
        assert!(hf[1].starts_with("https://hf-mirror.com/Kim2091/UltraSharpV2/"));

        let gh = candidate_urls("https://github.com/upscayl/upscayl-ncnn/releases/download/20251207-174704/upscayl-bin-20251207-174704-windows.zip");
        assert_eq!(gh.len(), 3);
        assert!(gh[1].starts_with("https://ghfast.top/https://github.com/"));
        assert!(gh[2].starts_with("https://gh-proxy.com/https://github.com/"));

        let raw = candidate_urls("https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/ultrasharp-4x.param");
        assert_eq!(raw.len(), 4);
        assert_eq!(raw[3], "https://cdn.jsdelivr.net/gh/upscayl/upscayl@main/resources/models/ultrasharp-4x.param");
    }

    #[test]
    fn html_error_page_guard_filters_bad_mirrors() {
        assert!(looks_like_html_error_page(b"  <!DOCTYPE html><html>502</html>"));
        assert!(looks_like_html_error_page(b"<html><body>error</body></html>"));
        assert!(!looks_like_html_error_page(b"PK\x03\x04\x14\x00"));
        assert!(!looks_like_html_error_page(b"7767517\n123 125\n"));
    }

    #[test]
    fn expand_targets_supports_engine_and_all_presets() {
        let vk = expand_download_targets(&["engine:vulkan".into()]);
        assert_eq!(vk.len(), 3);
        let all = expand_download_targets(&["all".into()]);
        assert_eq!(all.len(), 7);
        let vid_all = expand_download_targets(&["video:all".into()]);
        assert_eq!(vid_all.len(), 5);
        assert_eq!(infer_scale_from_name("2x_AnimeJaNai_HD_V3"), 2);
        assert_eq!(infer_scale_from_name("4x_IllustrationJaNai"), 4);

        // Orientation-aware 4K cap preserving exact aspect ratios
        assert_eq!(compute_video_upscale_dims(1024, 576, 2), (2048, 1152));
        assert_eq!(compute_video_upscale_dims(1920, 1080, 4), (3840, 2160));
        assert_eq!(compute_video_upscale_dims(1080, 1920, 2), (2160, 3840));
        assert_eq!(compute_video_upscale_dims(1920, 1200, 2), (3456, 2160));
        assert_eq!(
            parse_video2x_progress_chunk("frame=120/360 (33.33%); fps=42.10; elapsed=00:00:03"),
            Some((120, 360, 33.33, Some(42.10)))
        );
        assert!(is_vulkan_info_noise("[0 NVIDIA GeForce RTX 5060 Ti] queueC=2[8] queueG=0[16] queueT=1[2]"));
        assert!(!is_vulkan_info_noise("[error] Real-CUGAN model param file not found"));
        assert!(is_priority_engine_error("[critical] Failed to initialize filter: Operation not permitted"));
        assert_eq!(normalize_realcugan_video_denoise(4, 0), 0);
        assert_eq!(normalize_realcugan_video_denoise(4, 1), 0);
        assert_eq!(normalize_realcugan_video_denoise(4, 2), 3);
        assert_eq!(normalize_realcugan_video_denoise(4, 3), 3);
        assert_eq!(normalize_realcugan_video_denoise(2, 1), 1);
        assert_eq!(normalize_realcugan_video_denoise(2, -1), 0);
    }

    #[test]
    #[ignore]
    fn live_video2x_all_modes() {
        use std::process::Command;
        use std::sync::atomic::AtomicBool;
        if !super::is_video2x_ready() { return; }
        let Some(ffmpeg) = crate::media::find_executable("ffmpeg.exe") else { return; };
        let tmp = std::env::temp_dir().join(format!("wp_live_v2x_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("mkdir");
        let src = tmp.join("in.mp4");
        let st = Command::new(&ffmpeg)
            .args(["-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=30", "-t", "0.5", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&src)
            .status()
            .expect("ffmpeg synth");
        assert!(st.success());
        let cancel = AtomicBool::new(false);
        let cases = [
            ("video2x:anime4k-fast", 2u32, 0i32),
            ("video2x:anime4k-gan", 2, 0),
            ("video2x:realesr-animevideo", 4, 0),
            ("video2x:realcugan", 2, 1),
            ("video2x:realcugan", 4, 2),
            ("video2x:rife-2x", 1, 0),
        ];
        for (model_id, scale, denoise) in cases {
            let res = super::run_ai_video_upscale(&src, model_id, scale, denoise, &cancel, |_| {})
                .unwrap_or_else(|e| panic!("{model_id} ({scale}x, n={denoise}) failed: {e}"));
            assert!(res.file_size >= 4096, "{model_id} output too small: {}", res.file_size);
            assert!(res.width >= 320 && res.height >= 180, "{model_id} bad dims: {}x{}", res.width, res.height);
            let _ = std::fs::remove_file(&res.output_path);
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore]
    fn live_upscayl_download_and_extract() {
        use std::sync::atomic::AtomicBool;
        let tmp = std::env::temp_dir().join(format!("wp_live_upscayl_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let zip_path = tmp.join("upscayl.zip");
        let out_dir = tmp.join("out");
        let cancel = AtomicBool::new(false);
        let mut pref = None;
        super::download_file_with_fallback(super::UPSCAYL_BIN_ZIP_URL, &zip_path, &cancel, &mut pref, |_| {})
            .expect("live upscayl zip download must succeed");
        super::extract_zip_strip_root(&zip_path, &out_dir).expect("extract zip must succeed");
        assert!(out_dir.join("upscayl-bin.exe").is_file(), "upscayl-bin.exe must exist after extraction");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore]
    fn live_onnx_directml_upscale() {
        use image::{DynamicImage, GenericImageView, ImageBuffer, Rgb};
        use std::sync::atomic::AtomicBool;
        let cancel = AtomicBool::new(false);
        let img = DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 128])));
        for fname in ["4x-UltraSharpV2_Lite_fp32_op17.onnx", "4x-UltraSharpV2_fp32_op17.onnx"] {
            let model = super::onnx_models_dir().join(fname);
            if !model.is_file() { continue; }
            let out = super::run_onnx_tiled_upscale(&img, &model, 128, &cancel, |_, _| {})
                .unwrap_or_else(|e| panic!("DirectML ONNX upscale failed for {fname}: {e}"));
            assert_eq!(out.dimensions(), (256, 256), "unexpected output dims for {fname}");
        }
    }
}
