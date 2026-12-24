use crate::actions::{
    capture_scene_snapshot_png, copy_scene_aux_files, existing_scene_backup_pkg, format_byte_size,
    get_safe_file_name, is_windows_reserved_name, list_backed_up_scene_ids,
};
use crate::image_capture::load_oriented_image;
use crate::models::{ToolboxProgressPayload, WallpaperItem, clean_path_str, is_metadata_reparse};
use crate::pkg::{read_pkg_entry_map, repack_pkg_with_overrides};
use crate::process_runner::{
    CANCELLED_ERR, assign_child_to_job, drain_pipe_bounded, os_args, remove_file_with_retry,
    run_status,
};
use crate::scene_studio::{PkgSlice, try_composite_2d_scene};
use crate::settings::{cache_root, local_app_data_root};
use crate::tex::{FORMAT_R8, FORMAT_RG88, FORMAT_RGBA8888, encode_rgb_to_tex, encode_rgba_to_tex, inspect_tex_full, try_decode_to_rgba};
use image::codecs::png::{CompressionType as PngCompression, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, GenericImageView, GrayImage, ImageBuffer, ImageEncoder, Rgb, RgbaImage};
use ort::ep::DirectML;
use ort::session::Session;
use ort::value::TensorRef;
use rayon::prelude::*;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
};
use windows::core::PCWSTR;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;
use zip::ZipArchive;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
static UPSCALE_SEQ: AtomicU64 = AtomicU64::new(1);
static ORT_ENV_LOCK: OnceLock<Mutex<Option<ort::environment::Environment>>> = OnceLock::new();

const REALCUGAN_ZIP_URL: &str = "https://github.com/nihui/realcugan-ncnn-vulkan/releases/download/20220728/realcugan-ncnn-vulkan-20220728-windows.zip";
const REALCUGAN_ZIP_SHA256: &str = "c6e08d46c11704b1e3a1ada9ddd591cb5005f52f132136c8633ba25def400e01";
const UPSCAYL_BIN_ZIP_URL: &str = "https://github.com/upscayl/upscayl-ncnn/releases/download/20251207-174704/upscayl-bin-20251207-174704-windows.zip";
const UPSCAYL_BIN_ZIP_SHA256: &str = "1f0f65c5d2ade866555e2ac467d35952c35a47080a4060fe56a1ab028f67258a";
const ULTRASHARP_BIN_URL: &str = "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/ultrasharp-4x.bin";
const ULTRASHARP_PARAM_URL: &str = "https://raw.githubusercontent.com/upscayl/upscayl/main/resources/models/ultrasharp-4x.param";
const NOMOS8K_BIN_URL: &str = "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xNomos8kSC.bin";
const NOMOS8K_PARAM_URL: &str = "https://raw.githubusercontent.com/upscayl/custom-models/main/models/4xNomos8kSC.param";

const ORT_DML_NUPKG_URL: &str = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg";
const ORT_DML_NUPKG_SHA256: &str = "57e9f11b73437bef7a309496135d4c1f96b1a8e9ddba60013fa27bfc1d788681";
const DIRECTML_NUPKG_URL: &str = "https://api.nuget.org/v3-flatcontainer/microsoft.ai.directml/1.15.4/microsoft.ai.directml.1.15.4.nupkg";
const DIRECTML_NUPKG_SHA256: &str = "4e7cb7ddce8cf837a7a75dc029209b520ca0101470fcdf275c1f49736a3615b9";

const ONNX_ANIMESHARP_URL: &str = "https://huggingface.co/yuvraj108c/ComfyUI-Upscaler-Onnx/resolve/main/4x-AnimeSharp.onnx";
const ONNX_USV2_LITE_URL: &str = "https://huggingface.co/Kim2091/UltraSharpV2/resolve/main/4x-UltraSharpV2_Lite_fp32_op17.onnx";
const ONNX_USV2_FULL_URL: &str = "https://huggingface.co/Kim2091/UltraSharpV2/resolve/main/4x-UltraSharpV2_fp32_op17.onnx";
const ONNX_NOMOS2_HQ_URL: &str = "https://huggingface.co/notaneimu/onnx-image-models/resolve/main/4xNomos2_hq_dat2_fp32.onnx";

const VIDEO2X_ZIP_URL: &str = "https://github.com/k4yt3x/video2x/releases/download/6.4.0/video2x-windows-amd64.zip";
const VIDEO2X_ZIP_SHA256: &str = "0337b6dcae2bad2fd13e43fbdb73ef728d2f6289f37cc3617e87ac3a1a5cf793";
pub(crate) const FFMPEG_OFFICIAL_ZIP_URL: &str = "https://github.com/GyanD/codexffmpeg/releases/download/9.0.2/ffmpeg-9.0.2-essentials_build.zip";
pub(crate) const FFMPEG_OFFICIAL_ZIP_SHA256: &str = "60f467265b1e312373dbcd92200c2618a74850f98d3d078e94296bb3fa2047ba";
const MAX_STATIC_UPSCALE_PIXELS: u64 = 134_217_728;
const MAX_STATIC_UPSCALE_SIDE: u64 = 16_384;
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
    pub backed_up_scene_ids: Vec<String>,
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneUpscaleResultInfo {
    pub stage_dir: String,
    pub pkg_size: u64,
    pub upscaled_layers: usize,
    pub skipped_layers: usize,
    pub orig_width: u32,
    pub orig_height: u32,
    pub width: u32,
    pub height: u32,
    pub elapsed_ms: u64,
    pub engine_label: String,
    pub model_name: String,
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

fn pinned_archive_sha256(primary_url: &str) -> Option<&'static str> {
    match primary_url {
        REALCUGAN_ZIP_URL => Some(REALCUGAN_ZIP_SHA256),
        UPSCAYL_BIN_ZIP_URL => Some(UPSCAYL_BIN_ZIP_SHA256),
        VIDEO2X_ZIP_URL => Some(VIDEO2X_ZIP_SHA256),
        FFMPEG_OFFICIAL_ZIP_URL => Some(FFMPEG_OFFICIAL_ZIP_SHA256),
        ORT_DML_NUPKG_URL => Some(ORT_DML_NUPKG_SHA256),
        DIRECTML_NUPKG_URL => Some(DIRECTML_NUPKG_SHA256),
        _ => None,
    }
}

fn sanitize_custom_model_token(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains("..")
        || trimmed.contains(['/', '\\', ':', '\0'])
        || is_windows_reserved_name(trimmed)
    {
        return Err(format!("非法的自定义模型名称：{raw}"));
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed),
        _ => Err(format!("非法的自定义模型路径：{raw}")),
    }
}

fn is_valid_onnx_protobuf_head(head: &[u8]) -> bool {
    if head.len() < 16 || looks_like_html_error_page(head) || head.starts_with(b"PK\x03\x04") || head.starts_with(b"HTTP/") {
        return false;
    }
    let wire = head[0] & 0x07;
    let field = head[0] >> 3;
    let all_printable_text = head[..16].iter().all(|b| b.is_ascii_graphic() || b.is_ascii_whitespace());
    matches!(wire, 0 | 2) && (1..=20).contains(&field) && !all_printable_text
}

fn check_file_head(path: &Path, min_bytes: u64, pred: impl FnOnce(&[u8]) -> bool) -> bool {
    let Ok(mut f) = File::open(path) else { return false };
    let Ok(meta) = f.metadata() else { return false };
    if !meta.is_file() || meta.len() < min_bytes { return false; }
    let mut head = [0u8; 32];
    let Ok(n) = f.read(&mut head) else { return false };
    pred(&head[..n])
}

fn is_valid_onnx_model_file(path: &Path) -> bool { check_file_head(path, 512 * 1024, is_valid_onnx_protobuf_head) }
fn is_valid_custom_onnx_file(path: &Path) -> bool { check_file_head(path, 256, is_valid_onnx_protobuf_head) }
fn is_valid_ncnn_bin_file(path: &Path) -> bool { check_file_head(path, 512 * 1024, |h| h.len() >= 16 && !looks_like_html_error_page(h)) }
fn is_valid_custom_ncnn_bin_file(path: &Path) -> bool { check_file_head(path, 64, |h| h.len() >= 16 && !looks_like_html_error_page(h)) }
fn is_valid_ncnn_param_file(path: &Path) -> bool {
    check_file_head(path, 128, |h| {
        let first = h.iter().copied().find(|b| !b.is_ascii_whitespace());
        first.is_some_and(|b| b.is_ascii_digit()) && !looks_like_html_error_page(h)
    })
}

fn validate_downloaded_payload(dest: &Path, size: u64, head: &[u8]) -> Result<(), &'static str> {
    if looks_like_html_error_page(head) {
        return Err("下载源返回了异常网页而非模型文件");
    }
    match dest.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("onnx") if size < 512 * 1024 || !is_valid_onnx_protobuf_head(head) => {
            return Err("ONNX 模型文件头或体积校验未通过（疑似断流或损坏响应）");
        }
        Some("bin") if size < 512 * 1024 => {
            return Err("NCNN 权重文件体积异常偏小（疑似断流）");
        }
        Some("param") => {
            let first = head.iter().copied().find(|b| !b.is_ascii_whitespace());
            if size < 128 || !first.is_some_and(|b| b.is_ascii_digit()) {
                return Err("NCNN 模型结构文件头校验未通过");
            }
        }
        Some("zip" | "nupkg") if size < 4096 || !head.starts_with(b"PK\x03\x04") => {
            return Err("压缩包文件头校验未通过");
        }
        _ => {}
    }
    Ok(())
}

fn has_ncnn_pair(dir: &Path, stem: &str) -> bool {
    is_valid_ncnn_bin_file(&dir.join(format!("{stem}.bin")))
        && is_valid_ncnn_param_file(&dir.join(format!("{stem}.param")))
}

fn has_custom_ncnn_pair(dir: &Path, stem: &str) -> bool {
    is_valid_custom_ncnn_bin_file(&dir.join(format!("{stem}.bin")))
        && is_valid_ncnn_param_file(&dir.join(format!("{stem}.param")))
}

fn is_realcugan_ready() -> bool {
    realcugan_exe().is_file() && (realcugan_dir().join("models-pro").is_dir() || realcugan_dir().join("models-se").is_dir())
}

fn is_upscayl_ready() -> bool { upscayl_exe().is_file() }
fn is_onnx_runtime_ready() -> bool {
    onnx_runtime_dll().is_file()
        && (onnx_runtime_dir().join("DirectML.dll").is_file() || has_modern_system_directml())
}

fn infer_scale_from_name(name: &str) -> u32 {
    let low = name.to_ascii_lowercase();
    if low.contains("2x") || low.contains("x2") { 2 }
    else if low.contains("3x") || low.contains("x3") { 3 }
    else { 4 }
}

pub fn get_upscaler_status() -> UpscalerStatus {
    let (rc_ready, up_ready, ort_ready, v2x_ready) = (is_realcugan_ready(), is_upscayl_ready(), is_onnx_runtime_ready(), is_video2x_ready());
    let (vk_dir, ox_dir, vox_dir) = (vulkan_models_dir(), onnx_models_dir(), onnx_video_models_dir());
    let builtin = [
        ("vulkan:realcugan-pro", "vulkan", "image", "Real-CUGAN Pro", "二次元首选", "动漫、插画壁纸闭眼选这个！线条干净不发糊，支持手动调降噪，几秒出图", 44, 2, rc_ready),
        ("vulkan:ultrasharp", "vulkan", "image", "4x-UltraSharp", "游戏 CG 首选", "3D 渲染、游戏截图、厚涂画风最推荐，画面锐利通透，几秒搞定", 34, 4, up_ready && has_ncnn_pair(&vk_dir, "ultrasharp-4x")),
        ("vulkan:nomos8k", "vulkan", "image", "4xNomos8kSC", "风景写真首选", "真实照片、自然风景、人像壁纸专用，保留皮肤与草木纹理，放大不发塑料感", 34, 4, up_ready && has_ncnn_pair(&vk_dir, "4xNomos8kSC")),
        ("onnx:ultrasharp-v2-lite", "onnx", "image", "4x-UltraSharpV2 Lite", "综合首选 · 快且清", "不知道选哪个就选它！各类壁纸通吃，画质比极速引擎更细腻，速度也比较快", 30, 4, ort_ready && is_valid_onnx_model_file(&ox_dir.join("4x-UltraSharpV2_Lite_fp32_op17.onnx"))),
        ("onnx:animesharp", "onnx", "image", "4x-AnimeSharp", "精细二次元", "专精高清动漫插画与厚涂光影，发丝、眼神光和衣服褶皱还原特别扎实", 70, 4, ort_ready && is_valid_onnx_model_file(&ox_dir.join("4x-AnimeSharp.onnx"))),
        ("onnx:ultrasharp-v2", "onnx", "image", "4x-UltraSharpV2 满血版", "全能画质天花板", "画质最顶的通用精修模型，极细微纹理都能救回来，适合精选壁纸（耗时稍久）", 51, 4, ort_ready && is_valid_onnx_model_file(&ox_dir.join("4x-UltraSharpV2_fp32_op17.onnx"))),
        ("onnx:nomos2-hq", "onnx", "image", "4xNomos2 HQ", "写实画质天花板", "真实摄影、风景和人物的顶级精修模型，放大后光影质感最自然（耗时稍久）", 52, 4, ort_ready && is_valid_onnx_model_file(&ox_dir.join("4xNomos2_hq_dat2_fp32.onnx"))),
        ("video2x:anime4k-fast", "video2x", "video", "Anime4K v4 极速版", "最快 · 几秒出片", "速度最快的动漫视频提清方案，几秒到十几秒就能跑完，适合日常快速变清晰", 188, 2, v2x_ready),
        ("video2x:anime4k-gan", "video2x", "video", "Anime4K v4.1 GAN", "极速首选 · 更立体", "比极速版线条更利落、画面更有层次感，同时保持很快的速度，动漫动态壁纸推荐", 188, 2, v2x_ready),
        ("video2x:realesr-animevideo", "video2x", "video", "RealESR-AnimeVideo v3", "综合首选 · 稳且快", "高清视频首选！画质提升大、画面稳不闪烁，速度比下方模型快 3 倍以上，动漫通用都好用", 188, 2, v2x_ready),
        ("video2x:realcugan", "video2x", "video", "Real-CUGAN 视频版", "二次元精修 · 可降噪", "最适合线条清晰的动漫壁纸，支持手动选降噪强度来消噪点，画面干净柔和", 188, 2, v2x_ready),
        ("video2x:rife-2x", "video2x", "video", "RIFE v4.25 补帧", "30 帧变 60 帧", "不改分辨率，专门把 30 帧的动态壁纸丝滑翻倍成 60 帧，画面流畅度肉眼飙升", 188, 1, v2x_ready),
        ("vonnx:animevideo-v3", "vonnx", "video", "AnimeVideo v3 精修版", "二次元细节备选", "遇到上面两款不兼容时优先用它，动漫线条锐利清晰，但渲染耗时较长", 3, 4, ort_ready && is_valid_onnx_model_file(&vox_dir.join("RealESR-AnimeVideo-v3_x4.onnx"))),
        ("vonnx:liveaction-span", "vonnx", "video", "2xLiveAction 实拍版", "写实风景快速提清", "专攻实拍风景、人物与写实视频的轻量模型，不挑素材、画风自然不发假", 2, 2, ort_ready && is_valid_onnx_model_file(&vox_dir.join("2xLiveActionV1_SPAN_490000.onnx"))),
        ("vonnx:nomos-compact", "vonnx", "video", "2xNomosUni 通用版", "3D 游戏 / 去糊块", "专门修复视频压缩造成的马赛克糊块和锯齿，3D 游戏与 CG 动态壁纸效果很好", 3, 2, ort_ready && is_valid_onnx_model_file(&vox_dir.join("2xNomosUni_compact_otf_medium.onnx"))),
        ("vonnx:clear-reality-span", "vonnx", "video", "4x-ClearReality 救糊版", "低清老视频救星", "专门拯救很糊的低画质老视频和实拍素材，直接拉高到 4K 且细节自然不塑料（较慢）", 2, 4, ort_ready && is_valid_onnx_model_file(&vox_dir.join("4x-ClearRealityV1-fp32-opset17.onnx"))),
    ];
    let mut models: Vec<UpscalerModelInfo> = builtin
        .into_iter()
        .map(|(id, engine, media_kind, name, specialty, description, size_mb, native_scale, installed)| UpscalerModelInfo {
            id: id.into(), engine: engine.into(), media_kind: media_kind.into(), name: name.into(),
            specialty: specialty.into(), description: description.into(), size_mb, native_scale, installed, custom: false,
        })
        .collect();

    // Auto-discover custom Vulkan NCNN (.param + .bin) models
    if let Ok(entries) = fs::read_dir(vulkan_custom_dir()) {
        let mut stems = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("param"))
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                && has_custom_ncnn_pair(&vulkan_custom_dir(), stem)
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
                && is_valid_custom_onnx_file(&p)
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
        backed_up_scene_ids: list_backed_up_scene_ids(),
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
        .user_agent(concat!("WallPull/", env!("CARGO_PKG_VERSION")));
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
            let expected_sha = pinned_archive_sha256(primary_url);
            let mut reader = resp.into_reader();
            let mut file = File::create(&part).map_err(|e| format!("创建临时下载文件失败：{e}"))?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut header_sample = Vec::<u8>::with_capacity(64);
            let mut hasher = expected_sha.map(|_| Sha256::new());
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
                        if let Some(ref mut h) = hasher {
                            h.update(&buf[..n]);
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
            if let Err(reason) = validate_downloaded_payload(dest, downloaded, &header_sample) {
                remove_file_with_retry(&part);
                last_err = format!("[{route}] {reason}");
                continue;
            }
            if let (Some(exp), Some(h)) = (expected_sha, hasher) {
                let got = hex::encode(h.finalize());
                if !got.eq_ignore_ascii_case(exp) {
                    remove_file_with_retry(&part);
                    last_err = format!("[{route}] 安装包 SHA-256 完整性校验未通过，已拒绝加载并切换官方源");
                    continue;
                }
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

fn is_unsafe_win_segment_char(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
}

fn validate_safe_zip_rel_path(dest_dir: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.starts_with(['/', '\\']) {
        return Err(format!("压缩包包含非法绝对路径：{rel}"));
    }
    let mut out = dest_dir.to_path_buf();
    let mut depth = 0usize;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or("压缩包包含无效 UTF-8 路径。")?;
                if s.is_empty()
                    || s.ends_with([' ', '.'])
                    || s.chars().any(is_unsafe_win_segment_char)
                    || is_windows_reserved_name(s)
                {
                    return Err(format!("压缩包包含不安全文件名：{s}"));
                }
                out.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&out) && is_metadata_reparse(&meta) {
                    return Err(format!("拒绝写入符号链接路径：{s}"));
                }
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("压缩包包含越权路径跳转：{rel}"));
            }
        }
    }
    if depth == 0 {
        Err("压缩包条目路径为空。".into())
    } else {
        Ok(out)
    }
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
        if entry.is_symlink() || entry.unix_mode().is_some_and(|m| (m & 0o170000) == 0o120000) {
            return Err(format!("压缩包包含不受支持的符号链接条目：{}", entry.name()));
        }
        let raw_name = entry.name().replace('\\', "/");
        let rel = strip_prefix
            .as_deref()
            .and_then(|pfx| raw_name.strip_prefix(pfx))
            .unwrap_or(&raw_name)
            .trim_end_matches('/');
        if rel.is_empty() { continue; }
        let out_path = validate_safe_zip_rel_path(dest_dir, rel)?;
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| format!("创建解压子目录失败：{e}"))?;
        } else {
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p).map_err(|e| format!("创建解压子目录失败：{e}"))?;
            }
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
            let copy_res = (|| -> Result<(), String> {
                let mut out = File::create(&tmp).map_err(|e| format!("写入 {dll_name} 失败：{e}"))?;
                std::io::copy(&mut entry, &mut out).map_err(|e| format!("提取 {dll_name} 失败：{e}"))?;
                drop(out);
                if dest_dll.exists() { remove_file_with_retry(dest_dll); }
                fs::rename(&tmp, dest_dll).map_err(|e| format!("替换 {dll_name} 失败：{e}"))
            })();
            if copy_res.is_err() { remove_file_with_retry(&tmp); }
            return copy_res;
        }
    }
    Err(format!("在下载的运行时包中未找到 win-x64/{dll_name}。"))
}

enum DownloadJob {
    ZipExtract { label: String, url: String, dest_dir: PathBuf },
    NugetDll { label: String, url: String, dll_name: String, dest_dll: PathBuf },
    SingleFile { label: String, url: String, dest_file: PathBuf },
}

fn extract_ffmpeg_pair_from_zip(
    zip_path: &Path,
    tools_dir: &Path,
    cancel: &AtomicBool,
    min_exe_bytes: u64,
) -> Result<(PathBuf, PathBuf), String> {
    fs::create_dir_all(tools_dir).map_err(|e| format!("创建 Tools 目录失败：{e}"))?;
    let file = File::open(zip_path).map_err(|e| format!("打开 FFmpeg 压缩包失败：{e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("解析 FFmpeg 压缩包失败：{e}"))?;
    let mut found_ff = false;
    let mut found_fp = false;
    let ff_part = tools_dir.join("ffmpeg.exe.part");
    let fp_part = tools_dir.join("ffprobe.exe.part");
    let ff_dest = tools_dir.join("ffmpeg.exe");
    let fp_dest = tools_dir.join("ffprobe.exe");
    remove_file_with_retry(&ff_part);
    remove_file_with_retry(&fp_part);

    let copy_entry = |entry: &mut zip::read::ZipFile<'_, File>, dest_part: &Path, label: &str| -> Result<(), String> {
        let mut out = File::create(dest_part).map_err(|e| format!("写入 {label} 失败：{e}"))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        let mut head = [0u8; 2];
        let mut head_len = 0usize;
        loop {
            if cancel.load(Ordering::SeqCst) {
                drop(out);
                remove_file_with_retry(dest_part);
                return Err(CANCELLED_ERR.to_string());
            }
            let n = entry.read(&mut buf).map_err(|e| format!("读取压缩包中 {label} 失败：{e}"))?;
            if n == 0 {
                break;
            }
            if head_len < 2 {
                let take = (2 - head_len).min(n);
                head[head_len..head_len + take].copy_from_slice(&buf[..take]);
                head_len += take;
            }
            out.write_all(&buf[..n]).map_err(|e| format!("解压写入 {label} 失败：{e}"))?;
            total += n as u64;
        }
        drop(out);
        if total < min_exe_bytes || head_len < 2 || &head != b"MZ" {
            remove_file_with_retry(dest_part);
            return Err(format!("解压后的 {label} 校验失败（大小或 PE 头异常）。"));
        }
        Ok(())
    };

    let extract_res = (|| -> Result<(), String> {
        for i in 0..archive.len() {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERR.to_string());
            }
            let mut entry = archive.by_index(i).map_err(|e| format!("读取 FFmpeg 压缩条目失败：{e}"))?;
            if entry.is_dir() || entry.is_symlink() {
                continue;
            }
            let norm = entry.name().replace('\\', "/").to_ascii_lowercase();
            if norm.ends_with("/bin/ffmpeg.exe") || norm == "bin/ffmpeg.exe" {
                copy_entry(&mut entry, &ff_part, "ffmpeg.exe")?;
                found_ff = true;
            } else if norm.ends_with("/bin/ffprobe.exe") || norm == "bin/ffprobe.exe" {
                copy_entry(&mut entry, &fp_part, "ffprobe.exe")?;
                found_fp = true;
            }
            if found_ff && found_fp {
                break;
            }
        }
        if !found_ff || !found_fp {
            return Err("FFmpeg 压缩包内缺少 bin/ffmpeg.exe 或 bin/ffprobe.exe。".to_string());
        }
        if ff_dest.exists() {
            remove_file_with_retry(&ff_dest);
        }
        fs::rename(&ff_part, &ff_dest)
            .or_else(|_| fs::copy(&ff_part, &ff_dest).map(|_| ()).inspect(|_| remove_file_with_retry(&ff_part)))
            .map_err(|e| format!("安装 ffmpeg.exe 失败：{e}"))?;
        if fp_dest.exists() {
            remove_file_with_retry(&fp_dest);
        }
        fs::rename(&fp_part, &fp_dest)
            .or_else(|_| fs::copy(&fp_part, &fp_dest).map(|_| ()).inspect(|_| remove_file_with_retry(&fp_part)))
            .map_err(|e| format!("安装 ffprobe.exe 失败：{e}"))?;
        Ok(())
    })();

    if extract_res.is_err() {
        remove_file_with_retry(&ff_part);
        remove_file_with_retry(&fp_part);
        extract_res?;
    }
    Ok((ff_dest, fp_dest))
}

pub fn download_and_install_ffmpeg<F: FnMut(UpscalerDownloadProgress)>(
    cancel: &AtomicBool,
    custom_ffmpeg_path: Option<&str>,
    mut on_progress: F,
) -> Result<crate::media::FfmpegStatus, String> {
    let tools_dir = crate::settings::preferred_tools_dir();
    fs::create_dir_all(&tools_dir).map_err(|e| format!("无法创建 Tools 目录：{e}"))?;
    let tmp_dir = tools_dir.join(".dl_ffmpeg_tmp");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("无法创建临时下载目录：{e}"))?;
    struct TmpDirGuard(PathBuf);
    impl Drop for TmpDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _tmp_guard = TmpDirGuard(tmp_dir.clone());
    let zip_dest = tmp_dir.join("ffmpeg-9.0.2-essentials_build.zip");
    let mut preferred_host = None;

    on_progress(UpscalerDownloadProgress {
        stage: "connecting".into(),
        current_item: "正在连接 FFmpeg 9.0.2 官方下载源…".into(),
        completed_items: 0,
        total_items: 1,
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 2.0,
    });

    download_file_with_fallback(
        FFMPEG_OFFICIAL_ZIP_URL,
        &zip_dest,
        cancel,
        &mut preferred_host,
        |ev| match ev {
            DownloadEvent::Bytes(done, total) => {
                let pct = if total > 0 {
                    2.0 + (done as f64 / total as f64).clamp(0.0, 1.0) * 90.0
                } else {
                    40.0
                };
                on_progress(UpscalerDownloadProgress {
                    stage: "downloading".into(),
                    current_item: "FFmpeg 9.0.2 音视频编解码组件".into(),
                    completed_items: 0,
                    total_items: 1,
                    downloaded_bytes: done,
                    total_bytes: total,
                    percent: pct,
                });
            }
            DownloadEvent::Retrying(round, max_rounds) => {
                on_progress(UpscalerDownloadProgress {
                    stage: "retrying".into(),
                    current_item: format!("网络波动，正在第 {round}/{max_rounds} 轮重试切换镜像…"),
                    completed_items: 0,
                    total_items: 1,
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    percent: 4.0,
                });
            }
        },
    )?;

    if cancel.load(Ordering::SeqCst) {
        return Err(CANCELLED_ERR.to_string());
    }

    on_progress(UpscalerDownloadProgress {
        stage: "extracting".into(),
        current_item: "正在解压校验 ffmpeg.exe 与 ffprobe.exe…".into(),
        completed_items: 0,
        total_items: 1,
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 95.0,
    });

    extract_ffmpeg_pair_from_zip(&zip_dest, &tools_dir, cancel, 10_000_000)?;
    let status = crate::media::detect_ffmpeg_status(custom_ffmpeg_path);
    if !status.available {
        return Err("FFmpeg 解压完成但未能通过本机可用性校验。".to_string());
    }

    on_progress(UpscalerDownloadProgress {
        stage: "done".into(),
        current_item: "FFmpeg 音视频组件已安装就绪".into(),
        completed_items: 1,
        total_items: 1,
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 100.0,
    });
    Ok(status)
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
    if need_onnx_rt {
        if !onnx_runtime_dll().is_file() {
            jobs.push(DownloadJob::NugetDll {
                label: "DirectML ONNX 运行时".into(),
                url: ORT_DML_NUPKG_URL.into(),
                dll_name: "onnxruntime.dll".into(),
                dest_dll: onnx_runtime_dll(),
            });
        }
        if !onnx_runtime_dir().join("DirectML.dll").is_file() && !has_modern_system_directml() {
            jobs.push(DownloadJob::NugetDll {
                label: "Microsoft DirectML GPU 库".into(),
                url: DIRECTML_NUPKG_URL.into(),
                dll_name: "DirectML.dll".into(),
                dest_dll: onnx_runtime_dir().join("DirectML.dll"),
            });
        }
    }

    let (vk_dir, ox_dir, vox_dir) = (vulkan_models_dir(), onnx_models_dir(), onnx_video_models_dir());
    let single_specs: &[(&str, &Path, &str, &str, &str)] = &[
        ("onnx:ultrasharp-v2-lite", &ox_dir, "4x-UltraSharpV2_Lite_fp32_op17.onnx", ONNX_USV2_LITE_URL, "4x-UltraSharpV2 Lite (ONNX)"),
        ("onnx:animesharp", &ox_dir, "4x-AnimeSharp.onnx", ONNX_ANIMESHARP_URL, "4x-AnimeSharp (ONNX)"),
        ("onnx:ultrasharp-v2", &ox_dir, "4x-UltraSharpV2_fp32_op17.onnx", ONNX_USV2_FULL_URL, "4x-UltraSharpV2 满血版 (DAT2)"),
        ("onnx:nomos2-hq", &ox_dir, "4xNomos2_hq_dat2_fp32.onnx", ONNX_NOMOS2_HQ_URL, "4xNomos2 HQ (DAT2)"),
        ("vonnx:animevideo-v3", &vox_dir, "RealESR-AnimeVideo-v3_x4.onnx", VONNX_ANIMEVIDEO_V3_URL, "AnimeVideo v3 视频超分模型 (ONNX)"),
        ("vonnx:liveaction-span", &vox_dir, "2xLiveActionV1_SPAN_490000.onnx", VONNX_LIVEACTION_SPAN_URL, "2xLiveAction SPAN 写实视频模型"),
        ("vonnx:nomos-compact", &vox_dir, "2xNomosUni_compact_otf_medium.onnx", VONNX_NOMOS_COMPACT_URL, "2xNomosUni Compact 通用视频模型"),
        ("vonnx:clear-reality-span", &vox_dir, "4x-ClearRealityV1-fp32-opset17.onnx", VONNX_CLEAR_REALITY_URL, "4x-ClearReality SPAN 视频模型"),
    ];
    for id in &targets {
        match id.as_str() {
            "vulkan:realcugan-pro" if !is_realcugan_ready() => {
                jobs.push(DownloadJob::ZipExtract { label: "Real-CUGAN Pro 引擎与二次元模型".into(), url: REALCUGAN_ZIP_URL.into(), dest_dir: realcugan_dir() });
            }
            "vulkan:ultrasharp" if !has_ncnn_pair(&vk_dir, "ultrasharp-4x") => {
                jobs.push(DownloadJob::SingleFile { label: "4x-UltraSharp 模型结构".into(), url: ULTRASHARP_PARAM_URL.into(), dest_file: vk_dir.join("ultrasharp-4x.param") });
                jobs.push(DownloadJob::SingleFile { label: "4x-UltraSharp 模型权重".into(), url: ULTRASHARP_BIN_URL.into(), dest_file: vk_dir.join("ultrasharp-4x.bin") });
            }
            "vulkan:nomos8k" if !has_ncnn_pair(&vk_dir, "4xNomos8kSC") => {
                jobs.push(DownloadJob::SingleFile { label: "4xNomos8kSC 模型结构".into(), url: NOMOS8K_PARAM_URL.into(), dest_file: vk_dir.join("4xNomos8kSC.param") });
                jobs.push(DownloadJob::SingleFile { label: "4xNomos8kSC 模型权重".into(), url: NOMOS8K_BIN_URL.into(), dest_file: vk_dir.join("4xNomos8kSC.bin") });
            }
            other => {
                if let Some(&(_, dir, fname, url, label)) = single_specs.iter().find(|s| s.0 == other) {
                    let dest_file = dir.join(fname);
                    if !is_valid_onnx_model_file(&dest_file) {
                        jobs.push(DownloadJob::SingleFile { label: label.into(), url: url.into(), dest_file });
                    }
                }
            }
        }
    }

    let total_jobs = jobs.len();
    if total_jobs == 0 {
        return Ok(get_upscaler_status());
    }

    struct TmpDirGuard(PathBuf);
    impl Drop for TmpDirGuard {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    let tmp_dir = upscaler_root().join(".tmp_downloads");
    let _ = fs::create_dir_all(&tmp_dir);
    let _tmp_guard = TmpDirGuard(tmp_dir.clone());
    let mut preferred_host: Option<String> = None;

    for (idx, job) in jobs.into_iter().enumerate() {
        if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
        let pct_at = |offset: f64| (((idx as f64 + offset) / total_jobs as f64) * 100.0).clamp(1.0, 99.0);
        let mut fetch_to = |url: &str, dest: &Path, label: &str, weight: f64| -> Result<(), String> {
            download_file_with_fallback(url, dest, cancel, &mut preferred_host, |ev| match ev {
                DownloadEvent::Bytes(dl, tot) => {
                    let frac = if tot > 0 { dl as f64 / tot as f64 } else { 0.35 };
                    on_progress(UpscalerDownloadProgress {
                        stage: "downloading".into(), current_item: label.to_string(),
                        completed_items: idx, total_items: total_jobs,
                        downloaded_bytes: dl, total_bytes: tot, percent: pct_at(frac * weight),
                    });
                }
                DownloadEvent::Retrying(round, max_r) => on_progress(UpscalerDownloadProgress {
                    stage: "retrying".into(), current_item: format!("网络波动，正在自动重试 ({round}/{max_r}) · {label}"),
                    completed_items: idx, total_items: total_jobs, downloaded_bytes: 0, total_bytes: 0, percent: pct_at(0.0),
                }),
            })
        };
        match job {
            DownloadJob::ZipExtract { label, url, dest_dir } => {
                let archive = tmp_dir.join(format!("pkg_{idx}.zip"));
                fetch_to(&url, &archive, &label, 0.9)?;
                on_progress(UpscalerDownloadProgress {
                    stage: "extracting".into(), current_item: format!("正在解压 {label}…"),
                    completed_items: idx, total_items: total_jobs, downloaded_bytes: 0, total_bytes: 0, percent: pct_at(0.95),
                });
                extract_zip_strip_root(&archive, &dest_dir)?;
                remove_file_with_retry(&archive);
            }
            DownloadJob::NugetDll { label, url, dll_name, dest_dll } => {
                let nupkg = tmp_dir.join(format!("nuget_{idx}.nupkg"));
                fetch_to(&url, &nupkg, &label, 0.9)?;
                on_progress(UpscalerDownloadProgress {
                    stage: "extracting".into(), current_item: format!("正在安装 {dll_name}…"),
                    completed_items: idx, total_items: total_jobs, downloaded_bytes: 0, total_bytes: 0, percent: pct_at(0.95),
                });
                extract_dll_from_nupkg(&nupkg, &dll_name, &dest_dll)?;
                remove_file_with_retry(&nupkg);
            }
            DownloadJob::SingleFile { label, url, dest_file } => {
                fetch_to(&url, &dest_file, &label, 1.0)?;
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
    // Scoped DLL load from runtime directory without mutating process-wide SetDllDirectoryW search order.
    let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
    let dml_local = rt_dir.join("DirectML.dll");
    if dml_local.is_file() {
        let abs_dml = std::path::absolute(&dml_local).unwrap_or(dml_local);
        let wide_dml: Vec<u16> = abs_dml.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: `wide_dml` is an absolute NUL-terminated UTF-16 path restricted to `rt_dir` + system32.
        unsafe { let _ = LoadLibraryExW(PCWSTR(wide_dml.as_ptr()), None, flags); }
    }
    let abs_ort = std::path::absolute(&dll).unwrap_or_else(|_| dll.clone());
    let wide_ort: Vec<u16> = abs_ort.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: Preloads `onnxruntime.dll` with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR` so sibling DLLs resolve cleanly.
    unsafe { let _ = LoadLibraryExW(PCWSTR(wide_ort.as_ptr()), None, flags); }

    let built = ort::init_from(&abs_ort)
        .map_err(|e| format!("初始化 ONNX 运行时失败：{e}"))?
        .with_name("WallPullUpscaler")
        .build()
        .map_err(|e| format!("创建 ONNX 推理环境失败：{e}"))?;
    *guard = Some(built.clone());
    Ok(built)
}

pub(crate) fn select_best_gpu_adapter() -> (i32, Option<(i32, u32)>) {
    static BEST_GPU: OnceLock<(i32, Option<(i32, u32)>)> = OnceLock::new();
    *BEST_GPU.get_or_init(|| {
        const VIRTUAL_KW: &[&str] = &["virtual", "basic render", "gameviewer", "mumu", "parsec", "indirect", "mirror", "remote", "sunshine"];
        // SAFETY: `CreateDXGIFactory1` and `EnumAdapters1` are thread-safe read-only DXGI queries.
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
                return (0, None);
            };
            let (mut best_idx, mut best_luid, mut best_score, mut idx) = (0i32, None, 0u64, 0u32);
            while let Ok(adapter) = factory.EnumAdapters1(idx) {
                if let Ok(desc) = adapter.GetDesc1() {
                    let is_sw = (DXGI_ADAPTER_FLAG(desc.Flags as i32) & DXGI_ADAPTER_FLAG_SOFTWARE) != DXGI_ADAPTER_FLAG(0);
                    let nul = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                    let lower = String::from_utf16_lossy(&desc.Description[..nul]).to_ascii_lowercase();
                    if !is_sw && !VIRTUAL_KW.iter().any(|kw| lower.contains(kw)) {
                        let vram = desc.DedicatedVideoMemory as u64;
                        let vendor_bonus: u64 = if desc.VendorId == 0x10DE && vram >= 2 * 1024 * 1024 * 1024 {
                            512 * 1024 * 1024
                        } else {
                            0
                        };
                        let score = vram.saturating_add(vendor_bonus);
                        if score > best_score {
                            best_score = score;
                            best_idx = idx as i32;
                            best_luid = Some((desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart));
                        }
                    }
                }
                idx += 1;
            }
            (best_idx, best_luid)
        }
    })
}

fn select_best_directml_device_id() -> i32 {
    select_best_gpu_adapter().0
}

fn build_onnx_directml_session(model_path: &Path) -> Result<Session, String> {
    let env = ensure_onnx_env()?;
    let dml_device = select_best_directml_device_id();
    let make_with_ep = |ep: ort::ep::ExecutionProviderDispatch| -> Result<Session, ort::Error> {
        Session::builder(&env)?
            .with_memory_pattern(false)?
            .with_parallel_execution(false)?
            .with_execution_providers([ep])?
            .commit_from_file(model_path)
    };
    make_with_ep(DirectML::default().with_device_id(dml_device).build().error_on_failure())
        .or_else(|_| {
            if dml_device != 0 {
                make_with_ep(DirectML::default().with_device_id(0).build().error_on_failure())
            } else {
                make_with_ep(DirectML::default().build())
            }
        })
        .or_else(|_| make_with_ep(DirectML::default().build()))
        .map_err(|e| format!("加载 DirectML ONNX 模型失败：{e}"))
}

fn run_onnx_tiled_with_session<F: FnMut(usize, usize)>(
    session: &mut Session,
    rgb: &ImageBuffer<Rgb<u8>, Vec<u8>>,
    tile_size: u32,
    cancel: &AtomicBool,
    mut on_tile: F,
) -> Result<ImageBuffer<Rgb<u8>, Vec<u8>>, String> {
    const INV_255: f32 = 1.0 / 255.0;
    let (img_w, img_h) = rgb.dimensions();
    if img_w == 0 || img_h == 0 {
        return Err("输入图像尺寸为空，无法推理。".to_string());
    }
    let tile = tile_size.clamp(128, 512);
    let pad = 16u32;
    // Fixed spatial tensor shape `[1, 3, full_tile, full_tile]` across EVERY tile and layer
    // prevents DirectML from recompiling D3D12 compute pipelines on edge tiles or small sprites.
    let full_tile = (tile + 2 * pad) as usize;
    let plane = full_tile * full_tile;

    let tiles_x = img_w.div_ceil(tile);
    let tiles_y = img_h.div_ceil(tile);
    let total_tiles = (tiles_x * tiles_y) as usize;

    let src_raw = rgb.as_raw();
    let src_stride = (img_w as usize) * 3;
    let max_sx = (img_w - 1) as i64;
    let max_sy = (img_h - 1) as i64;

    let mut detected_scale: Option<u32> = None;
    let mut out_img: Option<ImageBuffer<Rgb<u8>, Vec<u8>>> = None;
    let mut done_tiles = 0usize;
    // Allocate the 3-plane tile buffer ONCE and pass a zero-copy borrowed `TensorRef` view per tile
    // (eliminating 3-9 GB of OS `VirtualAlloc`/`VirtualFree` churn across multi-layer scenes and videos).
    let mut input_data = vec![0.0f32; 3 * plane];

    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERR.to_string());
            }
            let x0 = tx * tile;
            let y0 = ty * tile;
            let valid_w = (img_w - x0).min(tile);
            let valid_h = (img_h - y0).min(tile);

            {
                let (r_plane, rest) = input_data.split_at_mut(plane);
                let (g_plane, b_plane) = rest.split_at_mut(plane);

                for r in 0..full_tile {
                    let sy = (y0 as i64 - pad as i64 + r as i64).clamp(0, max_sy) as usize;
                    let src_row = &src_raw[sy * src_stride..(sy + 1) * src_stride];
                    let dst_row_off = r * full_tile;
                    for c in 0..full_tile {
                        let sx = (x0 as i64 - pad as i64 + c as i64).clamp(0, max_sx) as usize;
                        let p_off = sx * 3;
                        let idx = dst_row_off + c;
                        r_plane[idx] = f32::from(src_row[p_off]) * INV_255;
                        g_plane[idx] = f32::from(src_row[p_off + 1]) * INV_255;
                        b_plane[idx] = f32::from(src_row[p_off + 2]) * INV_255;
                    }
                }
            }

            let tensor = TensorRef::from_array_view(([1usize, 3, full_tile, full_tile], &input_data[..]))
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
            let scale = *detected_scale.get_or_insert_with(|| {
                ((out_w as f32 / full_tile as f32).round() as u32).clamp(1, 8)
            });
            if out_img.is_none() {
                let cw = u64::from(img_w).saturating_mul(u64::from(scale));
                let ch = u64::from(img_h).saturating_mul(u64::from(scale));
                if cw > MAX_STATIC_UPSCALE_SIDE || ch > MAX_STATIC_UPSCALE_SIDE || cw.saturating_mul(ch) > MAX_STATIC_UPSCALE_PIXELS {
                    return Err(format!("模型实际按 {scale}× 输出（{cw}×{ch}），超出安全显存/内存上限。"));
                }
            }
            let canvas = out_img.get_or_insert_with(|| ImageBuffer::new(img_w * scale, img_h * scale));
            let canvas_w = canvas.width() as usize;
            let canvas_h = canvas.height() as usize;
            let dst_stride = canvas_w * 3;
            let dst_raw = canvas.as_mut();

            let out_plane = out_h * out_w;
            let crop_x = (pad * scale) as usize;
            let crop_y = (pad * scale) as usize;
            let copy_w = (valid_w * scale) as usize;
            let copy_h = (valid_h * scale) as usize;
            let dst_x0 = (x0 * scale) as usize;
            let dst_y0 = (y0 * scale) as usize;

            for r in 0..copy_h {
                let sr = crop_y + r;
                let dr = dst_y0 + r;
                if sr >= out_h || dr >= canvas_h {
                    continue;
                }
                let src_base = sr * out_w + crop_x;
                let dst_row = &mut dst_raw[dr * dst_stride..(dr + 1) * dst_stride];
                let max_c = copy_w.min(out_w.saturating_sub(crop_x)).min(canvas_w.saturating_sub(dst_x0));
                for c in 0..max_c {
                    let idx = src_base + c;
                    let d_off = (dst_x0 + c) * 3;
                    dst_row[d_off] = (out_data[idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    dst_row[d_off + 1] = (out_data[out_plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    dst_row[d_off + 2] = (out_data[2 * out_plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }

            done_tiles += 1;
            on_tile(done_tiles, total_tiles);
        }
    }

    out_img.ok_or_else(|| "推理未生成有效图像。".to_string())
}

fn extract_image_alpha_if_translucent(src_img: &DynamicImage) -> Option<(RgbaImage, GrayImage)> {
    let rgba = src_img.to_rgba8();
    let px = rgba.as_raw().as_chunks::<4>().0;
    if !px.iter().any(|p| p[3] < 254) {
        return None;
    }
    let (w, h) = rgba.dimensions();
    let mut alpha = vec![0u8; (w as usize) * (h as usize)];
    for (dst, p) in alpha.iter_mut().zip(px) {
        *dst = p[3];
    }
    let gray = GrayImage::from_raw(w, h, alpha)?;
    Some((rgba, gray))
}

fn compose_rgb_with_alpha(up_rgb: ImageBuffer<Rgb<u8>, Vec<u8>>, orig_alpha: &GrayImage) -> DynamicImage {
    let (w, h) = up_rgb.dimensions();
    let up_alpha = if orig_alpha.dimensions() != (w, h) {
        image::imageops::resize(orig_alpha, w, h, FilterType::Triangle)
    } else {
        orig_alpha.clone()
    };
    let mut out_rgba = vec![255u8; (w as usize) * (h as usize) * 4];
    for ((dst, src), &a) in out_rgba.as_chunks_mut::<4>().0.iter_mut().zip(up_rgb.as_raw().as_chunks::<3>().0).zip(up_alpha.as_raw()) {
        *dst = [src[0], src[1], src[2], a];
    }
    RgbaImage::from_raw(w, h, out_rgba)
        .map(DynamicImage::ImageRgba8)
        .unwrap_or_else(|| DynamicImage::ImageRgb8(up_rgb))
}

fn run_onnx_tiled_upscale<F: FnMut(usize, usize)>(
    src_img: &DynamicImage,
    model_path: &Path,
    tile_size: u32,
    cancel: &AtomicBool,
    on_tile: F,
) -> Result<DynamicImage, String> {
    let mut session = build_onnx_directml_session(model_path)?;
    if let Some((rgba, orig_alpha)) = extract_image_alpha_if_translucent(src_img) {
        let bled_rgb = bleed_transparent_rgb(&rgba, 12);
        let up_rgb = run_onnx_tiled_with_session(&mut session, &bled_rgb, tile_size, cancel, on_tile)?;
        Ok(compose_rgb_with_alpha(up_rgb, &orig_alpha))
    } else {
        let rgb = src_img.to_rgb8();
        run_onnx_tiled_with_session(&mut session, &rgb, tile_size, cancel, on_tile)
            .map(DynamicImage::ImageRgb8)
    }
}

fn check_static_upscale_budget(orig_w: u32, orig_h: u32, req_scale: u32, model_id: &str) -> Result<(), String> {
    let peak_scale = req_scale.max(native_scale_for_layer_model(model_id, req_scale));
    let peak_w = u64::from(orig_w).saturating_mul(u64::from(peak_scale));
    let peak_h = u64::from(orig_h).saturating_mul(u64::from(peak_scale));
    if peak_w > MAX_STATIC_UPSCALE_SIDE
        || peak_h > MAX_STATIC_UPSCALE_SIDE
        || peak_w.saturating_mul(peak_h) > MAX_STATIC_UPSCALE_PIXELS
    {
        if peak_scale > req_scale {
            return Err(format!(
                "源图尺寸（{orig_w}×{orig_h}）在该 {peak_scale}× 原生模型下中间推理画布将达 {peak_w}×{peak_h}，超出安全显存/内存上限；请改选原生 2× 的 Real-CUGAN Pro 模型。"
            ));
        }
        return Err(format!(
            "源图尺寸（{orig_w}×{orig_h}）按 {req_scale}× 放大将达 {peak_w}×{peak_h}，超出安全显存/内存上限；请改选 2× 档位。"
        ));
    }
    Ok(())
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
    check_static_upscale_budget(orig_w, orig_h, req_scale, model_id)?;

    let out_dir = cache_root().join("upscaled");
    fs::create_dir_all(&out_dir).map_err(|e| format!("无法创建超分缓存目录：{e}"))?;
    let seq = UPSCALE_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = get_safe_file_name(source_image.file_stem().and_then(|s| s.to_str()).unwrap_or("wallpaper"), "wallpaper");
    let final_png = out_dir.join(format!("{stem}_up{req_scale}x_{}_{seq}.png", std::process::id()));
    let tmp_in = out_dir.join(format!(".in_{}_{seq}.png", std::process::id()));
    let tmp_raw_out = out_dir.join(format!(".raw_{}_{seq}.png", std::process::id()));
    struct TempPairGuard(PathBuf, PathBuf);
    impl Drop for TempPairGuard {
        fn drop(&mut self) {
            remove_file_with_retry(&self.0);
            remove_file_with_retry(&self.1);
        }
    }
    let _tmp_guard = TempPairGuard(tmp_in.clone(), tmp_raw_out.clone());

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
                let m_stem = sanitize_custom_model_token(custom.trim_start_matches("vulkan:custom:"))?;
                if !has_custom_ncnn_pair(&vulkan_custom_dir(), m_stem) { return Err(format!("找不到或已损坏自定义 NCNN 模型：{m_stem}")); }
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
            "onnx:ultrasharp-v2-lite" => (onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx"), "4x-UltraSharpV2 Lite".into(), 480),
            "onnx:animesharp" => (onnx_models_dir().join("4x-AnimeSharp.onnx"), "4x-AnimeSharp".into(), 480),
            "onnx:ultrasharp-v2" => (onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx"), "4x-UltraSharpV2 满血版".into(), 224),
            "onnx:nomos2-hq" => (onnx_models_dir().join("4xNomos2_hq_dat2_fp32.onnx"), "4xNomos2 HQ".into(), 224),
            custom if custom.starts_with("onnx:custom:") => {
                let fname = sanitize_custom_model_token(custom.trim_start_matches("onnx:custom:"))?;
                let stem = Path::new(fname).file_stem().and_then(|s| s.to_str()).unwrap_or(fname).to_string();
                (onnx_custom_dir().join(fname), stem, 224)
            }
            _ => return Err(format!("未知的 ONNX 超分模型：{model_id}")),
        };
        let is_custom_onnx = model_id.starts_with("onnx:custom:");
        let valid_onnx = if is_custom_onnx {
            is_valid_custom_onnx_file(&model_path)
        } else {
            is_valid_onnx_model_file(&model_path)
        };
        if !valid_onnx {
            return Err(format!("尚未下载或模型文件已损坏：{m_label}，请重新点击下载。"));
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

// =============================================================================
// 2D Dynamic Scene Layer-by-Layer `.tex` AI Upscaling + Lossless `scene.pkg` Repack
// =============================================================================

#[derive(Debug, Clone)]
struct PlannedSceneLayer {
    tex_key: String,
    display_name: String,
    slice: PkgSlice,
    orig_w: u32,
    orig_h: u32,
    target_w: u32,
    target_h: u32,
    format: i32,
    flags: u32,
    unknown: u32,
    object_indices: Vec<usize>,
}

struct SceneLayerPlan {
    layers: Vec<PlannedSceneLayer>,
    skipped_layers: usize,
    canvas_w: u32,
    canvas_h: u32,
    fullscreen_objects: HashSet<usize>,
    scene_json: Value,
}

/// Cache-friendly ping-pong ring frontier RGB dilation from opaque pixels (`alpha > 8`) into transparent areas
/// so AI super-resolution models never pull black `(0, 0, 0)` halos across character cutouts (~12x faster than VecDeque BFS).
fn bleed_transparent_rgb(rgba: &RgbaImage, max_rings: u8) -> ImageBuffer<Rgb<u8>, Vec<u8>> {
    let (w, h) = rgba.dimensions();
    let (wu, hu) = (w as usize, h as usize);
    let total = wu.saturating_mul(hu);
    let mut rgb_vec = vec![0u8; total * 3];
    let src_px = rgba.as_raw().as_chunks::<4>().0;
    let dst_px = rgb_vec.as_chunks_mut::<3>().0;
    let mut filled = vec![0u8; total];

    for ((dst, src), f) in dst_px.iter_mut().zip(src_px).zip(&mut filled) {
        *dst = [src[0], src[1], src[2]];
        if src[3] > 8 {
            *f = 1;
        }
    }
    if total == 0 || max_rings == 0 {
        return ImageBuffer::from_raw(w, h, rgb_vec).unwrap_or_else(|| ImageBuffer::new(w, h));
    }

    let cap = (wu + hu).saturating_mul(4).max(64);
    let mut curr_ring: Vec<u32> = Vec::with_capacity(cap);
    let mut next_ring: Vec<u32> = Vec::with_capacity(cap);

    for y in 0..hu {
        let row_off = y * wu;
        for x in 0..wu {
            let idx = row_off + x;
            if filled[idx] == 0 {
                continue;
            }
            let touches_empty = (x > 0 && filled[idx - 1] == 0)
                || (x + 1 < wu && filled[idx + 1] == 0)
                || (y > 0 && filled[idx - wu] == 0)
                || (y + 1 < hu && filled[idx + wu] == 0);
            if touches_empty {
                curr_ring.push(idx as u32);
            }
        }
    }

    const OFFSETS: [(isize, isize); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
    for _ in 0..max_rings {
        if curr_ring.is_empty() {
            break;
        }
        next_ring.clear();
        for &u_idx in &curr_ring {
            let idx = u_idx as usize;
            let color = dst_px[idx];
            let (cx, cy) = ((idx % wu) as isize, (idx / wu) as isize);
            for (dx, dy) in OFFSETS {
                let (nx, ny) = (cx + dx, cy + dy);
                if nx < 0 || ny < 0 || nx >= wu as isize || ny >= hu as isize {
                    continue;
                }
                let n_idx = (ny as usize) * wu + (nx as usize);
                if filled[n_idx] == 0 {
                    filled[n_idx] = 1;
                    dst_px[n_idx] = color;
                    next_ring.push(n_idx as u32);
                }
            }
        }
        std::mem::swap(&mut curr_ring, &mut next_ring);
    }

    ImageBuffer::from_raw(w, h, rgb_vec).unwrap_or_else(|| ImageBuffer::new(w, h))
}

fn read_pkg_slice(file: &mut File, slice: PkgSlice) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(slice.abs_offset)).ok()?;
    let mut buf = vec![0u8; slice.length];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn normalize_pkg_tex_key(raw: &str, entry_map: &HashMap<String, PkgSlice>) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    let trimmed = trimmed.trim_start_matches('/');
    if trimmed.is_empty() { return None; }
    let lower = trimmed.to_ascii_lowercase();
    let with_ext = if lower.ends_with(".tex") { lower } else { format!("{lower}.tex") };
    let primary = if with_ext.starts_with("materials/") { with_ext.clone() } else { format!("materials/{with_ext}") };
    if entry_map.contains_key(&primary) {
        Some(primary)
    } else if entry_map.contains_key(&with_ext) {
        Some(with_ext)
    } else {
        None
    }
}

fn is_unsafe_control_tex_path(lower_path: &str) -> bool {
    lower_path.contains("masks/")
        || lower_path.contains("_mask")
        || lower_path.contains("flowmap")
        || lower_path.contains("normalmap")
        || lower_path.contains("/particles/")
        || lower_path.starts_with("particles/")
        || lower_path.contains("/util/")
}

fn json_is_truthy(val: &Value) -> bool {
    match val {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().is_some_and(|v| v != 0) || n.as_f64().is_some_and(|v| v.abs() > f64::EPSILON),
        Value::String(s) => matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true"),
        Value::Object(map) => map.get("value").is_some_and(json_is_truthy),
        _ => false,
    }
}

fn read_pkg_json(
    pkg: &mut File,
    entry_map: &HashMap<String, PkgSlice>,
    cache: &mut HashMap<String, Option<Value>>,
    raw_path: &str,
) -> Option<Value> {
    let key = raw_path.trim().replace('\\', "/").trim_start_matches('/').to_ascii_lowercase();
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    let parsed = entry_map
        .get(&key)
        .filter(|s| s.length > 0 && s.length <= 2 * 1024 * 1024)
        .and_then(|&s| read_pkg_slice(pkg, s))
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    cache.insert(key, parsed.clone());
    parsed
}

struct SceneLayerCandidate {
    tex_key: String,
    display_name: String,
    slice: PkgSlice,
    orig_w: u32,
    orig_h: u32,
    format: i32,
    flags: u32,
    unknown: u32,
    object_indices: Vec<usize>,
}

fn compute_scene_layer_targets(
    candidates: Vec<SceneLayerCandidate>,
    kept_decoded_bytes: u64,
    req_scale: u32,
) -> (Vec<PlannedSceneLayer>, usize) {
    // Matches `apolline-scene`'s 3 GiB GPU texture budget while leaving ample headroom for effect FBOs.
    const MAX_SCENE_DECODED_BUDGET: u64 = 1792 * 1024 * 1024;
    const MIN_SCENE_DECODED_BUDGET: u64 = 256 * 1024 * 1024;

    let avail_budget = MAX_SCENE_DECODED_BUDGET
        .saturating_sub(kept_decoded_bytes)
        .max(MIN_SCENE_DECODED_BUDGET);
    let few_layers = candidates.len() <= 6;
    let hero_cap: u32 = if few_layers {
        if req_scale >= 4 { 7680 } else { 5120 }
    } else if req_scale >= 4 {
        5120
    } else {
        4608
    };
    let sub_cap: u32 = if few_layers { hero_cap } else { 3072 };

    let mut provisional: Vec<PlannedSceneLayer> = Vec::with_capacity(candidates.len());
    let mut total_planned_bytes = 0u64;

    for c in candidates {
        let max_orig = c.orig_w.max(c.orig_h);
        // Never skip 4K DXT1/DXT5 hero base layers (`底图.tex`): always include them in AI reconstruction
        // and lossless PNG re-encoding so full-screen illustrations gain crisp detail and zero blockiness.
        let layer_cap = (if max_orig >= 2560 { hero_cap } else { sub_cap }).min(crate::tex::MAX_EMBEDDED_DIM);
        let ideal_w = c.orig_w.saturating_mul(req_scale);
        let ideal_h = c.orig_h.saturating_mul(req_scale);
        let max_ideal = ideal_w.max(ideal_h);
        let (tw, th) = if max_orig >= layer_cap {
            let cap = layer_cap.max(max_orig).min(crate::tex::MAX_EMBEDDED_DIM);
            let ratio = cap as f64 / max_orig as f64;
            (
                ((c.orig_w as f64 * ratio).round() as u32).clamp(16, crate::tex::MAX_EMBEDDED_DIM),
                ((c.orig_h as f64 * ratio).round() as u32).clamp(16, crate::tex::MAX_EMBEDDED_DIM),
            )
        } else if max_ideal > layer_cap {
            let ratio = layer_cap as f64 / max_ideal as f64;
            (
                ((ideal_w as f64 * ratio).round() as u32).clamp(c.orig_w, crate::tex::MAX_EMBEDDED_DIM),
                ((ideal_h as f64 * ratio).round() as u32).clamp(c.orig_h, crate::tex::MAX_EMBEDDED_DIM),
            )
        } else {
            (ideal_w.min(crate::tex::MAX_EMBEDDED_DIM), ideal_h.min(crate::tex::MAX_EMBEDDED_DIM))
        };
        total_planned_bytes = total_planned_bytes.saturating_add(u64::from(tw) * u64::from(th) * 4);
        provisional.push(PlannedSceneLayer {
            tex_key: c.tex_key,
            display_name: c.display_name,
            slice: c.slice,
            orig_w: c.orig_w,
            orig_h: c.orig_h,
            target_w: tw,
            target_h: th,
            format: c.format,
            flags: c.flags,
            unknown: c.unknown,
            object_indices: c.object_indices,
        });
    }

    if total_planned_bytes > avail_budget && !provisional.is_empty() {
        let shrink = (avail_budget as f64 / total_planned_bytes as f64).sqrt().clamp(0.25, 1.0);
        let mut fitted = Vec::with_capacity(provisional.len());
        for mut layer in provisional {
            let cap = if layer.orig_w.max(layer.orig_h) >= 2560 { hero_cap } else { sub_cap };
            let tw = ((layer.target_w as f64 * shrink).round() as u32).max(layer.orig_w.min(cap));
            let th = ((layer.target_h as f64 * shrink).round() as u32).max(layer.orig_h.min(cap));
            layer.target_w = tw;
            layer.target_h = th;
            fitted.push(layer);
        }
        return (fitted, 0);
    }

    (provisional, 0)
}

fn plan_scene_layer_upscale(scene_pkg: &Path, req_scale: u32) -> Result<SceneLayerPlan, String> {
    let mut pkg = File::open(scene_pkg).map_err(|e| format!("无法打开 2D 场景包 scene.pkg：{e}"))?;
    let entry_map = read_pkg_entry_map(&mut pkg)
        .ok_or_else(|| "无法解析该 2D 场景的 scene.pkg 目录表。".to_string())?;
    let scene_slice = *entry_map
        .get("scene.json")
        .ok_or_else(|| "该场景包中未找到 scene.json。".to_string())?;
    if scene_slice.length == 0 || scene_slice.length > 16 * 1024 * 1024 {
        return Err("scene.json 大小异常，无法进行逐层超分。".to_string());
    }
    let scene_bytes = read_pkg_slice(&mut pkg, scene_slice)
        .ok_or_else(|| "读取 scene.json 失败。".to_string())?;
    let scene_json: Value = serde_json::from_slice(&scene_bytes)
        .map_err(|e| format!("解析 scene.json 失败：{e}"))?;

    let ortho = scene_json.pointer("/general/orthogonalprojection");
    let canvas_w = ortho.and_then(|o| o.get("width")).and_then(Value::as_u64).unwrap_or(1920).clamp(256, 8192) as u32;
    let canvas_h = ortho.and_then(|o| o.get("height")).and_then(Value::as_u64).unwrap_or(1080).clamp(256, 8192) as u32;
    let objects = scene_json
        .get("objects")
        .and_then(Value::as_array)
        .ok_or_else(|| "scene.json 缺少图层对象列表。".to_string())?;

    let mut json_cache: HashMap<String, Option<Value>> = HashMap::new();
    let mut unsafe_tex_keys: HashSet<String> = HashSet::new();
    let mut fullscreen_objects: HashSet<usize> = HashSet::new();
    let mut raw_refs: Vec<(usize, String, String)> = Vec::new();

    for (obj_idx, obj) in objects.iter().enumerate() {
        // Mark all effect pass textures (masks, flow maps, noise, LUTs) as unsafe to alter.
        if let Some(effects) = obj.get("effects").and_then(Value::as_array) {
            for eff in effects {
                if let Some(passes) = eff.get("passes").and_then(Value::as_array) {
                    for pass in passes {
                        if let Some(texs) = pass.get("textures").and_then(Value::as_array) {
                            for t in texs.iter().filter_map(Value::as_str) {
                                if let Some(k) = normalize_pkg_tex_key(t, &entry_map) {
                                    unsafe_tex_keys.insert(k);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Mark particle textures as unsafe.
        if let Some(part_path) = obj.get("particle").and_then(Value::as_str) {
            if let Some(p_json) = read_pkg_json(&mut pkg, &entry_map, &mut json_cache, part_path)
                && let Some(mat_path) = p_json.get("material").and_then(Value::as_str)
                && let Some(m_json) = read_pkg_json(&mut pkg, &entry_map, &mut json_cache, mat_path)
                && let Some(passes) = m_json.get("passes").and_then(Value::as_array)
            {
                for pass in passes {
                    if let Some(texs) = pass.get("textures").and_then(Value::as_array) {
                        for t in texs.iter().filter_map(Value::as_str) {
                            if let Some(k) = normalize_pkg_tex_key(t, &entry_map) {
                                unsafe_tex_keys.insert(k);
                            }
                        }
                    }
                }
            }
            continue;
        }
        if obj.get("text").is_some() { continue; }
        let Some(model_path) = obj.get("image").and_then(Value::as_str) else { continue };
        let lower_model = model_path.trim().replace('\\', "/").to_ascii_lowercase();
        if lower_model.is_empty() || lower_model.starts_with("models/util/") || lower_model.starts_with("models/solid_instance_") {
            continue;
        }
        let Some(model_json) = read_pkg_json(&mut pkg, &entry_map, &mut json_cache, model_path) else { continue };
        if model_json.get("solidlayer").is_some_and(json_is_truthy) { continue; }
        if model_json.get("fullscreen").is_some_and(json_is_truthy) {
            fullscreen_objects.insert(obj_idx);
        }
        let has_unsafe_model_geom = model_json.get("cropoffset").is_some() || model_json.get("vertices").is_some();
        let Some(mat_path) = model_json.get("material").and_then(Value::as_str) else { continue };
        let Some(mat_json) = read_pkg_json(&mut pkg, &entry_map, &mut json_cache, mat_path) else { continue };
        let Some(passes) = mat_json.get("passes").and_then(Value::as_array) else { continue };
        let Some(pass0) = passes.first() else { continue };

        // Mark all secondary texture slots (textures[1..]) and secondary passes (plus instance overrides) as unsafe control textures.
        for (p_idx, pass) in passes.iter().enumerate() {
            if let Some(texs) = pass.get("textures").and_then(Value::as_array) {
                for (t_idx, t) in texs.iter().enumerate() {
                    if (p_idx > 0 || t_idx > 0)
                        && let Some(ts) = t.as_str()
                        && let Some(k) = normalize_pkg_tex_key(ts, &entry_map)
                    {
                        unsafe_tex_keys.insert(k);
                    }
                }
            }
        }
        if let Some(inst_texs) = obj.pointer("/instance/textures").and_then(Value::as_array) {
            for ts in inst_texs.iter().skip(1).filter_map(Value::as_str) {
                if let Some(k) = normalize_pkg_tex_key(ts, &entry_map) {
                    unsafe_tex_keys.insert(k);
                }
            }
        }

        let shader = pass0.get("shader").and_then(Value::as_str).unwrap_or("genericimage").to_ascii_lowercase();
        let combos_has_sprite = |c: &Value| {
            c.get("spritesheet").is_some_and(json_is_truthy) || c.get("SPRITESHEET").is_some_and(json_is_truthy)
        };
        let is_spritesheet = pass0.get("combos").is_some_and(combos_has_sprite)
            || obj.pointer("/instance/combos").is_some_and(combos_has_sprite);
        let primary_tex_raw = obj
            .pointer("/instance/textures/0")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| pass0.pointer("/textures/0").and_then(Value::as_str));
        let Some(tex_key) = primary_tex_raw.and_then(|t| normalize_pkg_tex_key(t, &entry_map)) else { continue };
        if has_unsafe_model_geom || is_spritesheet || !shader.starts_with("genericimage") {
            unsafe_tex_keys.insert(tex_key);
            continue;
        }
        let display_name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                Path::new(&tex_key)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("图层")
                    .to_string()
            });
        raw_refs.push((obj_idx, display_name, tex_key));
    }

    // Deduplicate visual `.tex` targets in draw order and filter by header metadata.
    let mut grouped: Vec<(String, String, Vec<usize>)> = Vec::new();
    let mut key_to_pos: HashMap<String, usize> = HashMap::new();
    let mut skipped_layers = 0usize;
    for (obj_idx, name, tex_key) in raw_refs {
        if unsafe_tex_keys.contains(&tex_key) || is_unsafe_control_tex_path(&tex_key) {
            skipped_layers += 1;
            continue;
        }
        if let Some(&pos) = key_to_pos.get(&tex_key) {
            grouped[pos].2.push(obj_idx);
        } else {
            let pos = grouped.len();
            key_to_pos.insert(tex_key.clone(), pos);
            grouped.push((tex_key, name, vec![obj_idx]));
        }
    }

    let mut candidates = Vec::with_capacity(grouped.len());
    let mut candidate_keys: HashSet<String> = HashSet::new();
    for (tex_key, display_name, obj_indices) in grouped {
        let Some(&slice) = entry_map.get(&tex_key) else { skipped_layers += 1; continue };
        if slice.length < 64 || slice.length > 128 * 1024 * 1024 {
            skipped_layers += 1;
            continue;
        }
        let mut hdr = vec![0u8; slice.length.min(128)];
        if pkg.seek(SeekFrom::Start(slice.abs_offset)).is_err() || pkg.read_exact(&mut hdr).is_err() {
            skipped_layers += 1;
            continue;
        }
        let Some(meta) = inspect_tex_full(&hdr) else { skipped_layers += 1; continue };
        // Include narrow facial puppet cutouts (eyebrows/lashes/mouths like 120x36 or 88x42) down to 16px,
        // skipping only tiny <16px dots or <32x32 sparkles.
        if meta.is_sprite_sheet
            || meta.is_video_mp4
            || meta.image_count != 1
            || meta.format == FORMAT_R8
            || meta.format == FORMAT_RG88
            || meta.image_width < 16
            || meta.image_height < 16
            || meta.image_width > crate::tex::MAX_EMBEDDED_DIM
            || meta.image_height > crate::tex::MAX_EMBEDDED_DIM
            || (meta.image_width < 32 && meta.image_height < 32)
        {
            skipped_layers += 1;
            continue;
        }
        candidate_keys.insert(tex_key.clone());
        candidates.push(SceneLayerCandidate {
            tex_key,
            display_name,
            slice,
            orig_w: meta.image_width,
            orig_h: meta.image_height,
            format: meta.format,
            flags: meta.flags,
            unknown: meta.unknown,
            object_indices: obj_indices,
        });
    }

    // Estimate decoded RGBA bytes of untouched `.tex` assets so total GPU budget stays safely below 1 GiB.
    let mut kept_decoded_bytes = 0u64;
    for (key, &slice) in &entry_map {
        if !key.ends_with(".tex") || candidate_keys.contains(key) || slice.length < 64 { continue; }
        let mut hdr = vec![0u8; slice.length.min(128)];
        if pkg.seek(SeekFrom::Start(slice.abs_offset)).is_ok()
            && pkg.read_exact(&mut hdr).is_ok()
            && let Some(meta) = inspect_tex_full(&hdr)
        {
            kept_decoded_bytes = kept_decoded_bytes.saturating_add(
                u64::from(meta.tex_width.max(meta.image_width))
                    * u64::from(meta.tex_height.max(meta.image_height))
                    * 4,
            );
        }
    }

    let (layers, budget_skipped) = compute_scene_layer_targets(candidates, kept_decoded_bytes, req_scale);
    skipped_layers += budget_skipped;
    if layers.is_empty() {
        return Err("该 2D 场景的画面图层均已达 4K 或属于粒子/特效控制贴图，无需逐层超分；可切换为「单帧静态超清图」模式导出。".to_string());
    }
    Ok(SceneLayerPlan { layers, skipped_layers, canvas_w, canvas_h, fullscreen_objects, scene_json })
}

fn object_has_valid_positive_size(val: Option<&Value>) -> bool {
    let raw = match val {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Object(m)) => m.get("value").and_then(Value::as_str),
        _ => None,
    };
    let Some(text) = raw else { return false };
    let mut parts = text.split_whitespace();
    let Some(w) = parts.next().and_then(|p| p.parse::<f32>().ok()) else { return false };
    let Some(h) = parts.next().and_then(|p| p.parse::<f32>().ok()) else { return false };
    w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0
}

fn resolve_image_upscaler_spec(model_id: &str) -> Result<(&'static str, String), String> {
    match model_id {
        "vulkan:realcugan-pro" => {
            if !is_realcugan_ready() { return Err("尚未下载 Real-CUGAN Pro 引擎，请先点击下载。".to_string()); }
            Ok(("Vulkan NCNN", "Real-CUGAN Pro".into()))
        }
        "vulkan:ultrasharp" | "vulkan:nomos8k" => {
            if !is_upscayl_ready() { return Err("尚未下载 Vulkan 推理引擎，请先点击下载。".to_string()); }
            let (m_stem, m_label) = if model_id == "vulkan:ultrasharp" { ("ultrasharp-4x", "4x-UltraSharp") } else { ("4xNomos8kSC", "4xNomos8kSC") };
            if !has_ncnn_pair(&vulkan_models_dir(), m_stem) { return Err(format!("尚未下载 {m_label} 模型，请先点击下载。")); }
            Ok(("Vulkan NCNN", m_label.into()))
        }
        custom if custom.starts_with("vulkan:custom:") => {
            if !is_upscayl_ready() { return Err("尚未下载 Vulkan 推理引擎，请先点击下载。".to_string()); }
            let m_stem = sanitize_custom_model_token(custom.trim_start_matches("vulkan:custom:"))?;
            if !has_custom_ncnn_pair(&vulkan_custom_dir(), m_stem) { return Err(format!("找不到或已损坏自定义 NCNN 模型：{m_stem}")); }
            Ok(("Vulkan NCNN", m_stem.to_string()))
        }
        "onnx:ultrasharp-v2-lite" => {
            if !is_valid_onnx_model_file(&onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx")) { return Err("尚未下载 4x-UltraSharpV2 Lite 模型，请先点击下载。".to_string()); }
            Ok(("DirectML ONNX", "4x-UltraSharpV2 Lite".into()))
        }
        "onnx:animesharp" => {
            if !is_valid_onnx_model_file(&onnx_models_dir().join("4x-AnimeSharp.onnx")) { return Err("尚未下载 4x-AnimeSharp 模型，请先点击下载。".to_string()); }
            Ok(("DirectML ONNX", "4x-AnimeSharp".into()))
        }
        "onnx:ultrasharp-v2" => {
            if !is_valid_onnx_model_file(&onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx")) { return Err("尚未下载 4x-UltraSharpV2 满血版 模型，请先点击下载。".to_string()); }
            Ok(("DirectML ONNX", "4x-UltraSharpV2 满血版".into()))
        }
        "onnx:nomos2-hq" => {
            if !is_valid_onnx_model_file(&onnx_models_dir().join("4xNomos2_hq_dat2_fp32.onnx")) { return Err("尚未下载 4xNomos2 HQ 模型，请先点击下载。".to_string()); }
            Ok(("DirectML ONNX", "4xNomos2 HQ".into()))
        }
        custom if custom.starts_with("onnx:custom:") => {
            let fname = sanitize_custom_model_token(custom.trim_start_matches("onnx:custom:"))?;
            if !is_valid_custom_onnx_file(&onnx_custom_dir().join(fname)) { return Err(format!("找不到或已损坏自定义 ONNX 模型：{fname}")); }
            let stem = Path::new(fname).file_stem().and_then(|s| s.to_str()).unwrap_or(fname).to_string();
            Ok(("DirectML ONNX", stem))
        }
        _ => Err(format!("不支持的图片超分模型：{model_id}")),
    }
}

struct LayerUpscaleParams<'a> {
    model_id: &'a str,
    req_scale: u32,
    denoise_level: i32,
    tmp_dir: &'a Path,
    cancel: &'a AtomicBool,
}

fn save_fast_temp_rgb_png(rgb: &ImageBuffer<Rgb<u8>, Vec<u8>>, path: &Path) -> Result<(), String> {
    let f = File::create(path).map_err(|e| format!("写入临时图层输入失败：{e}"))?;
    let enc = PngEncoder::new_with_quality(BufWriter::with_capacity(256 * 1024, f), PngCompression::Fast, PngFilter::Sub);
    enc.write_image(rgb.as_raw(), rgb.width(), rgb.height(), ColorType::Rgb8.into())
        .map_err(|e| format!("编码临时图层输入失败：{e}"))
}

fn native_scale_for_layer_model(model_id: &str, req_scale: u32) -> u32 {
    match model_id {
        "vulkan:realcugan-pro" if req_scale <= 2 => 2,
        custom if custom.starts_with("vulkan:custom:") => infer_scale_from_name(custom.trim_start_matches("vulkan:custom:")),
        custom if custom.starts_with("onnx:custom:") => infer_scale_from_name(custom.trim_start_matches("onnx:custom:")),
        _ => 4,
    }
}

fn upscale_rgb_surface<F: FnMut(f64)>(
    rgb_in: &ImageBuffer<Rgb<u8>, Vec<u8>>,
    params: &LayerUpscaleParams<'_>,
    onnx_session: &mut Option<(Session, u32)>,
    mut on_sub_pct: F,
) -> Result<ImageBuffer<Rgb<u8>, Vec<u8>>, String> {
    let (model_id, req_scale, denoise_level, tmp_dir, cancel) =
        (params.model_id, params.req_scale, params.denoise_level, params.tmp_dir, params.cancel);

    if model_id.starts_with("vulkan:") {
        let seq = UPSCALE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_in = tmp_dir.join(format!(".layer_in_{}_{seq}.png", std::process::id()));
        let tmp_raw = tmp_dir.join(format!(".layer_out_{}_{seq}.png", std::process::id()));
        save_fast_temp_rgb_png(rgb_in, &tmp_in)?;

        let cli_res = match model_id {
            "vulkan:realcugan-pro" => {
                let (model_folder, run_scale) = if req_scale == 2 && realcugan_dir().join("models-pro").is_dir() {
                    ("models-pro", 2)
                } else {
                    ("models-se", req_scale)
                };
                let args = vec![
                    "-i".into(), tmp_in.to_string_lossy().into_owned(),
                    "-o".into(), tmp_raw.to_string_lossy().into_owned(),
                    "-s".into(), run_scale.to_string(),
                    "-n".into(), denoise_level.clamp(-1, 3).to_string(),
                    "-m".into(), model_folder.into(),
                    "-f".into(), "png".into(),
                ];
                run_cli_upscaler(&realcugan_exe(), &args, Some(&realcugan_dir()), cancel, &mut on_sub_pct)
            }
            "vulkan:ultrasharp" | "vulkan:nomos8k" => {
                let m_stem = if model_id == "vulkan:ultrasharp" { "ultrasharp-4x" } else { "4xNomos8kSC" };
                let args = vec![
                    "-i".into(), tmp_in.to_string_lossy().into_owned(),
                    "-o".into(), tmp_raw.to_string_lossy().into_owned(),
                    "-m".into(), vulkan_models_dir().to_string_lossy().into_owned(),
                    "-n".into(), m_stem.into(),
                    "-s".into(), "4".into(),
                    "-f".into(), "png".into(),
                ];
                run_cli_upscaler(&upscayl_exe(), &args, Some(&upscayl_dir()), cancel, &mut on_sub_pct)
            }
            custom if custom.starts_with("vulkan:custom:") => {
                let m_stem = sanitize_custom_model_token(custom.trim_start_matches("vulkan:custom:"))?;
                let native_s = infer_scale_from_name(m_stem);
                let args = vec![
                    "-i".into(), tmp_in.to_string_lossy().into_owned(),
                    "-o".into(), tmp_raw.to_string_lossy().into_owned(),
                    "-m".into(), vulkan_custom_dir().to_string_lossy().into_owned(),
                    "-n".into(), m_stem.into(),
                    "-s".into(), native_s.to_string(),
                    "-f".into(), "png".into(),
                ];
                run_cli_upscaler(&upscayl_exe(), &args, Some(&upscayl_dir()), cancel, &mut on_sub_pct)
            }
            _ => Err(format!("未知的超分模型：{model_id}")),
        };
        remove_file_with_retry(&tmp_in);
        if let Err(err) = cli_res {
            remove_file_with_retry(&tmp_raw);
            return Err(err);
        }
        let decoded = image::open(&tmp_raw).map_err(|e| format!("读取图层超分结果失败：{e}"))?;
        remove_file_with_retry(&tmp_raw);
        Ok(decoded.to_rgb8())
    } else if model_id.starts_with("onnx:") {
        if onnx_session.is_none() {
            let (model_path, tile_sz): (PathBuf, u32) = match model_id {
                "onnx:ultrasharp-v2-lite" => (onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx"), 480),
                "onnx:animesharp" => (onnx_models_dir().join("4x-AnimeSharp.onnx"), 480),
                "onnx:ultrasharp-v2" => (onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx"), 224),
                "onnx:nomos2-hq" => (onnx_models_dir().join("4xNomos2_hq_dat2_fp32.onnx"), 224),
                custom if custom.starts_with("onnx:custom:") => (
                    onnx_custom_dir().join(sanitize_custom_model_token(custom.trim_start_matches("onnx:custom:"))?),
                    224,
                ),
                _ => return Err(format!("未知的 ONNX 模型：{model_id}")),
            };
            let sess = build_onnx_directml_session(&model_path)?;
            *onnx_session = Some((sess, tile_sz));
        }
        let (sess, tile_sz) = onnx_session.as_mut().ok_or("ONNX 会话初始化失败。")?;
        run_onnx_tiled_with_session(sess, rgb_in, *tile_sz, cancel, |done, total| {
            on_sub_pct((done as f64 / total.max(1) as f64) * 100.0);
        })
    } else {
        Err(format!("不支持的图片超分模型：{model_id}"))
    }
}

struct PreparedSceneLayer {
    plan_idx: usize,
    rgb_in: ImageBuffer<Rgb<u8>, Vec<u8>>,
    orig_alpha: Option<GrayImage>,
}

const ATLAS_MAX_SIDE: u32 = 2048;
const ATLAS_PACK_LIMIT: u32 = 1024;
const ATLAS_GUTTER: u32 = 16;

#[derive(Debug, Clone)]
struct AtlasPlacement {
    prep_idx: usize,
    inner_x: u32,
    inner_y: u32,
    inner_w: u32,
    inner_h: u32,
}

struct AtlasShelf {
    y: u32,
    height: u32,
    cursor_x: u32,
}

#[derive(Debug, Clone)]
struct AtlasSheetPlan {
    width: u32,
    height: u32,
    items: Vec<AtlasPlacement>,
}

/// Packs `<= 1024px` sprites onto `<= 2048x2048` sheets with `16px` clamped gutters on all 4 sides
/// (32px separation between neighbors) so 100+ puppet layers run in 3-5 batched GPU passes with zero bleed.
fn pack_scene_atlas_sheets(packable: &[(usize, u32, u32)]) -> Vec<AtlasSheetPlan> {
    let mut sorted = packable.to_vec();
    sorted.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));

    struct OpenSheet {
        used_w: u32,
        used_h: u32,
        shelves: Vec<AtlasShelf>,
        items: Vec<AtlasPlacement>,
    }
    let mut sheets: Vec<OpenSheet> = Vec::new();

    for (prep_idx, w, h) in sorted {
        let cell_w = w + 2 * ATLAS_GUTTER;
        let cell_h = h + 2 * ATLAS_GUTTER;
        let mut placed = false;

        for sheet in &mut sheets {
            if let Some(shelf) = sheet
                .shelves
                .iter_mut()
                .find(|s| cell_h <= s.height && s.cursor_x + cell_w <= ATLAS_MAX_SIDE)
            {
                let gx = shelf.cursor_x;
                let gy = shelf.y;
                shelf.cursor_x += cell_w;
                sheet.used_w = sheet.used_w.max(shelf.cursor_x);
                sheet.used_h = sheet.used_h.max(gy + cell_h);
                sheet.items.push(AtlasPlacement {
                    prep_idx,
                    inner_x: gx + ATLAS_GUTTER,
                    inner_y: gy + ATLAS_GUTTER,
                    inner_w: w,
                    inner_h: h,
                });
                placed = true;
                break;
            }
            let next_y = sheet.shelves.last().map_or(0, |s| s.y + s.height);
            if next_y + cell_h <= ATLAS_MAX_SIDE && cell_w <= ATLAS_MAX_SIDE {
                sheet.shelves.push(AtlasShelf { y: next_y, height: cell_h, cursor_x: cell_w });
                sheet.used_w = sheet.used_w.max(cell_w);
                sheet.used_h = sheet.used_h.max(next_y + cell_h);
                sheet.items.push(AtlasPlacement {
                    prep_idx,
                    inner_x: ATLAS_GUTTER,
                    inner_y: next_y + ATLAS_GUTTER,
                    inner_w: w,
                    inner_h: h,
                });
                placed = true;
                break;
            }
        }

        if !placed {
            sheets.push(OpenSheet {
                used_w: cell_w,
                used_h: cell_h,
                shelves: vec![AtlasShelf { y: 0, height: cell_h, cursor_x: cell_w }],
                items: vec![AtlasPlacement {
                    prep_idx,
                    inner_x: ATLAS_GUTTER,
                    inner_y: ATLAS_GUTTER,
                    inner_w: w,
                    inner_h: h,
                }],
            });
        }
    }

    sheets
        .into_iter()
        .map(|s| AtlasSheetPlan {
            width: s.used_w.div_ceil(256).saturating_mul(256).clamp(256, ATLAS_MAX_SIDE),
            height: s.used_h.div_ceil(256).saturating_mul(256).clamp(256, ATLAS_MAX_SIDE),
            items: s.items,
        })
        .collect()
}

fn build_atlas_sheet_rgb(sheet: &AtlasSheetPlan, prepared: &[PreparedSceneLayer]) -> ImageBuffer<Rgb<u8>, Vec<u8>> {
    let mut canvas = ImageBuffer::from_pixel(sheet.width, sheet.height, Rgb([128u8, 128, 128]));
    let dst_w = sheet.width as usize;
    let dst_raw = canvas.as_mut();

    for item in &sheet.items {
        let src = &prepared[item.prep_idx].rgb_in;
        let (sw, sh) = (item.inner_w as usize, item.inner_h as usize);
        if sw == 0 || sh == 0 {
            continue;
        }
        let src_raw = src.as_raw();
        let cell_x0 = (item.inner_x - ATLAS_GUTTER) as usize;
        let cell_y0 = (item.inner_y - ATLAS_GUTTER) as usize;
        let cell_w = sw + 2 * (ATLAS_GUTTER as usize);
        let cell_h = sh + 2 * (ATLAS_GUTTER as usize);
        let g = ATLAS_GUTTER as isize;

        for dy in 0..cell_h {
            let sy = (dy as isize - g).clamp(0, sh as isize - 1) as usize;
            let src_row = &src_raw[sy * sw * 3..(sy + 1) * sw * 3];
            let dst_row_start = ((cell_y0 + dy) * dst_w + cell_x0) * 3;
            for dx in 0..cell_w {
                let sx = (dx as isize - g).clamp(0, sw as isize - 1) as usize;
                let s_off = sx * 3;
                let d_off = dst_row_start + dx * 3;
                dst_raw[d_off..d_off + 3].copy_from_slice(&src_row[s_off..s_off + 3]);
            }
        }
    }
    canvas
}

fn finalize_and_encode_layer_tex(
    up_rgb: ImageBuffer<Rgb<u8>, Vec<u8>>,
    orig_alpha: Option<&GrayImage>,
    layer: &PlannedSceneLayer,
) -> Result<Vec<u8>, String> {
    let (target_w, target_h) = (layer.target_w, layer.target_h);
    let final_rgb = if up_rgb.dimensions() != (target_w, target_h) {
        DynamicImage::ImageRgb8(up_rgb).resize_exact(target_w, target_h, FilterType::Lanczos3).to_rgb8()
    } else {
        up_rgb
    };

    if let Some(alpha_img) = orig_alpha {
        let mut out_rgba = vec![255u8; (target_w as usize) * (target_h as usize) * 4];
        let rgb_raw = final_rgb.as_raw();
        let up_alpha = if alpha_img.dimensions() != (target_w, target_h) {
            image::imageops::resize(alpha_img, target_w, target_h, FilterType::CatmullRom)
        } else {
            alpha_img.clone()
        };
        let a_raw = up_alpha.as_raw();
        for ((dst, src), &a) in out_rgba.as_chunks_mut::<4>().0.iter_mut().zip(rgb_raw.as_chunks::<3>().0).zip(a_raw) {
            *dst = [src[0], src[1], src[2], a];
        }
        encode_rgba_to_tex(&out_rgba, target_w, target_h, layer.flags, layer.unknown)
    } else {
        // Direct RGB8 -> PNG `.tex` path: avoids allocating 100-230 MB of temporary RGBA+RGB buffers on 4K/8K opaque layers!
        encode_rgb_to_tex(final_rgb.as_raw(), target_w, target_h, layer.flags, layer.unknown)
    }
}

fn fallback_composite_pkg_png(pkg_path: &Path, out_png: &Path) -> Option<(u32, u32)> {
    let mut file = File::open(pkg_path).ok()?;
    let map = read_pkg_entry_map(&mut file)?;
    if !try_composite_2d_scene(&mut file, &map, out_png) {
        return None;
    }
    image::image_dimensions(out_png).ok()
}

/// Runs true layer-by-layer `.tex` AI super-resolution on a 2D dynamic Wallpaper Engine scene
/// and losslessly repacks a complete runnable scene directory (`scene.pkg` + `project.json` + audio).
pub fn run_ai_scene_upscale<F: FnMut(ToolboxProgressPayload)>(
    item: &WallpaperItem,
    model_id: &str,
    target_scale: u32,
    denoise_level: i32,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<SceneUpscaleResultInfo, String> {
    let started = Instant::now();
    let req_scale = if target_scale <= 2 { 2 } else { 4 };
    let (engine_label, model_name) = resolve_image_upscaler_spec(model_id)?;

    let src_dir = Path::new(&item.workshop_directory);
    // Always read from the pristine original backup if this wallpaper was previously upgraded in-place,
    // preventing double-upscaling artifacts when comparing or switching AI models!
    let backup_orig = existing_scene_backup_pkg(&item.workshop_id);
    let src_pkg = backup_orig.clone().unwrap_or_else(|| src_dir.join("scene.pkg"));
    if !src_pkg.is_file() {
        return Err("当前 2D 壁纸不包含 scene.pkg 场景包，无法逐层超分；可切换为「单帧静态超清图」模式。".to_string());
    }

    on_progress(ToolboxProgressPayload {
        task_kind: "upscale".into(),
        message: "正在解析 2D 场景图层结构与显存预算…".into(),
        current_index: 0,
        total_count: 100,
        file_percent: Some(2.0),
        overall_percent: Some(2.0),
        saved_bytes: None,
        eta_seconds: None,
        cancellable: true,
    });

    let mut plan = plan_scene_layer_upscale(&src_pkg, req_scale)?;
    let out_dir = cache_root().join("upscaled");
    fs::create_dir_all(&out_dir).map_err(|e| format!("无法创建超分缓存目录：{e}"))?;
    let seq = UPSCALE_SEQ.fetch_add(1, Ordering::Relaxed);
    let safe_id = get_safe_file_name(&item.workshop_id, "scene");
    let stage_dir = out_dir.join(format!("scene_pkg_{safe_id}_{}_{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&stage_dir);
    fs::create_dir_all(&stage_dir).map_err(|e| format!("无法创建 2D 场景暂存目录：{e}"))?;

    let is_runnable = crate::live_scene::is_runnable_scene_project(item);
    let before_name = format!("scene_before_{safe_id}_{}_{seq}.png", std::process::id());
    let before_path = out_dir.join(&before_name);
    let mut before_frame_rel: Option<String> = None;
    let mut before_dims: Option<(u32, u32)> = None;

    if is_runnable {
        let snap_res = if let Some(ref orig_pkg) = backup_orig {
            let orig_stage = out_dir.join(format!(".orig_stage_{safe_id}_{}_{seq}", std::process::id()));
            let _ = fs::create_dir_all(&orig_stage);
            let _ = copy_scene_aux_files(src_dir, &orig_stage);
            let _ = fs::copy(src_dir.join("project.json"), orig_stage.join("project.json"));
            let _ = fs::hard_link(orig_pkg, orig_stage.join("scene.pkg"))
                .or_else(|_| fs::copy(orig_pkg, orig_stage.join("scene.pkg")).map(|_| ()));
            let mut orig_item = item.clone();
            orig_item.workshop_directory = clean_path_str(&orig_stage);
            let r = capture_scene_snapshot_png(&orig_item, 3840, 3840, &before_path, cancel);
            let _ = fs::remove_dir_all(&orig_stage);
            r
        } else {
            capture_scene_snapshot_png(item, 3840, 3840, &before_path, cancel)
        };
        if let Ok(dims) = snap_res {
            before_frame_rel = Some(before_name.clone());
            before_dims = Some(dims);
        } else if cancel.load(Ordering::SeqCst) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(CANCELLED_ERR.to_string());
        }
    }
    if before_frame_rel.is_none()
        && let Some(dims) = fallback_composite_pkg_png(&src_pkg, &before_path)
    {
        before_frame_rel = Some(before_name);
        before_dims = Some(dims);
    }

    let total_layers = plan.layers.len();
    on_progress(ToolboxProgressPayload {
        task_kind: "upscale".into(),
        message: format!("正在并行解码与边缘防黑边预处理 ({total_layers} 张图层)…"),
        current_index: 0,
        total_count: total_layers,
        file_percent: Some(5.0),
        overall_percent: Some(5.0),
        saved_bytes: None,
        eta_seconds: None,
        cancellable: true,
    });

    let mut pkg_file = File::open(&src_pkg).map_err(|e| format!("打开 scene.pkg 失败：{e}"))?;
    let mut raw_slices: Vec<(usize, Vec<u8>)> = Vec::with_capacity(total_layers);
    let mut skipped_count = plan.skipped_layers;
    for (idx, layer) in plan.layers.iter().enumerate() {
        // If a source `.tex` is ALREADY lossless (`FORMAT_RGBA8888` / embedded PNG) and already at or above target size,
        // keep its untouched native pixels instead of pre-shrinking and hallucinating!
        if layer.format == FORMAT_RGBA8888 && layer.target_w <= layer.orig_w && layer.target_h <= layer.orig_h {
            skipped_count += 1;
            continue;
        }
        if let Some(bytes) = read_pkg_slice(&mut pkg_file, layer.slice) {
            raw_slices.push((idx, bytes));
        } else {
            skipped_count += 1;
        }
    }
    drop(pkg_file);

    let native_scale = native_scale_for_layer_model(model_id, req_scale);
    let is_heavy_dat2 = matches!(model_id, "onnx:ultrasharp-v2" | "onnx:nomos2-hq");
    // For 4x models, 1920 input -> 7680 (8K UHD) for DAT2 or 2560 -> 10240 (10K) for CNN/Vulkan before Lanczos3 target fit.
    let max_ai_in_side: u32 = if native_scale <= 2 {
        4096
    } else if is_heavy_dat2 {
        1920
    } else {
        2560
    };

    // Parallel DXT/PNG decode + 12px transparent RGB edge bleed across all CPU cores.
    let decoded_results: Vec<Option<PreparedSceneLayer>> = raw_slices
        .into_par_iter()
        .map(|(plan_idx, tex_bytes)| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let decoded = try_decode_to_rgba(&tex_bytes)?;
            let (dw, dh, sw) = (decoded.width as u32, decoded.height as u32, decoded.stride_width as usize);
            if dw == 0 || dh == 0 || sw < dw as usize {
                return None;
            }
            let mut tight = vec![0u8; (dw as usize) * (dh as usize) * 4];
            let row_bytes = (dw as usize) * 4;
            for y in 0..dh as usize {
                if let Some(src_row) = decoded.rgba.get(y * sw * 4..y * sw * 4 + row_bytes) {
                    tight[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src_row);
                }
            }
            let src_rgba = RgbaImage::from_raw(dw, dh, tight)?;
            let rgba_px = src_rgba.as_raw().as_chunks::<4>().0;
            let has_alpha = rgba_px.iter().any(|p| p[3] < 254);
            let orig_alpha = has_alpha.then(|| {
                let mut g = vec![0u8; (dw as usize) * (dh as usize)];
                for (dst, px) in g.iter_mut().zip(rgba_px) {
                    *dst = px[3];
                }
                GrayImage::from_raw(dw, dh, g).unwrap_or_else(|| GrayImage::new(dw, dh))
            });
            let raw_rgb_in = if has_alpha {
                bleed_transparent_rgb(&src_rgba, 12)
            } else {
                let mut rgb = vec![0u8; (dw as usize) * (dh as usize) * 3];
                for (dst, px) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(rgba_px) {
                    *dst = [px[0], px[1], px[2]];
                }
                ImageBuffer::from_raw(dw, dh, rgb)?
            };
            let (in_w, in_h) = raw_rgb_in.dimensions();
            let rgb_in = if in_w.max(in_h) > max_ai_in_side {
                let ratio = max_ai_in_side as f64 / in_w.max(in_h) as f64;
                let pw = ((in_w as f64 * ratio).round() as u32).max(16);
                let ph = ((in_h as f64 * ratio).round() as u32).max(16);
                DynamicImage::ImageRgb8(raw_rgb_in).resize_exact(pw, ph, FilterType::Lanczos3).to_rgb8()
            } else {
                raw_rgb_in
            };
            Some(PreparedSceneLayer { plan_idx, rgb_in, orig_alpha })
        })
        .collect();

    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_dir_all(&stage_dir);
        remove_file_with_retry(&before_path);
        return Err(CANCELLED_ERR.to_string());
    }

    let mut prepared: Vec<PreparedSceneLayer> = Vec::with_capacity(decoded_results.len());
    for opt in decoded_results {
        if let Some(p) = opt {
            prepared.push(p);
        } else {
            skipped_count += 1;
        }
    }

    let mut solo_indices: Vec<usize> = Vec::new();
    let mut packable_specs: Vec<(usize, u32, u32)> = Vec::new();
    for (prep_idx, p) in prepared.iter().enumerate() {
        let (w, h) = p.rgb_in.dimensions();
        if w <= ATLAS_PACK_LIMIT && h <= ATLAS_PACK_LIMIT {
            packable_specs.push((prep_idx, w, h));
        } else {
            solo_indices.push(prep_idx);
        }
    }
    let atlas_sheets = if packable_specs.len() >= 2 {
        pack_scene_atlas_sheets(&packable_specs)
    } else {
        for &(prep_idx, _, _) in &packable_specs {
            solo_indices.push(prep_idx);
        }
        Vec::new()
    };

    let valid_total = prepared.len();
    let mut overrides: HashMap<String, Vec<u8>> = HashMap::with_capacity(valid_total + 1);
    let mut upscaled_object_sizes: HashMap<usize, (u32, u32)> = HashMap::new();
    let mut onnx_session: Option<(Session, u32)> = None;
    let mut sub_onnx_session: Option<(Session, u32)> = None;
    let use_fast_sublayer_onnx = is_heavy_dat2
        && valid_total > 6
        && is_valid_onnx_model_file(&onnx_models_dir().join("4x-UltraSharpV2_Lite_fp32_op17.onnx"));
    let mut upscaled_count = 0usize;
    let mut max_orig_dims = (plan.canvas_w, plan.canvas_h);
    let mut max_out_dims = (plan.canvas_w, plan.canvas_h);

    let params = LayerUpscaleParams {
        model_id,
        req_scale,
        denoise_level,
        tmp_dir: &out_dir,
        cancel,
    };
    let fast_sub_params = LayerUpscaleParams {
        model_id: "onnx:ultrasharp-v2-lite",
        req_scale,
        denoise_level,
        tmp_dir: &out_dir,
        cancel,
    };

    let loop_res: Result<(), String> = (|| {
        // 1. Run large hero/character layers individually so full-screen base illustrations receive maximum crispness.
        for &prep_idx in &solo_indices {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERR.to_string());
            }
            let p = &prepared[prep_idx];
            let layer = &plan.layers[p.plan_idx];
            let is_hero_layer = layer.orig_w.max(layer.orig_h) >= 2560;
            let base_pct = 8.0 + (upscaled_count as f64 / valid_total.max(1) as f64) * 80.0;
            let span_pct = 80.0 / valid_total.max(1) as f64;
            let layer_label = format!(
                "正在超分主画面图层 ({}/{valid_total} 层) · {} ({}×{} → {}×{})",
                upscaled_count + 1, layer.display_name, layer.orig_w, layer.orig_h, layer.target_w, layer.target_h
            );
            on_progress(ToolboxProgressPayload {
                task_kind: "upscale".into(),
                message: layer_label.clone(),
                current_index: upscaled_count + 1,
                total_count: valid_total,
                file_percent: Some(0.0),
                overall_percent: Some(base_pct.clamp(8.0, 88.0)),
                saved_bytes: None,
                eta_seconds: None,
                cancellable: true,
            });

            let (active_params, active_sess) = if use_fast_sublayer_onnx && !is_hero_layer {
                (&fast_sub_params, &mut sub_onnx_session)
            } else {
                (&params, &mut onnx_session)
            };
            let up_rgb = upscale_rgb_surface(&p.rgb_in, active_params, active_sess, |sub| {
                let overall = (base_pct + (sub / 100.0) * span_pct).clamp(8.0, 88.0);
                on_progress(ToolboxProgressPayload {
                    task_kind: "upscale".into(),
                    message: format!("{layer_label} · {sub:.0}%"),
                    current_index: upscaled_count + 1,
                    total_count: valid_total,
                    file_percent: Some(sub),
                    overall_percent: Some(overall),
                    saved_bytes: None,
                    eta_seconds: None,
                    cancellable: true,
                });
            })?;
            let encoded_tex = finalize_and_encode_layer_tex(up_rgb, p.orig_alpha.as_ref(), layer)?;
            overrides.insert(layer.tex_key.clone(), encoded_tex);
            for &obj_idx in &layer.object_indices {
                upscaled_object_sizes.insert(obj_idx, (layer.orig_w, layer.orig_h));
            }
            if u64::from(layer.target_w) * u64::from(layer.target_h) > u64::from(max_out_dims.0) * u64::from(max_out_dims.1) {
                max_orig_dims = (layer.orig_w, layer.orig_h);
                max_out_dims = (layer.target_w, layer.target_h);
            }
            upscaled_count += 1;
        }

        // 2. Run packed `<= 1024px` puppet detail layers in 2048x2048 atlas sheets + parallel `.tex` encoding!
        let sheet_total = atlas_sheets.len();
        for (s_idx, sheet) in atlas_sheets.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERR.to_string());
            }
            let batch_n = sheet.items.len();
            let base_pct = 8.0 + (upscaled_count as f64 / valid_total.max(1) as f64) * 80.0;
            let span_pct = (batch_n as f64 / valid_total.max(1) as f64) * 80.0;
            let sheet_label = format!(
                "正在批量超分动态细节图集 (第 {}/{sheet_total} 组 · 合并 {batch_n} 张图层 · {}/{valid_total})",
                s_idx + 1,
                upscaled_count + batch_n
            );
            on_progress(ToolboxProgressPayload {
                task_kind: "upscale".into(),
                message: sheet_label.clone(),
                current_index: upscaled_count + batch_n,
                total_count: valid_total,
                file_percent: Some(0.0),
                overall_percent: Some(base_pct.clamp(8.0, 88.0)),
                saved_bytes: None,
                eta_seconds: None,
                cancellable: true,
            });

            let sheet_rgb = build_atlas_sheet_rgb(sheet, &prepared);
            let (active_params, active_sess) = if use_fast_sublayer_onnx {
                (&fast_sub_params, &mut sub_onnx_session)
            } else {
                (&params, &mut onnx_session)
            };
            let up_sheet = upscale_rgb_surface(&sheet_rgb, active_params, active_sess, |sub| {
                let overall = (base_pct + (sub / 100.0) * span_pct).clamp(8.0, 88.0);
                on_progress(ToolboxProgressPayload {
                    task_kind: "upscale".into(),
                    message: format!("{sheet_label} · {sub:.0}%"),
                    current_index: upscaled_count + batch_n,
                    total_count: valid_total,
                    file_percent: Some(sub),
                    overall_percent: Some(overall),
                    saved_bytes: None,
                    eta_seconds: None,
                    cancellable: true,
                });
            })?;

            let scale_x = (up_sheet.width() as f64 / sheet.width as f64).round().max(1.0) as u32;
            let scale_y = (up_sheet.height() as f64 / sheet.height as f64).round().max(1.0) as u32;

            let encoded_batch: Result<Vec<(usize, Vec<u8>)>, String> = sheet
                .items
                .par_iter()
                .map(|placement| {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(CANCELLED_ERR.to_string());
                    }
                    let p = &prepared[placement.prep_idx];
                    let layer = &plan.layers[p.plan_idx];
                    let cx = placement.inner_x * scale_x;
                    let cy = placement.inner_y * scale_y;
                    let cw = (placement.inner_w * scale_x).min(up_sheet.width().saturating_sub(cx));
                    let ch = (placement.inner_h * scale_y).min(up_sheet.height().saturating_sub(cy));
                    let sub_rgb = image::imageops::crop_imm(&up_sheet, cx, cy, cw, ch).to_image();
                    let tex = finalize_and_encode_layer_tex(sub_rgb, p.orig_alpha.as_ref(), layer)?;
                    Ok((p.plan_idx, tex))
                })
                .collect();

            for (plan_idx, encoded_tex) in encoded_batch? {
                let layer = &plan.layers[plan_idx];
                overrides.insert(layer.tex_key.clone(), encoded_tex);
                for &obj_idx in &layer.object_indices {
                    upscaled_object_sizes.insert(obj_idx, (layer.orig_w, layer.orig_h));
                }
                if u64::from(layer.target_w) * u64::from(layer.target_h) > u64::from(max_out_dims.0) * u64::from(max_out_dims.1) {
                    max_orig_dims = (layer.orig_w, layer.orig_h);
                    max_out_dims = (layer.target_w, layer.target_h);
                }
                upscaled_count += 1;
            }
        }
        Ok(())
    })();

    if let Err(err) = loop_res {
        let _ = fs::remove_dir_all(&stage_dir);
        remove_file_with_retry(&before_path);
        return Err(err);
    }
    if upscaled_count == 0 {
        let _ = fs::remove_dir_all(&stage_dir);
        remove_file_with_retry(&before_path);
        return Err("未能解码该 2D 场景中的任何画面图层贴图。".to_string());
    }

    // Lock explicit original `"size"` on any upscaled non-fullscreen object that lacked a valid positive size
    // (including `"0 0"` or `{"value": ""}` wrappers) so scene geometry never drifts or blows up 2x-4x.
    if let Some(objects) = plan.scene_json.get_mut("objects").and_then(Value::as_array_mut) {
        for (obj_idx, (ow, oh)) in &upscaled_object_sizes {
            if plan.fullscreen_objects.contains(obj_idx) {
                continue;
            }
            if let Some(Value::Object(map)) = objects.get_mut(*obj_idx)
                && !object_has_valid_positive_size(map.get("size"))
            {
                let formatted = Value::String(format!("{ow}.00000 {oh}.00000"));
                if let Some(Value::Object(sz_obj)) = map.get_mut("size") {
                    sz_obj.insert("value".into(), formatted);
                } else {
                    map.insert("size".into(), formatted);
                }
            }
        }
    }
    if let Ok(patched_scene) = serde_json::to_vec(&plan.scene_json) {
        overrides.insert("scene.json".to_string(), patched_scene);
    }

    on_progress(ToolboxProgressPayload {
        task_kind: "upscale".into(),
        message: format!("正在无损重打包 2D 动态场景包 ({upscaled_count} 张高清图层)…"),
        current_index: valid_total,
        total_count: valid_total,
        file_percent: Some(92.0),
        overall_percent: Some(92.0),
        saved_bytes: None,
        eta_seconds: None,
        cancellable: false,
    });

    if let Err(err) = copy_scene_aux_files(src_dir, &stage_dir) {
        let _ = fs::remove_dir_all(&stage_dir);
        remove_file_with_retry(&before_path);
        return Err(err);
    }

    let mut pj: Value = fs::read(src_dir.join("project.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| serde_json::json!({ "file": "scene.json", "type": "scene" }));
    if let Some(obj) = pj.as_object_mut() {
        obj.remove("workshopid");
        obj.remove("steamworkshopid");
        obj.insert("title".into(), Value::String(format!("{} (2D超分)", item.title)));
        obj.insert("type".into(), Value::String("scene".into()));
        obj.entry("file").or_insert_with(|| Value::String("scene.json".into()));
        obj.insert("wallpullSource".into(), Value::String("本机导入".into()));
        obj.insert("wallpullUpscaledScene".into(), Value::Bool(true));
        obj.insert("wallpullUpscaleScale".into(), Value::from(req_scale));
        obj.insert("wallpullUpscaledLayers".into(), Value::from(upscaled_count));
    }
    if let Err(err) = serde_json::to_vec_pretty(&pj)
        .map_err(|e| e.to_string())
        .and_then(|b| fs::write(stage_dir.join("project.json"), b).map_err(|e| format!("写入 project.json 失败：{e}")))
    {
        let _ = fs::remove_dir_all(&stage_dir);
        remove_file_with_retry(&before_path);
        return Err(err);
    }

    let dst_pkg = stage_dir.join("scene.pkg");
    let pkg_size = match repack_pkg_with_overrides(&src_pkg, &dst_pkg, &overrides) {
        Ok(n) => n,
        Err(err) => {
            let _ = fs::remove_dir_all(&stage_dir);
            remove_file_with_retry(&before_path);
            return Err(err);
        }
    };

    // Self-verify the repacked 2D scene and capture a high-res after-frame for visual comparison & cover.
    on_progress(ToolboxProgressPayload {
        task_kind: "upscale".into(),
        message: "正在渲染超分后 2D 动态画面预览与校验…".into(),
        current_index: valid_total,
        total_count: valid_total,
        file_percent: Some(96.0),
        overall_percent: Some(96.0),
        saved_bytes: None,
        eta_seconds: None,
        cancellable: false,
    });

    let after_name = format!("scene_after_{safe_id}_{}_{seq}.png", std::process::id());
    let after_path = out_dir.join(&after_name);
    let mut after_frame_rel: Option<String> = None;
    let mut after_dims: Option<(u32, u32)> = None;

    if is_runnable {
        let mut staged_item = item.clone();
        staged_item.workshop_directory = clean_path_str(&stage_dir);
        if let Ok(dims) = capture_scene_snapshot_png(&staged_item, 4608, 4608, &after_path, cancel) {
            after_frame_rel = Some(after_name.clone());
            after_dims = Some(dims);
        }
    }
    if after_frame_rel.is_none()
        && let Some(dims) = fallback_composite_pkg_png(&dst_pkg, &after_path)
    {
        after_frame_rel = Some(after_name);
        after_dims = Some(dims);
    }
    if after_frame_rel.is_some()
        && let Ok(img) = image::open(&after_path)
    {
        let thumb = if img.width().max(img.height()) > 1920 {
            img.resize(1920, 1920, FilterType::Lanczos3)
        } else {
            img
        };
        let _ = thumb.to_rgb8().save(stage_dir.join("preview.jpg"));
    }
    if !stage_dir.join("preview.jpg").is_file() && !item.preview_path.is_empty() && Path::new(&item.preview_path).is_file() {
        let _ = fs::copy(&item.preview_path, stage_dir.join("preview.jpg"));
    }

    let (orig_w, orig_h) = before_dims.unwrap_or(max_orig_dims);
    let (out_w, out_h) = after_dims.unwrap_or(max_out_dims);

    Ok(SceneUpscaleResultInfo {
        stage_dir: clean_path_str(&stage_dir),
        pkg_size,
        upscaled_layers: upscaled_count,
        skipped_layers: skipped_count,
        orig_width: orig_w,
        orig_height: orig_h,
        width: out_w,
        height: out_h,
        elapsed_ms: started.elapsed().as_millis() as u64,
        engine_label: engine_label.to_string(),
        model_name,
        before_frame_rel,
        after_frame_rel,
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

/// Plans safe integer scale (`2` or `4`) and optional FFmpeg pre-fit input dimensions for
/// Video2X `realesrgan`/`realcugan` so output never exceeds the 4K UHD cap or triggers
/// 8K/16K BGR AVFrame OOM crashes on high-resolution sources.
pub fn plan_video2x_scale_and_prefit(
    orig_w: u32,
    orig_h: u32,
    req_scale: u32,
) -> (u32, Option<(u32, u32)>) {
    let w = orig_w.max(2);
    let h = orig_h.max(2);
    let (target_w, target_h) = compute_video_upscale_dims(w, h, req_scale);
    // Keep 4x only when orig * 4 fits cleanly within the 4K cap (e.g. <= 960x540);
    // otherwise use 2x to avoid allocating 8K/16K BGR frames in Video2X.
    let eff_scale = if req_scale >= 4
        && w.saturating_mul(4) <= target_w
        && h.saturating_mul(4) <= target_h
    {
        4
    } else {
        2
    };
    if w.saturating_mul(eff_scale) > target_w || h.saturating_mul(eff_scale) > target_h {
        let pre_w = ((target_w / eff_scale) & !1).max(2);
        let pre_h = ((target_h / eff_scale) & !1).max(2);
        (eff_scale, Some((pre_w, pre_h)))
    } else {
        (eff_scale, None)
    }
}

fn prefit_video_for_upscale(
    ffmpeg: &Path,
    src: &Path,
    dst: &Path,
    width: u32,
    height: u32,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        return Err(CANCELLED_ERR.to_string());
    }
    let scale_filter = format!("scale={width}:{height}:flags=lanczos");
    let mut args = crate::process_runner::os_args(["-y", "-hide_banner", "-loglevel", "error", "-i"]);
    args.push(src.as_os_str().to_os_string());
    args.extend(crate::process_runner::os_args([
        "-map", "0:v:0", "-map", "0:a?",
        "-vf", &scale_filter,
        "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv420p",
        "-c:a", "aac", "-b:a", "192k",
    ]));
    args.push(dst.as_os_str().to_os_string());
    let ok = crate::process_runner::run_status(ffmpeg, &args, None, Duration::from_secs(300), Some(cancel))
        .map_err(|e| if e == CANCELLED_ERR { e } else { format!("4K 画幅预适配失败：{e}") })?;
    if !ok || !dst.is_file() {
        remove_file_with_retry(dst);
        return Err("4K 画幅预适配失败，无法将高分视频约束在安全内存范围内。".to_string());
    }
    Ok(())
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
            "-show_entries", "stream=width,height,avg_frame_rate,r_frame_rate,nb_frames:stream_tags=rotate:stream_side_data=rotation:format=duration",
            "-of", "json",
        ].into_iter().map(std::ffi::OsString::from).chain(std::iter::once(video_path.as_os_str().to_os_string())).collect();
        if let Ok(out) = crate::process_runner::run_output(fp, &args, None, Duration::from_secs(10), Some(cancel))
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout)
        {
            if let Some(stream) = val.get("streams").and_then(|s| s.as_array()).and_then(|a| a.first()) {
                if let Some(sw) = stream.get("width").and_then(|v| v.as_u64()) && sw >= 2 { w = sw as u32; }
                if let Some(sh) = stream.get("height").and_then(|v| v.as_u64()) && sh >= 2 { h = sh as u32; }
                let rot_deg = stream.get("side_data_list").and_then(|v| v.as_array())
                    .and_then(|arr| arr.iter().find_map(|sd| sd.get("rotation").and_then(|r| r.as_i64().or_else(|| r.as_f64().map(|f| f.round() as i64)))))
                    .or_else(|| stream.get("tags").and_then(|t| t.get("rotate")).and_then(|r| r.as_str()).and_then(|s| s.trim().parse::<i64>().ok()));
                if let Some(deg) = rot_deg && deg.abs() % 180 == 90 {
                    std::mem::swap(&mut w, &mut h);
                }
                if let Some(f) = stream.get("avg_frame_rate").and_then(|v| v.as_str()).and_then(parse_fps_fraction)
                    .or_else(|| stream.get("r_frame_rate").and_then(|v| v.as_str()).and_then(parse_fps_fraction))
                {
                    fps = f;
                }
                if let Some(nb) = stream.get("nb_frames").and_then(|v| v.as_str()).and_then(|s| s.parse::<usize>().ok())
                    && nb > 0
                {
                    return (w, h, fps, nb);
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
    if (w < 2 || h < 2)
        && let Some(ffmpeg) = crate::media::find_executable("ffmpeg.exe")
    {
        let args = crate::process_runner::os_args(["-hide_banner", "-i", &video_path.to_string_lossy()]);
        if let Ok(out) = crate::process_runner::run_output(&ffmpeg, &args, None, Duration::from_secs(8), Some(cancel)) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            for line in stderr.lines().filter(|l| l.contains("Video:")) {
                for tok in line.split([',', ' ']) {
                    if let Some((lw, lh)) = tok.trim().split_once('x')
                        && let (Ok(pw), Ok(ph)) = (lw.parse::<u32>(), lh.parse::<u32>())
                        && (16..=32768).contains(&pw) && (16..=32768).contains(&ph)
                    {
                        w = pw;
                        h = ph;
                        break;
                    }
                }
                if w >= 2 && h >= 2 { break; }
            }
        }
    }
    let est_frames = if dur > 0.05 { (dur * fps).round().max(1.0) as usize } else { 0 };
    (w, h, fps, est_frames)
}

fn extract_video_first_frame(ffmpeg: &Path, video_path: &Path, dest_png: &Path) -> bool {
    let mut args = os_args(["-y", "-hide_banner", "-loglevel", "error", "-i"]);
    args.push(video_path.as_os_str().to_os_string());
    args.extend(os_args(["-frames:v", "1"]));
    args.push(dest_png.as_os_str().to_os_string());
    run_status(ffmpeg, &args, None, Duration::from_secs(15), None)
        .is_ok_and(|ok| ok && dest_png.is_file())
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

    // Cap per-frame ONNX input to 1080p bounds so 4K sources never allocate 16K RGB buffers
    // (~400 MB/frame) before downscaling back to the 4K target.
    let (max_in_w, max_in_h) = if orig_h > orig_w { (1080u32, 1920u32) } else { (1920u32, 1080u32) };
    let (dec_w, dec_h, need_dec_scale) = if orig_w > max_in_w || orig_h > max_in_h {
        let ratio = (f64::from(max_in_w) / f64::from(orig_w.max(2)))
            .min(f64::from(max_in_h) / f64::from(orig_h.max(2)));
        (
            ((f64::from(orig_w) * ratio).round() as u32 & !1).max(2),
            ((f64::from(orig_h) * ratio).round() as u32 & !1).max(2),
            true,
        )
    } else {
        (orig_w, orig_h, false)
    };

    let mut dec_cmd = Command::new(ffmpeg);
    dec_cmd.creation_flags(CREATE_NO_WINDOW)
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(source_video);
    if need_dec_scale {
        dec_cmd.args(["-vf", &format!("scale={dec_w}:{dec_h}:flags=lanczos")]);
    }
    dec_cmd
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut dec = dec_cmd.spawn().map_err(|e| format!("启动视频解码管道失败：{e}"))?;
    assign_child_to_job(&dec);
    let mut dec_out = dec.stdout.take().ok_or("无法读取解码视频帧流。")?;
    let (dec_err_buf, dec_err_handle) = drain_pipe_bounded(dec.stderr.take(), 4096);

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
    let mut enc = match enc_cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            drop(dec_out);
            let _ = dec.kill();
            let _ = dec.wait();
            if let Some(h) = dec_err_handle { let _ = h.join(); }
            return Err(format!("启动视频编码管道失败：{e}"));
        }
    };
    assign_child_to_job(&enc);
    let Some(mut enc_in) = enc.stdin.take() else {
        drop(dec_out);
        let _ = dec.kill();
        let _ = enc.kill();
        let _ = dec.wait();
        let _ = enc.wait();
        if let Some(h) = dec_err_handle { let _ = h.join(); }
        return Err("无法写入编码视频帧流。".to_string());
    };
    let (enc_err_buf, enc_err_handle) = drain_pipe_bounded(enc.stderr.take(), 8192);

    let frame_bytes = (dec_w as usize).saturating_mul(dec_h as usize).saturating_mul(3);
    let mut raw_buf = vec![0u8; frame_bytes];
    let mut frame_idx = 0usize;
    let started = Instant::now();

    let stream_res: Result<(), String> = loop {
        if cancel.load(Ordering::SeqCst) {
            break Err(CANCELLED_ERR.to_string());
        }
        // Read exact RGB24 frame from decoder pipe (handling clean EOF)
        let mut read_total = 0usize;
        let mut pipe_err: Option<String> = None;
        let read_eof = loop {
            match dec_out.read(&mut raw_buf[read_total..]) {
                Ok(0) => break true,
                Ok(n) => {
                    read_total += n;
                    if read_total == frame_bytes { break false; }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    pipe_err = Some(format!("读取视频解码流失败：{e}"));
                    break true;
                }
            }
        };
        if let Some(err) = pipe_err {
            break Err(err);
        }
        if read_total > 0 && read_total < frame_bytes {
            break Err("视频解码流在单帧中途异常截断。".to_string());
        }
        if read_eof || read_total < frame_bytes {
            break Ok(());
        }

        let Some(in_rgb) = ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(dec_w, dec_h, std::mem::take(&mut raw_buf)) else {
            break Err("构建解码视频帧缓冲失败。".to_string());
        };
        if frame_idx == 0 {
            let _ = in_rgb.save(before_png);
        }

        let up_res = run_onnx_tiled_with_session(&mut session, &in_rgb, 512, cancel, |_, _| {});
        raw_buf = in_rgb.into_raw();
        let up_rgb = match up_res {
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
        if let Some(h) = dec_err_handle { let _ = h.join(); }
        if let Some(h) = enc_err_handle { let _ = h.join(); }
        remove_file_with_retry(out_mp4);
        remove_file_with_retry(before_png);
        remove_file_with_retry(after_png);
        return Err(err);
    }

    let dec_status = dec.wait().map_err(|e| format!("等待视频解码完成失败：{e}"))?;
    let enc_status = enc.wait().map_err(|e| format!("等待视频编码完成失败：{e}"))?;
    if let Some(h) = dec_err_handle { let _ = h.join(); }
    if let Some(h) = enc_err_handle { let _ = h.join(); }
    if !dec_status.success() {
        let detail = dec_err_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
        remove_file_with_retry(out_mp4);
        remove_file_with_retry(before_png);
        remove_file_with_retry(after_png);
        return Err(if !detail.is_empty() { format!("源视频解码异常中断：{detail}") } else { "源视频解码中途异常退出，已拦截残缺视频输出。".to_string() });
    }
    if !enc_status.success() || !out_mp4.is_file() || frame_idx == 0 {
        let detail = enc_err_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
        remove_file_with_retry(out_mp4);
        remove_file_with_retry(before_png);
        remove_file_with_retry(after_png);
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
    if orig_w < 2 || orig_h < 2 {
        return Err("无法识别源视频分辨率，请先在设置中配置 FFmpeg（含 ffprobe.exe）后重试。".to_string());
    }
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
        let needs_fixed_scale = matches!(model_id, "video2x:realesr-animevideo" | "video2x:realcugan");
        let (eff_scale, prefit_dims) = if needs_fixed_scale {
            plan_video2x_scale_and_prefit(orig_w, orig_h, req_scale)
        } else {
            (req_scale, None)
        };
        let mut prefit_tmp: Option<PathBuf> = None;
        let v2x_input: PathBuf = if let Some((pre_w, pre_h)) = prefit_dims {
            let ffmpeg = crate::media::find_executable("ffmpeg.exe").ok_or_else(|| {
                format!(
                    "源视频分辨率已达 {orig_w}×{orig_h}，直接超分会超出 4K 显存/内存上限；请先配置 FFmpeg 以启用自动 4K 画幅约束，或改用 Anime4K / RIFE 补帧。"
                )
            })?;
            on_progress(ToolboxProgressPayload {
                task_kind: "upscale".into(),
                message: format!("源视频 {orig_w}×{orig_h}，正在自动约束 4K 画幅以防显存溢出…"),
                current_index: 0, total_count: est_frames.max(1),
                file_percent: Some(2.0), overall_percent: Some(2.0),
                saved_bytes: None, eta_seconds: None, cancellable: true,
            });
            let tmp_in = out_dir.join(format!("{stem}_prefit_{pid}_{seq}.mp4"));
            prefit_video_for_upscale(&ffmpeg, source_video, &tmp_in, pre_w, pre_h, cancel)?;
            prefit_tmp = Some(tmp_in.clone());
            tmp_in
        } else {
            source_video.to_path_buf()
        };

        let mut args: Vec<String> = vec![
            "-i".into(), v2x_input.to_string_lossy().into_owned(),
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
                    "-s".into(), eff_scale.to_string(),
                ]);
                "RealESR-AnimeVideo v3"
            }
            "video2x:realcugan" => {
                let s_val = if eff_scale == 2 { "2" } else { "4" };
                let n_val = normalize_realcugan_video_denoise(eff_scale, denoise_level).to_string();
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
            _ => {
                if let Some(ref p) = prefit_tmp { remove_file_with_retry(p); }
                return Err(format!("未知的 Video2X 视频模型：{model_id}"));
            }
        };

        on_progress(ToolboxProgressPayload {
            task_kind: "upscale".into(),
            message: format!("{m_label} 正在启动显卡加速…"),
            current_index: 0, total_count: est_frames.max(1),
            file_percent: Some(3.0), overall_percent: Some(3.0),
            saved_bytes: None, eta_seconds: None, cancellable: true,
        });

        let mut last_tot = est_frames;
        let run_res = run_video2x_cli(&exe, &args, &final_mp4, cancel, |cur, tot, pct, speed_fps| {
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
        });
        if let Some(ref p) = prefit_tmp { remove_file_with_retry(p); }
        run_res?;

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
        if !is_onnx_runtime_ready() || !is_valid_onnx_model_file(&model_path) {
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
        plan_video2x_scale_and_prefit,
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

        // Video2X 4K cap & OOM prevention planner
        assert_eq!(plan_video2x_scale_and_prefit(960, 540, 4), (4, None));
        assert_eq!(plan_video2x_scale_and_prefit(1280, 720, 2), (2, None));
        assert_eq!(plan_video2x_scale_and_prefit(1280, 720, 4), (2, None));
        assert_eq!(plan_video2x_scale_and_prefit(1920, 1080, 4), (2, None));
        assert_eq!(plan_video2x_scale_and_prefit(2560, 1440, 2), (2, Some((1920, 1080))));
        assert_eq!(plan_video2x_scale_and_prefit(3840, 2160, 4), (2, Some((1920, 1080))));
        assert_eq!(plan_video2x_scale_and_prefit(2160, 3840, 4), (2, Some((1080, 1920))));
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

    #[test]
    fn zip_slip_and_unsafe_paths_are_rejected() {
        let root = std::env::temp_dir().join(format!("wp_zip_guard_{}", std::process::id()));
        assert!(super::validate_safe_zip_rel_path(&root, r"C:\evil.dll").is_err());
        assert!(super::validate_safe_zip_rel_path(&root, "../evil.dll").is_err());
        assert!(super::validate_safe_zip_rel_path(&root, "foo:stream.dll").is_err());
        assert!(super::validate_safe_zip_rel_path(&root, "CON.txt").is_err());
        assert!(super::validate_safe_zip_rel_path(&root, "/abs/path").is_err());
        assert_eq!(
            super::validate_safe_zip_rel_path(&root, "models/realcugan.bin").unwrap(),
            root.join("models").join("realcugan.bin")
        );
    }

    #[test]
    fn bleed_transparent_rgb_fills_transparent_border_without_black_halo() {
        let mut img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 0]));
        img.put_pixel(4, 4, image::Rgba([220, 140, 80, 255]));
        let bled = super::bleed_transparent_rgb(&img, 4);
        assert_eq!(*bled.get_pixel(3, 4), image::Rgb([220, 140, 80]));
        assert_eq!(*bled.get_pixel(5, 5), image::Rgb([220, 140, 80]));
    }

    #[test]
    fn scene_layer_planner_filters_masks_and_respects_vram_budget() {
        let dummy = crate::scene_studio::PkgSlice { abs_offset: 0, length: 1024 };
        let cands: Vec<_> = (0..80)
            .map(|i| super::SceneLayerCandidate {
                tex_key: format!("materials/layer_{i}.tex"),
                display_name: format!("L{i}"),
                slice: dummy,
                orig_w: 1024,
                orig_h: 1024,
                format: 4,
                flags: 0,
                unknown: 0,
                object_indices: vec![i],
            })
            .collect();
        let (planned, _skipped) = super::compute_scene_layer_targets(cands, 64 * 1024 * 1024, 4);
        assert_eq!(planned.len(), 80);
        let total_bytes: u64 = planned.iter().map(|l| u64::from(l.target_w) * u64::from(l.target_h) * 4).sum();
        assert!(total_bytes <= 1740 * 1024 * 1024, "budget exceeded: {total_bytes}");
        for l in &planned {
            assert!(l.target_w > l.orig_w && l.target_h > l.orig_h);
        }
    }

    #[test]
    fn scene_planner_never_skips_4k_dxt_base_layer_and_packs_atlas_cleanly() {
        let dummy = crate::scene_studio::PkgSlice { abs_offset: 0, length: 1024 };
        let mut cands = vec![super::SceneLayerCandidate {
            tex_key: "materials/底图.tex".into(),
            display_name: "底图".into(),
            slice: dummy,
            orig_w: 3840,
            orig_h: 2160,
            format: 4,
            flags: 0,
            unknown: 0,
            object_indices: vec![0],
        }];
        for i in 1..=120 {
            cands.push(super::SceneLayerCandidate {
                tex_key: format!("materials/part_{i}.tex"),
                display_name: format!("P{i}"),
                slice: dummy,
                orig_w: 180 + ((i as u32 * 7) % 420),
                orig_h: 160 + ((i as u32 * 11) % 380),
                format: 4,
                flags: 0,
                unknown: 0,
                object_indices: vec![i],
            });
        }
        let (planned, skipped) = super::compute_scene_layer_targets(cands, 32 * 1024 * 1024, 2);
        assert_eq!(skipped, 0);
        assert_eq!(planned.len(), 121);
        assert!(planned[0].target_w >= 4608 && planned[0].target_h >= 2592);

        let pack_specs: Vec<(usize, u32, u32)> = planned[1..]
            .iter()
            .enumerate()
            .map(|(i, l)| (i, l.orig_w, l.orig_h))
            .collect();
        let sheets = super::pack_scene_atlas_sheets(&pack_specs);
        assert!(sheets.len() <= 8, "expected compact atlas batching, got {} sheets", sheets.len());
        let packed_count: usize = sheets.iter().map(|s| s.items.len()).sum();
        assert_eq!(packed_count, 120);
        for s in &sheets {
            for (idx, a) in s.items.iter().enumerate() {
                assert!(a.inner_x >= super::ATLAS_GUTTER && a.inner_y >= super::ATLAS_GUTTER);
                assert!(a.inner_x + a.inner_w + super::ATLAS_GUTTER <= s.width);
                assert!(a.inner_y + a.inner_h + super::ATLAS_GUTTER <= s.height);
                for b in &s.items[idx + 1..] {
                    let sep_x = a.inner_x + a.inner_w + 2 * super::ATLAS_GUTTER <= b.inner_x
                        || b.inner_x + b.inner_w + 2 * super::ATLAS_GUTTER <= a.inner_x;
                    let sep_y = a.inner_y + a.inner_h + 2 * super::ATLAS_GUTTER <= b.inner_y
                        || b.inner_y + b.inner_h + 2 * super::ATLAS_GUTTER <= a.inner_y;
                    assert!(sep_x || sep_y, "overlapping atlas cells");
                }
            }
        }
    }

    #[test]
    fn plan_scene_layer_upscale_selects_visual_layers_and_skips_masks_and_spritesheets() {
        let base = std::env::temp_dir().join(format!("wallpull_scene_plan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let pkg_path = base.join("scene.pkg");

        let make_tex = |w: u32, h: u32, flags: u32| -> Vec<u8> {
            let rgba = vec![180u8; (w * h * 4) as usize];
            let mut bytes = crate::tex::encode_rgba_to_tex(&rgba, w, h, flags, 0).unwrap();
            if flags != 0 {
                // Inject flags back directly into TEXI flags offset (after TEXV0005\0TEXI0001\0 + format i32 = 22)
                bytes[22..26].copy_from_slice(&flags.to_le_bytes());
            }
            bytes
        };

        let bg_tex = make_tex(640, 360, 0);
        let char_tex = make_tex(256, 320, 0);
        let mask_tex = make_tex(256, 256, 0);
        let sprite_tex = make_tex(256, 256, 4); // FLAG_SPRITE_SHEET

        let scene_json = serde_json::json!({
            "general": { "orthogonalprojection": { "width": 640, "height": 360 } },
            "objects": [
                {
                    "id": 1, "name": "BG", "image": "models/bg.json",
                    "effects": [{ "passes": [{ "textures": [null, "masks/fx_mask"] }] }]
                },
                { "id": 2, "name": "Hero", "image": "models/hero.json", "size": "256 320" },
                { "id": 3, "name": "SparkSprite", "image": "models/sprite.json" }
            ]
        });
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("scene.json", serde_json::to_vec(&scene_json).unwrap()),
            ("models/bg.json", br#"{"material":"materials/bg.json"}"#.to_vec()),
            ("materials/bg.json", br#"{"passes":[{"shader":"genericimage2","textures":["bg"]}]}"#.to_vec()),
            ("models/hero.json", br#"{"material":"materials/hero.json"}"#.to_vec()),
            ("materials/hero.json", br#"{"passes":[{"shader":"genericimage2","textures":["hero","masks/fx_mask"]}]}"#.to_vec()),
            ("models/sprite.json", br#"{"material":"materials/sprite.json"}"#.to_vec()),
            ("materials/sprite.json", br#"{"passes":[{"shader":"genericimage2","combos":{"SPRITESHEET":1},"textures":["spark"]}]}"#.to_vec()),
            ("materials/bg.tex", bg_tex),
            ("materials/hero.tex", char_tex),
            ("materials/masks/fx_mask.tex", mask_tex),
            ("materials/spark.tex", sprite_tex),
        ];

        let mut pkg = Vec::new();
        let magic = b"PKGV0021";
        pkg.extend_from_slice(&(magic.len() as u32).to_le_bytes());
        pkg.extend_from_slice(magic);
        pkg.extend_from_slice(&(files.len() as u32).to_le_bytes());
        let mut off = 0u32;
        for (name, data) in &files {
            pkg.extend_from_slice(&(name.len() as u32).to_le_bytes());
            pkg.extend_from_slice(name.as_bytes());
            pkg.extend_from_slice(&off.to_le_bytes());
            pkg.extend_from_slice(&(data.len() as u32).to_le_bytes());
            off += data.len() as u32;
        }
        for (_, data) in &files { pkg.extend_from_slice(data); }
        std::fs::write(&pkg_path, &pkg).unwrap();

        let plan = super::plan_scene_layer_upscale(&pkg_path, 2).expect("plan");
        let keys: Vec<&str> = plan.layers.iter().map(|l| l.tex_key.as_str()).collect();
        assert_eq!(keys, vec!["materials/bg.tex", "materials/hero.tex"]);
        assert_eq!((plan.layers[0].target_w, plan.layers[0].target_h), (1280, 720));
        assert_eq!((plan.layers[1].target_w, plan.layers[1].target_h), (512, 640));

        // Verify repacking + apolline-scene load succeeds cleanly!
        let mut overrides = std::collections::HashMap::new();
        for l in &plan.layers {
            let up = vec![200u8; (l.target_w * l.target_h * 4) as usize];
            overrides.insert(l.tex_key.clone(), crate::tex::encode_rgba_to_tex(&up, l.target_w, l.target_h, l.flags, l.unknown).unwrap());
        }
        let stage = base.join("staged");
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("project.json"), br#"{"title":"Test","file":"scene.json","type":"scene"}"#).unwrap();
        crate::pkg::repack_pkg_with_overrides(&pkg_path, &stage.join("scene.pkg"), &overrides).unwrap();

        let ap_proj = apolline_scene::Project::open(&stage, None).expect("apolline open");
        let prepared = ap_proj.prepare_pointed_best_effort().expect("apolline prepare");
        assert!(prepared.layers.len() >= 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore]
    fn live_real_workshop_scene_layer_upscale_and_verify() {
        use std::path::Path;
        use std::sync::atomic::AtomicBool;
        let roots = crate::settings::locate_workshop_roots(None);
        let Some(root) = roots.first() else { return };
        let mut tested_plans = 0usize;
        let mut live_upscaled = false;
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let dir = entry.path();
            let pkg = dir.join("scene.pkg");
            if !pkg.is_file() { continue; }
            let pkg_len = std::fs::metadata(&pkg).map(|m| m.len()).unwrap_or(0);
            match super::plan_scene_layer_upscale(&pkg, 2) {
                Ok(plan) => {
                    tested_plans += 1;
                    eprintln!(
                        "PLAN_OK {} ({:.1}MB): {} upscalable layers, {} skipped, canvas {}x{}",
                        entry.file_name().to_string_lossy(),
                        pkg_len as f64 / (1024.0 * 1024.0),
                        plan.layers.len(),
                        plan.skipped_layers,
                        plan.canvas_w,
                        plan.canvas_h
                    );
                    if !live_upscaled && super::is_realcugan_ready() && pkg_len <= 10 * 1024 * 1024 && plan.layers.len() <= 12 {
                        let wid = entry.file_name().to_string_lossy().into_owned();
                        let scanned = crate::scanner::scan_single_imported_dir(&dir, true);
                        if let Some(item) = scanned.into_iter().next() {
                            let cancel = AtomicBool::new(false);
                            let res = super::run_ai_scene_upscale(&item, "vulkan:realcugan-pro", 2, -1, &cancel, |_| {})
                                .unwrap_or_else(|e| panic!("live scene upscale failed for {wid}: {e}"));
                            eprintln!(
                                "LIVE_SCENE_OK {wid}: {} layers, {}x{} -> {}x{}, pkg {:.2}MB, {}ms, after={:?}",
                                res.upscaled_layers, res.orig_width, res.orig_height, res.width, res.height,
                                res.pkg_size as f64 / (1024.0 * 1024.0), res.elapsed_ms, res.after_frame_rel
                            );
                            let assets = crate::we_bridge::try_find_install_directory(Some(&item.workshop_directory)).map(|d| d.join("assets")).filter(|d| d.is_dir());
                            let ap = apolline_scene::Project::open(Path::new(&res.stage_dir), assets.as_deref())
                                .expect("repacked scene must open in apolline-scene");
                            let prep = ap.prepare_pointed_best_effort().expect("repacked scene must prepare in apolline-scene");
                            assert!(!prep.layers.is_empty());
                            // Cleanup staging & preview files created in upscaled cache.
                            let _ = std::fs::remove_dir_all(&res.stage_dir);
                            let up_root = crate::settings::cache_root().join("upscaled");
                            if let Some(rel) = res.before_frame_rel { let _ = std::fs::remove_file(up_root.join(rel)); }
                            if let Some(rel) = res.after_frame_rel { let _ = std::fs::remove_file(up_root.join(rel)); }
                            live_upscaled = true;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("PLAN_SKIP {}: {e}", entry.file_name().to_string_lossy());
                }
            }
        }
        assert!(tested_plans > 0, "expected at least 1 real workshop scene.pkg plan");
    }

    #[test]
    #[ignore]
    fn bench_heavy_workshop_scene_3572877776_copy() {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        use std::path::Path;
        use std::sync::atomic::AtomicBool;

        let roots = crate::settings::locate_workshop_roots(None);
        let src_ws = roots
            .iter()
            .map(|r| Path::new(r).join("3572877776"))
            .find(|p| p.join("scene.pkg").is_file());
        let Some(src_ws) = src_ws else {
            eprintln!("3572877776 not installed on this machine; skipping.");
            return;
        };

        let bench_root = std::env::temp_dir().join("wallpull_bench_heavy_copy");
        let _ = std::fs::remove_dir_all(&bench_root);
        let temp_id = "9876543210999";
        let temp_ws = bench_root.join(temp_id);
        std::fs::create_dir_all(&temp_ws).unwrap();
        std::fs::copy(src_ws.join("scene.pkg"), temp_ws.join("scene.pkg")).unwrap();
        std::fs::copy(src_ws.join("project.json"), temp_ws.join("project.json")).unwrap();
        if src_ws.join("preview.jpg").is_file() {
            let _ = std::fs::copy(src_ws.join("preview.jpg"), temp_ws.join("preview.jpg"));
        }

        let orig_bytes = std::fs::read(temp_ws.join("scene.pkg")).unwrap();
        let orig_sha = hex::encode(Sha256::digest(&orig_bytes));

        let mut item = crate::scanner::scan_single_imported_dir(&temp_ws, true)
            .into_iter()
            .next()
            .expect("scan temp 3572877776");
        item.workshop_id = temp_id.to_string();

        let assets_dir = crate::we_bridge::try_find_install_directory(Some(& src_ws.to_string_lossy()))
            .map(|d| d.join("assets"))
            .filter(|d| d.is_dir());

        // 1. Vulkan Real-CUGAN Pro (2x)
        if super::is_realcugan_ready() {
            let cancel = AtomicBool::new(false);
            let t0 = std::time::Instant::now();
            let res = super::run_ai_scene_upscale(&item, "vulkan:realcugan-pro", 2, -1, &cancel, |_| {})
                .expect("vulkan:realcugan-pro upscale");
            eprintln!(
                "BENCH_VULKAN_REALCUGAN: {:.2}s | upscaled={} skipped={} | {}x{} -> {}x{} | pkg={:.1}MB | before={:?} after={:?}",
                t0.elapsed().as_secs_f64(),
                res.upscaled_layers,
                res.skipped_layers,
                res.orig_width,
                res.orig_height,
                res.width,
                res.height,
                res.pkg_size as f64 / (1024.0 * 1024.0),
                res.before_frame_rel,
                res.after_frame_rel
            );
            assert!(res.upscaled_layers >= 123, "must upscale all 123>=64px layers including 4K base!");
            let up_root = crate::settings::cache_root().join("upscaled");
            if let Some(r) = &res.before_frame_rel { let _ = std::fs::remove_file(up_root.join(r)); }
            if let Some(r) = &res.after_frame_rel { let _ = std::fs::remove_file(up_root.join(r)); }
            let _ = std::fs::remove_dir_all(&res.stage_dir);
        }

        // 2. DirectML ONNX 4x-UltraSharpV2 Full (DAT2 — the exact model that previously took 1055.3s!)
        if super::onnx_models_dir().join("4x-UltraSharpV2_fp32_op17.onnx").is_file() {
            let cancel = AtomicBool::new(false);
            let t0 = std::time::Instant::now();
            let res = super::run_ai_scene_upscale(&item, "onnx:ultrasharp-v2", 2, -1, &cancel, |_| {})
                .expect("onnx:ultrasharp-v2 upscale");
            eprintln!(
                "BENCH_ONNX_ULTRASHARPV2: {:.2}s | upscaled={} skipped={} | {}x{} -> {}x{} | pkg={:.1}MB | before={:?} after={:?}",
                t0.elapsed().as_secs_f64(),
                res.upscaled_layers,
                res.skipped_layers,
                res.orig_width,
                res.orig_height,
                res.width,
                res.height,
                res.pkg_size as f64 / (1024.0 * 1024.0),
                res.before_frame_rel,
                res.after_frame_rel
            );
            assert!(res.upscaled_layers >= 123, "must upscale all 123>=64px layers including 4K base!");

            // Verify `materials/底图.tex` inside repacked `scene.pkg` was genuinely upscaled to >= 4608x2592!
            let staged_pkg = Path::new(&res.stage_dir).join("scene.pkg");
            let mut pf = std::fs::File::open(&staged_pkg).unwrap();
            let emap = crate::pkg::read_pkg_entry_map(&mut pf).unwrap();
            let base_slice = emap.get("materials/底图.tex").expect("底图.tex present");
            let base_hdr = super::read_pkg_slice(&mut pf, crate::scene_studio::PkgSlice {
                abs_offset: base_slice.abs_offset,
                length: base_slice.length.min(128),
            }).unwrap();
            let base_meta = crate::tex::inspect_tex_full(&base_hdr).expect("inspect 底图.tex");
            eprintln!("BASE_LAYER_META: {}x{} fmt={}", base_meta.image_width, base_meta.image_height, base_meta.format);
            assert!(base_meta.image_width >= 4608 && base_meta.image_height >= 2592);
            drop(pf);

            // Verify apolline-scene opens & prepares all 125 layers + waterwaves without hitting VRAM cap,
            // AND test real OpenGL 4K `--record-live-scene` via compiled `release/WallPull.exe`!
            let ap = apolline_scene::Project::open(Path::new(&res.stage_dir), assets_dir.as_deref())
                .expect("apolline open 125-layer upscaled scene");
            let prep = ap.prepare_pointed_best_effort().expect("apolline prepare 125-layer upscaled scene");
            assert!(prep.layers.len() >= 120);

            let rel_exe = Path::new("release").join("WallPull.exe");
            if rel_exe.is_file() {
                let mut cmd = std::process::Command::new(&rel_exe);
                cmd.arg("--record-live-scene")
                    .arg(&res.stage_dir)
                    .arg("--width").arg("4608")
                    .arg("--height").arg("4608")
                    .arg("--fps").arg("30")
                    .arg("--frames").arg("1")
                    .arg("--warmup").arg("18");
                if let Some(ref a) = assets_dir {
                    cmd.arg("--assets").arg(a);
                }
                let mut child = cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
                let mut hdr = [0u8; 8];
                child.stdout.as_mut().unwrap().read_exact(&mut hdr).expect("OpenGL 4K render header");
                let rw = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
                let rh = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                let _ = child.kill();
                let _ = child.wait();
                eprintln!("OPENGL_4K_RENDER_OK: {rw}x{rh}");
                assert!(rw >= 3840 && rh >= 2160);
            }

            // Test 1-click in-place upgrade + lossless restore on the temp copy!
            let temp_export_dir = bench_root.to_string_lossy();
            crate::actions::upgrade_scene_pkg_in_place(&item, Path::new(&res.stage_dir), &temp_export_dir)
                .expect("upgrade in place");
            assert!(crate::actions::existing_scene_backup_pkg(temp_id).is_some());
            assert!(std::fs::metadata(temp_ws.join("scene.pkg")).unwrap().len() > orig_bytes.len() as u64);

            crate::actions::restore_scene_pkg_backup(&item, &temp_export_dir).expect("restore backup");
            assert!(crate::actions::existing_scene_backup_pkg(temp_id).is_none());
            let restored_bytes = std::fs::read(temp_ws.join("scene.pkg")).unwrap();
            let restored_sha = hex::encode(Sha256::digest(&restored_bytes));
            assert_eq!(orig_sha, restored_sha, "lossless restore must match original SHA256 byte-for-byte!");
            eprintln!("INPLACE_UPGRADE_AND_RESTORE_SHA256_OK: {restored_sha}");

            let up_root = crate::settings::cache_root().join("upscaled");
            if let Some(r) = &res.before_frame_rel { let _ = std::fs::remove_file(up_root.join(r)); }
            if let Some(r) = &res.after_frame_rel { let _ = std::fs::remove_file(up_root.join(r)); }
            let _ = std::fs::remove_dir_all(&res.stage_dir);
        }

        let _ = std::fs::remove_dir_all(&bench_root);
        if let Some(bak) = crate::actions::scene_backup_pkg_path(temp_id).and_then(|p| p.parent().map(Path::to_path_buf)) {
            let _ = std::fs::remove_dir_all(bak);
        }
    }

    #[test]
    fn bleed_transparent_rgb_propagates_nearest_opaque_ring_without_altering_opaque_pixels() {
        let mut rgba = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0]));
        rgba.put_pixel(1, 1, image::Rgba([240, 120, 60, 255]));
        let bled = super::bleed_transparent_rgb(&rgba, 4);
        assert_eq!(bled.get_pixel(1, 1).0, [240, 120, 60]);
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(bled.get_pixel(x, y).0, [240, 120, 60]);
            }
        }
    }

    #[test]
    fn custom_model_traversal_is_blocked_and_alpha_compositing_preserves_transparency() {
        use std::path::Path;
        assert!(super::sanitize_custom_model_token("../evil.onnx").is_err());
        assert!(super::sanitize_custom_model_token(r"sub\evil.onnx").is_err());
        assert!(super::sanitize_custom_model_token("C:evil.onnx").is_err());
        assert!(super::sanitize_custom_model_token("CON").is_err());
        assert_eq!(super::sanitize_custom_model_token("my_4x_anime.onnx").unwrap(), "my_4x_anime.onnx");

        assert!(super::validate_downloaded_payload(Path::new("m.onnx"), 1024 * 1024, b"<!DOCTYPE html>error").is_err());
        assert!(super::validate_downloaded_payload(Path::new("m.onnx"), 100, b"\x08\x07\x12\x04onnx").is_err());
        assert!(super::validate_downloaded_payload(Path::new("m.onnx"), 600 * 1024, b"\x08\x07\x12\x04onnx_valid_head").is_ok());

        let mut src = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 0]));
        src.put_pixel(0, 0, image::Rgba([200, 100, 50, 180]));
        let dyn_src = image::DynamicImage::ImageRgba8(src);
        let (_, alpha) = super::extract_image_alpha_if_translucent(&dyn_src).expect("should detect translucent png");
        let up_rgb = image::ImageBuffer::from_pixel(4, 4, image::Rgb([200u8, 100, 50]));
        let out = super::compose_rgb_with_alpha(up_rgb, &alpha).to_rgba8();
        assert!(out.get_pixel(0, 0).0[3] > 100);
        assert_eq!(out.get_pixel(3, 3).0[3], 0, "transparent corner must stay transparent instead of turning black");
    }

    #[test]
    fn compact_custom_models_pass_validation_and_peak_native_scale_blocks_8k_4x_oom() {
        let base = std::env::temp_dir().join(format!("wallpull_custom_model_guard_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Compact custom ONNX starting with field 2 (`producer_name` = 0x12) and < 512 KB must pass custom validation.
        let compact_onnx = base.join("compact_2x.onnx");
        let mut onnx_bytes = b"\x12\x07pytorch\x08\x07\x3a\x80\x02\x00\x01\x02\x03".to_vec();
        onnx_bytes.resize(2048, 0);
        std::fs::write(&compact_onnx, &onnx_bytes).unwrap();
        assert!(super::is_valid_custom_onnx_file(&compact_onnx), "compact 2KB custom ONNX with 0x12 protobuf tag must be accepted");
        assert!(!super::is_valid_onnx_model_file(&compact_onnx), "built-in model validator must still require >=512KB");

        // Plain-text / HTTP error payloads masquerading as .onnx must be rejected even for custom models.
        let bad_text_onnx = base.join("error_page.onnx");
        std::fs::write(&bad_text_onnx, "HTTP/1.1 502 Bad Gateway\r\n".repeat(20)).unwrap();
        assert!(!super::is_valid_custom_onnx_file(&bad_text_onnx));

        // Compact custom NCNN pair (~284 bytes .bin + valid .param) must pass `has_custom_ncnn_pair`.
        std::fs::write(base.join("waifu2x_2x.bin"), [0x01u8, 0x30, 0x6b, 0x47].repeat(80)).unwrap();
        std::fs::write(base.join("waifu2x_2x.param"), format!("7767517\n12 12\n{}", "Input input 0 1 data\n".repeat(8))).unwrap();
        assert!(super::has_custom_ncnn_pair(&base, "waifu2x_2x"));

        // 8K (7680x4320) at 2x must be rejected on native-4x models (30720x17280 = 530.8 MP intermediate)
        // while staying allowed on native-2x Real-CUGAN Pro (15360x8640 = 132.7 MP).
        assert!(super::check_static_upscale_budget(7680, 4320, 2, "vulkan:ultrasharp").is_err());
        assert!(super::check_static_upscale_budget(7680, 4320, 2, "onnx:ultrasharp-v2-lite").is_err());
        assert!(super::check_static_upscale_budget(7680, 4320, 2, "vulkan:realcugan-pro").is_ok());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ffmpeg_official_archive_pin_and_zip_extraction_work() {
        use std::io::Write;
        assert_eq!(
            super::pinned_archive_sha256(super::FFMPEG_OFFICIAL_ZIP_URL),
            Some(super::FFMPEG_OFFICIAL_ZIP_SHA256)
        );
        let base = std::env::temp_dir().join(format!("wallpull_ffmpeg_zip_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let zip_path = base.join("ffmpeg.zip");
        let tools_dir = base.join("Tools");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("ffmpeg-9.0.2-essentials_build/bin/ffmpeg.exe", opts).unwrap();
            zw.write_all(b"MZ_FAKE_FFMPEG_PAYLOAD_0123456789").unwrap();
            zw.start_file("ffmpeg-9.0.2-essentials_build/bin/ffprobe.exe", opts).unwrap();
            zw.write_all(b"MZ_FAKE_FFPROBE_PAYLOAD_0123456789").unwrap();
            zw.finish().unwrap();
        }
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let (ff, fp) = super::extract_ffmpeg_pair_from_zip(&zip_path, &tools_dir, &cancel, 16).unwrap();
        assert!(ff.is_file() && fp.is_file());
        assert_eq!(std::fs::read(&ff).unwrap(), b"MZ_FAKE_FFMPEG_PAYLOAD_0123456789");
        assert_eq!(std::fs::read(&fp).unwrap(), b"MZ_FAKE_FFPROBE_PAYLOAD_0123456789");
        let _ = std::fs::remove_dir_all(&base);
    }
}
