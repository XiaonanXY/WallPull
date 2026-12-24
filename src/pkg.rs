use crate::image_capture::prune_dir_keep_newest;
use crate::media::{
    detect_media_type, probe_or_fallback_cancellable, try_create_video_preview_cancellable,
    try_create_video_preview_clip_cancellable,
};
use crate::models::{MediaInfo, ResolvedMediaAsset, clean_path_str, is_reparse_point};
use crate::scene_studio::{PkgSlice, try_composite_2d_scene};
use crate::settings::{cache_root, calculate_directory_bytes, walk_dir_files};
use crate::tex::{inspect_tex_header, try_decode_to_png};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const EXTRACTOR_VERSION: i32 = 7;
const DOTNET_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
const MAX_SCENES_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const TARGET_SCENES_CACHE_BYTES: u64 = 1_536 * 1024 * 1024;
static LAST_SCENES_PRUNE_MS: AtomicU64 = AtomicU64::new(0);
static PRUNE_STALE_ACTIVE: AtomicBool = AtomicBool::new(false);
static EXTRACT_LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
const AUXILIARY_TERMS: &[&str] = &[
    "mask", "particle", "effect", "noise", "lut", "gradient", "displace", "flow", "normal",
    "alpha", "blur", "light_map", "shake",
];

fn scene_extract_lock(safe_id: &str) -> Arc<Mutex<()>> {
    let mut map = EXTRACT_LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if map.len() > 256 {
        map.retain(|_, v| Arc::strong_count(v) > 1);
    }
    map.entry(safe_id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

#[derive(Debug, Clone)]
pub struct PkgUnpackSummary {
    pub extracted_files: usize,
    pub decoded_textures: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
struct ExtractionMarker {
    file_length: u64,
    last_write_ticks: i64,
    extractor_version: i32,
}

#[inline]
fn read_u32_le(r: &mut impl Read) -> Option<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(u32::from_le_bytes(b))
}

/// Buffered streaming PKGV header reader (`u32` offsets + `checked_add`).
pub fn read_pkg_entries(file: &mut File) -> Option<Vec<(String, PkgSlice)>> {
    let total_len = file.metadata().ok()?.len();
    if total_len < 16 {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);

    let magic_len = read_u32_le(&mut reader)? as usize;
    if magic_len == 0 || magic_len > 64 {
        return None;
    }
    let mut magic_buf = vec![0u8; magic_len];
    reader.read_exact(&mut magic_buf).ok()?;
    if !magic_buf.starts_with(b"PKGV") {
        return None;
    }

    let count = read_u32_le(&mut reader)?;
    if count == 0 || count > 50_000 {
        return None;
    }

    let mut raw = Vec::with_capacity(count as usize);
    let mut path_buf = Vec::with_capacity(256);
    for _ in 0..count {
        let path_len = read_u32_le(&mut reader)? as usize;
        if path_len == 0 || path_len > 1024 {
            return None;
        }
        path_buf.resize(path_len, 0);
        reader.read_exact(&mut path_buf).ok()?;
        let entry_path = String::from_utf8_lossy(&path_buf).into_owned();
        let rel_off = read_u32_le(&mut reader)? as u64;
        let length = read_u32_le(&mut reader)? as usize;
        if length > 0 {
            raw.push((entry_path, rel_off, length));
        }
    }
    let data_start = reader.stream_position().ok()?;
    Some(
        raw.into_iter()
            .filter_map(|(p, off, len)| {
                let abs = data_start.checked_add(off)?;
                (abs.checked_add(len as u64)? <= total_len).then_some((
                    p,
                    PkgSlice {
                        abs_offset: abs,
                        length: len,
                    },
                ))
            })
            .collect(),
    )
}

pub fn read_pkg_entry_map(file: &mut File) -> Option<HashMap<String, PkgSlice>> {
    read_pkg_entries(file).map(|e| entries_to_lookup_map(&e))
}

/// Losslessly repacks a `PKGV` package, replacing any entries present in `overrides`
/// (keyed by lowercase forward-slash path) while streaming untouched entries directly from `src_pkg`.
#[allow(dead_code)]
pub fn repack_pkg_with_overrides(
    src_pkg: &Path,
    dst_pkg: &Path,
    overrides: &HashMap<String, Vec<u8>>,
) -> Result<u64, String> {
    use std::io::BufWriter;
    const MAX_REPACK_BYTES: u64 = 1020 * 1024 * 1024;

    let mut src = File::open(src_pkg).map_err(|e| format!("无法打开源场景包：{e}"))?;
    let total_len = src
        .metadata()
        .map_err(|e| format!("无法读取源场景包属性：{e}"))?
        .len();
    if total_len < 16 {
        return Err("源 scene.pkg 文件损坏或为空。".to_string());
    }

    src.seek(SeekFrom::Start(0))
        .map_err(|e| format!("读取场景包头失败：{e}"))?;
    let mut reader = BufReader::with_capacity(64 * 1024, &mut src);
    let magic_len = read_u32_le(&mut reader).ok_or("源 scene.pkg 魔数无效。")? as usize;
    if magic_len == 0 || magic_len > 64 {
        return Err("源 scene.pkg 魔数长度异常。".to_string());
    }
    let mut magic_buf = vec![0u8; magic_len];
    reader
        .read_exact(&mut magic_buf)
        .map_err(|e| format!("读取场景包版本头失败：{e}"))?;
    if !magic_buf.starts_with(b"PKGV") {
        return Err("不是有效的 Wallpaper Engine PKGV 场景包。".to_string());
    }

    let count = read_u32_le(&mut reader).ok_or("读取场景包条目数失败。")?;
    if count == 0 || count > 50_000 {
        return Err("场景包条目数异常。".to_string());
    }

    let mut raw_entries: Vec<(String, u64, usize)> = Vec::with_capacity(count as usize);
    let mut path_buf = Vec::with_capacity(256);
    for _ in 0..count {
        let path_len = read_u32_le(&mut reader).ok_or("读取场景包路径长度失败。")? as usize;
        if path_len == 0 || path_len > 4096 {
            return Err("场景包内路径长度异常。".to_string());
        }
        path_buf.resize(path_len, 0);
        reader
            .read_exact(&mut path_buf)
            .map_err(|e| format!("读取场景包路径失败：{e}"))?;
        let entry_path = String::from_utf8_lossy(&path_buf).into_owned();
        let rel_off = read_u32_le(&mut reader).ok_or("读取场景包偏移失败。")? as u64;
        let length = read_u32_le(&mut reader).ok_or("读取场景包长度失败。")? as usize;
        raw_entries.push((entry_path, rel_off, length));
    }
    let data_start = reader
        .stream_position()
        .map_err(|e| format!("计算场景包数据区偏移失败：{e}"))?;
    drop(reader);

    struct RepackEntry<'a> {
        path: String,
        slice: Option<PkgSlice>,
        ov_bytes: Option<&'a [u8]>,
        len: usize,
    }
    let mut entries: Vec<RepackEntry<'_>> = Vec::with_capacity(raw_entries.len());
    let mut table_bytes: u64 = 4 + magic_buf.len() as u64 + 4;
    let mut payload_bytes: u64 = 0;
    for (entry_path, rel_off, orig_len) in raw_entries {
        let key = entry_path
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_ascii_lowercase();
        let (slice, ov_bytes, new_len) = if let Some(ov) = overrides.get(&key) {
            (None, Some(ov.as_slice()), ov.len())
        } else {
            let abs = data_start
                .checked_add(rel_off)
                .ok_or("源场景包偏移溢出。")?;
            if abs
                .checked_add(orig_len as u64)
                .is_none_or(|end| end > total_len)
            {
                return Err(format!("源场景包条目越界：{entry_path}"));
            }
            (
                Some(PkgSlice {
                    abs_offset: abs,
                    length: orig_len,
                }),
                None,
                orig_len,
            )
        };
        table_bytes = table_bytes.saturating_add(4 + entry_path.len() as u64 + 8);
        payload_bytes = payload_bytes
            .checked_add(new_len as u64)
            .ok_or("重打包场景包体积溢出。")?;
        if payload_bytes > u32::MAX as u64
            || table_bytes.saturating_add(payload_bytes) > MAX_REPACK_BYTES
        {
            return Err("重打包后的 2D 场景包超出 1 GiB 上限，请改用 2× 倍率重试。".to_string());
        }
        entries.push(RepackEntry {
            path: entry_path,
            slice,
            ov_bytes,
            len: new_len,
        });
    }

    if let Some(parent) = dst_pkg.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建目标场景包目录：{e}"))?;
    }
    let tmp_pkg = dst_pkg.with_file_name(format!(".wallpull_repack_{}.pkg", std::process::id()));
    let write_res: Result<u64, String> = (|| {
        let out_file = File::create(&tmp_pkg).map_err(|e| format!("创建临时场景包失败：{e}"))?;
        let mut w = BufWriter::with_capacity(512 * 1024, out_file);
        w.write_all(&(magic_buf.len() as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(&magic_buf).map_err(|e| e.to_string())?;
        w.write_all(&(entries.len() as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;

        let mut rel_offset: u32 = 0;
        for entry in &entries {
            w.write_all(&(entry.path.len() as u32).to_le_bytes())
                .map_err(|e| e.to_string())?;
            w.write_all(entry.path.as_bytes())
                .map_err(|e| e.to_string())?;
            w.write_all(&rel_offset.to_le_bytes())
                .map_err(|e| e.to_string())?;
            w.write_all(&(entry.len as u32).to_le_bytes())
                .map_err(|e| e.to_string())?;
            rel_offset = rel_offset
                .checked_add(entry.len as u32)
                .ok_or("场景包偏移表溢出。")?;
        }

        let mut copy_buf = vec![0u8; 256 * 1024];
        for entry in &entries {
            if let Some(bytes) = entry.ov_bytes {
                w.write_all(bytes)
                    .map_err(|e| format!("写入超分图层数据失败：{e}"))?;
            } else if let Some(s) = entry.slice
                && entry.len > 0
            {
                src.seek(SeekFrom::Start(s.abs_offset))
                    .map_err(|e| format!("定位源场景包数据失败：{e}"))?;
                let mut left = s.length;
                while left > 0 {
                    let chunk = left.min(copy_buf.len());
                    src.read_exact(&mut copy_buf[..chunk])
                        .map_err(|e| format!("读取源场景包数据失败：{e}"))?;
                    w.write_all(&copy_buf[..chunk])
                        .map_err(|e| format!("写入场景包数据失败：{e}"))?;
                    left -= chunk;
                }
            }
        }
        w.flush().map_err(|e| format!("刷新场景包写入失败：{e}"))?;
        Ok(table_bytes + payload_bytes)
    })();

    let final_bytes = match write_res {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_file(&tmp_pkg);
            return Err(e);
        }
    };
    if let Err(e) = crate::settings::atomic_commit_file(&tmp_pkg, dst_pkg) {
        let _ = fs::remove_file(&tmp_pkg);
        return Err(e);
    }
    Ok(final_bytes)
}

fn entries_to_lookup_map(entries: &[(String, PkgSlice)]) -> HashMap<String, PkgSlice> {
    let mut map = HashMap::with_capacity(entries.len());
    for (p, slice) in entries {
        map.entry(
            p.replace('\\', "/")
                .trim_start_matches('/')
                .to_ascii_lowercase(),
        )
        .or_insert(*slice);
    }
    map
}

pub fn decode_tex_file_to_png(tex_path: &Path, dest_png: &Path) -> bool {
    fs::read(tex_path)
        .ok()
        .is_some_and(|b| try_decode_to_png(&b, dest_png))
}

pub fn unpack_pkg_file(
    pkg_file_path: &Path,
    output_dir: &Path,
    decode_tex: bool,
) -> Result<PkgUnpackSummary, String> {
    if !pkg_file_path.is_file() {
        return Err(format!("找不到指定的 .pkg 文件：{}", pkg_file_path.display()));
    }
    let full_out = std::path::absolute(output_dir).unwrap_or_else(|_| output_dir.to_path_buf());
    fs::create_dir_all(&full_out).map_err(|e| format!("无法创建输出目录：{e}"))?;

    let mut file = File::open(pkg_file_path).map_err(|e| format!("无法读取 PKG：{e}"))?;
    let entries = read_pkg_entries(&mut file)
        .ok_or_else(|| "不是有效的 Wallpaper Engine PKGV 包或目录表损坏。".to_string())?;
    let (mut extracted, mut tex_budget, mut tex_jobs) = (0usize, 0usize, Vec::new());

    for (entry_path, slice) in entries {
        let Some(dest_path) = resolve_safe_sub_path(&full_out, &entry_path) else {
            continue;
        };
        if let Some(parent) = dest_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let want_decode =
            decode_tex && slice.length <= 256 * 1024 * 1024 && has_ext(&dest_path, &["tex"]);
        if want_decode
            && tex_budget.saturating_add(slice.length) <= 512 * 1024 * 1024
            && let Some(payload) = read_slice_bytes(&mut file, slice)
            && fs::write(&dest_path, &payload).is_ok()
        {
            extracted += 1;
            let is_mp4_tex = inspect_tex_header(&payload[..payload.len().min(128)])
                .is_some_and(|h| h.is_video_mp4);
            if is_mp4_tex
                && let Some((".mp4", sig_off)) =
                    detect_embedded_media(&payload[..payload.len().min(128)])
            {
                let mp4_bytes = slice_embedded_payload(&payload, sig_off, ".mp4");
                if !mp4_bytes.is_empty()
                    && fs::write(dest_path.with_extension("mp4"), mp4_bytes).is_ok()
                {
                    tex_jobs.push((PathBuf::new(), Vec::new()));
                }
                continue;
            }
            tex_budget += payload.len();
            tex_jobs.push((dest_path.with_extension("png"), payload));
            continue;
        }
        if copy_slice_to_path(&mut file, slice, &dest_path) {
            extracted += 1;
            if want_decode && decode_tex_file_to_png(&dest_path, &dest_path.with_extension("png")) {
                tex_jobs.push((PathBuf::new(), Vec::new()));
            }
        }
    }
    let decoded_textures = tex_jobs
        .into_par_iter()
        .filter(|(png, data)| png.as_os_str().is_empty() || try_decode_to_png(data, png))
        .count();
    Ok(PkgUnpackSummary {
        extracted_files: extracted,
        decoded_textures,
    })
}

#[allow(dead_code)]
pub fn extract_scene_assets(
    workshop_id: &str,
    scene_pkg_path: &Path,
    fallback_preview_path: &Path,
    ffmpeg_path: Option<&Path>,
    ffprobe_path: Option<&Path>,
    use_hw_decode: bool,
) -> Vec<ResolvedMediaAsset> {
    extract_scene_assets_cancellable(
        workshop_id,
        scene_pkg_path,
        fallback_preview_path,
        ffmpeg_path,
        ffprobe_path,
        use_hw_decode,
        None,
    )
}

pub fn extract_scene_assets_cancellable(
    workshop_id: &str,
    scene_pkg_path: &Path,
    fallback_preview_path: &Path,
    ffmpeg_path: Option<&Path>,
    ffprobe_path: Option<&Path>,
    use_hw_decode: bool,
    cancel: Option<&AtomicBool>,
) -> Vec<ResolvedMediaAsset> {
    if !scene_pkg_path.is_file() || cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
        return Vec::new();
    }
    let safe_id: String = workshop_id.chars().filter(char::is_ascii_digit).collect();
    if safe_id.is_empty() {
        return Vec::new();
    }
    let lock = scene_extract_lock(&safe_id);
    let _extract_guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let Some(extraction_root) =
        ensure_extracted_locked(&safe_id, scene_pkg_path, &cache_root().join("scenes"))
    else {
        return Vec::new();
    };
    if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
        return Vec::new();
    }

    let mut audio_files: Vec<String> = fs::read_dir(extraction_root.join("audio"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_audio_ext(p))
        .map(|p| clean_path_str(&p))
        .collect();
    audio_files.sort_by_key(|a| a.to_ascii_lowercase());
    let resolved_audio = (!audio_files.is_empty()).then_some(audio_files);

    let (mut videos, mut images) = (Vec::new(), Vec::new());
    walk_dir_files(&extraction_root, 16, |p, meta| {
        if is_video_ext(&p) {
            videos.push((p, meta.len()));
        } else if is_image_ext(&p) {
            images.push((p, meta.len()));
        }
    });
    videos.sort_by_key(|(_, len)| std::cmp::Reverse(*len));

    if let Some((primary, _)) = videos.first() {
        let info = probe_or_fallback_cancellable(primary, ffprobe_path, cancel);
        let key = format!("{workshop_id}-scene-video-1");
        let preview =
            try_create_video_preview_cancellable(primary, &key, ffmpeg_path, use_hw_decode, cancel)
                .filter(|p| Path::new(p).is_file())
                .unwrap_or_else(|| {
                    clean_path_str(if detect_media_type(fallback_preview_path) == Some("image") {
                        fallback_preview_path
                    } else {
                        primary
                    })
                });
        let preview_video_path = try_create_video_preview_clip_cancellable(
            primary,
            &key,
            ffmpeg_path,
            use_hw_decode,
            cancel,
        );
        let src_str = clean_path_str(primary);
        return vec![ResolvedMediaAsset {
            media_type: "video".into(),
            source_path: src_str.clone(),
            preview_path: preview,
            media_info: info,
            asset_paths: vec![src_str],
            preview_video_path,
            audio_paths: resolved_audio,
        }];
    }

    let mut ranked: Vec<(PathBuf, i32, i32, i64, f64)> = images
        .iter()
        .filter_map(|(p, len)| {
            let (w, h) = crate::media::read_image_dimensions(p);
            let score = score_image(p, w, h, *len as i64);
            (score > 0.0).then(|| (p.clone(), w, h, *len as i64, score))
        })
        .collect();
    ranked.sort_by(|a, b| b.4.total_cmp(&a.4));
    let Some(best) = ranked.first() else {
        return Vec::new();
    };

    let mut variants: Vec<String> = ranked
        .iter()
        .filter(|c| c.4 >= best.4 * 0.45 && c.1 >= 720 && c.2 >= 720)
        .take(6)
        .map(|c| clean_path_str(&c.0))
        .collect();
    let best_str = clean_path_str(&best.0);
    if variants.is_empty() {
        variants.push(best_str.clone());
    }

    let keep_lower: HashSet<String> = variants.iter().map(|s| s.to_ascii_lowercase()).collect();
    for (img_path, _) in &images {
        if !keep_lower.contains(&clean_path_str(img_path).to_ascii_lowercase()) {
            let _ = fs::remove_file(img_path);
        }
    }
    vec![ResolvedMediaAsset {
        media_type: "image".into(),
        source_path: best_str.clone(),
        preview_path: best_str,
        media_info: MediaInfo {
            width: best.1,
            height: best.2,
            duration_seconds: None,
            file_size: best.3,
        },
        asset_paths: variants,
        preview_video_path: None,
        audio_paths: resolved_audio,
    }]
}

pub fn ensure_scene_dir_materialized(workshop_id: &str, scene_pkg: &Path) -> Option<PathBuf> {
    if !scene_pkg.is_file() {
        return None;
    }
    let dir = ensure_extracted(workshop_id, scene_pkg, &cache_root().join("scenes"))?;
    maybe_prune_scenes_cache_budget(Some(workshop_id), false);
    Some(dir)
}

fn materialize_if_pkg(workshop_id: &str, workshop_dir: &str) {
    if !workshop_dir.trim().is_empty() {
        let pkg = Path::new(workshop_dir).join("scene.pkg");
        if pkg.is_file() {
            let _ = ensure_scene_dir_materialized(workshop_id, &pkg);
        }
    }
}

pub fn ensure_wallpaper_materialized(item: &crate::models::WallpaperItem) {
    let missing = |list: &Option<Vec<String>>| {
        list.as_ref()
            .is_some_and(|v| v.iter().any(|p| !Path::new(p).is_file()))
    };
    if !Path::new(&item.source_path).is_file()
        || missing(&item.asset_paths)
        || missing(&item.audio_paths)
    {
        materialize_if_pkg(&item.workshop_id, &item.workshop_directory);
    }
}

#[allow(dead_code)]
pub fn ensure_scene_file_materialized(workshop_id: &str, workshop_dir: &str, target_path: &Path) {
    if !target_path.is_file() {
        materialize_if_pkg(workshop_id, workshop_dir);
    }
}

pub fn maybe_prune_scenes_cache_budget(exclude_workshop_id: Option<&str>, force: bool) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    if !force {
        let prev = LAST_SCENES_PRUNE_MS.load(Ordering::Relaxed);
        if now_ms.saturating_sub(prev) < 3_000
            || LAST_SCENES_PRUNE_MS
                .compare_exchange(prev, now_ms, Ordering::SeqCst, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
    } else {
        LAST_SCENES_PRUNE_MS.store(now_ms, Ordering::SeqCst);
    }
    let Ok(rd) = fs::read_dir(cache_root().join("scenes")) else {
        return;
    };
    let exclude_safe = exclude_workshop_id
        .map(|id| id.chars().filter(char::is_ascii_digit).collect::<String>())
        .filter(|s| !s.is_empty());

    let (mut entries, mut total_bytes) = (Vec::new(), 0u64);
    for path in rd.flatten().map(|e| e.path()) {
        if !path.is_dir() || is_reparse_point(&path) {
            continue;
        }
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string)
        else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let dir_bytes = calculate_directory_bytes(&path);
        total_bytes = total_bytes.saturating_add(dir_bytes);
        if exclude_safe.as_deref() == Some(name.as_str()) {
            continue;
        }
        let mtime = fs::metadata(path.join(".native-source.json"))
            .or_else(|_| fs::metadata(&path))
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(UNIX_EPOCH);
        entries.push((mtime, dir_bytes, name, path));
    }
    if total_bytes <= MAX_SCENES_CACHE_BYTES {
        return;
    }
    entries.sort_by_key(|(mtime, _, _, _)| *mtime);
    for (_, bytes, safe_id, path) in entries {
        if total_bytes <= TARGET_SCENES_CACHE_BYTES {
            break;
        }
        let lock = scene_extract_lock(&safe_id);
        if let Ok(_guard) = lock.try_lock()
            && fs::remove_dir_all(&path).is_ok()
        {
            total_bytes = total_bytes.saturating_sub(bytes);
        }
    }
}

pub fn prune_stale_cache_entries(live_workshop_ids: &HashSet<String>) {
    if PRUNE_STALE_ACTIVE.swap(true, Ordering::AcqRel) {
        return;
    }
    struct PruneResetGuard;
    impl Drop for PruneResetGuard {
        fn drop(&mut self) {
            PRUNE_STALE_ACTIVE.store(false, Ordering::Release);
        }
    }
    let _prune_guard = PruneResetGuard;
    let root = cache_root();
    for legacy in ["scene-clips", "scene-streams", "lan-thumbs"] {
        let dir = root.join(legacy);
        if dir.exists() && !is_reparse_point(&dir) {
            let _ = fs::remove_dir_all(&dir);
        }
    }
    prune_dir_keep_newest(&root.join("drag-staging"), None, 2);
    prune_staging_entries(&root.join("upscaled"), 6);
    prune_staging_entries(&root.join("scene_recordings"), 4);

    if !live_workshop_ids.is_empty() {
        if let Ok(rd) = fs::read_dir(root.join("scenes")) {
            for p in rd.flatten().map(|e| e.path()) {
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if p.is_dir()
                    && !is_reparse_point(&p)
                    && !name.starts_with('.')
                    && name.bytes().all(|b| b.is_ascii_digit())
                    && !live_workshop_ids.contains(name)
                {
                    let lock = scene_extract_lock(name);
                    if let Ok(_g) = lock.try_lock() {
                        let _ = fs::remove_dir_all(&p);
                    }
                }
            }
        }
        for sub in ["video-previews", "video-clips", "scene-live-posters"] {
            if let Ok(rd) = fs::read_dir(root.join(sub)) {
                for p in rd.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
                    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let lower = name.to_ascii_lowercase();
                    let legacy = lower.ends_with("-img-thumb-v2.jpg")
                        || lower.ends_with("-square-v3.jpg")
                        || lower.ends_with("-480p-v1.mp4")
                        || (sub == "scene-live-posters"
                            && (lower.ends_with("-v1.jpg") || lower.ends_with("-v2.jpg")));
                    let orphan = name.split_once('-').is_some_and(|(pre, _)| {
                        !pre.is_empty()
                            && pre.bytes().all(|b| b.is_ascii_digit())
                            && !live_workshop_ids.contains(pre)
                    });
                    if legacy || orphan {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
        }
    }
    maybe_prune_scenes_cache_budget(None, true);
}

fn prune_staging_entries(dir: &Path, max_keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    let mut keep_candidates: Vec<(SystemTime, PathBuf, bool)> = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_reparse_point(&p) {
            continue;
        }
        let is_dir = meta.is_dir();
        if !is_dir && !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') {
            if now
                .duration_since(mtime)
                .is_ok_and(|age| age.as_secs() >= 1800)
            {
                if is_dir {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
            }
            continue;
        }
        keep_candidates.push((mtime, p, is_dir));
    }
    keep_candidates.sort_by_key(|(mtime, _, _)| std::cmp::Reverse(*mtime));
    for (_, p, is_dir) in keep_candidates.into_iter().skip(max_keep) {
        if is_dir {
            let _ = fs::remove_dir_all(&p);
        } else {
            let _ = fs::remove_file(&p);
        }
    }
}

fn ensure_extracted(workshop_id: &str, scene_pkg: &Path, cache_base: &Path) -> Option<PathBuf> {
    let safe_id: String = workshop_id.chars().filter(char::is_ascii_digit).collect();
    if safe_id.is_empty() {
        return None;
    }
    let lock = scene_extract_lock(&safe_id);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    ensure_extracted_locked(&safe_id, scene_pkg, cache_base)
}

fn ensure_extracted_locked(
    safe_id: &str,
    scene_pkg: &Path,
    cache_base: &Path,
) -> Option<PathBuf> {
    fs::create_dir_all(cache_base).ok()?;
    let project_root = cache_base.join(safe_id);
    let marker_path = project_root.join(".native-source.json");

    let meta = fs::metadata(scene_pkg).ok()?;
    let expected = ExtractionMarker {
        file_length: meta.len(),
        last_write_ticks: meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| (d.as_nanos() / 100) as i64 + DOTNET_EPOCH_TICKS),
        extractor_version: EXTRACTOR_VERSION,
    };
    if project_root.is_dir()
        && let Ok(bytes) = fs::read(&marker_path)
        && serde_json::from_slice::<ExtractionMarker>(&bytes).ok().as_ref() == Some(&expected)
    {
        if let Ok(f) = fs::OpenOptions::new().write(true).open(&marker_path) {
            let _ = f.set_modified(SystemTime::now());
        }
        return Some(project_root);
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp_root = cache_base.join(format!(".native-{safe_id}-{ts}"));
    fs::create_dir_all(&tmp_root).ok()?;
    if !extract_package_media(scene_pkg, &tmp_root) {
        let _ = fs::remove_dir_all(&tmp_root);
        return None;
    }
    if let Ok(b) = serde_json::to_vec(&expected) {
        let _ = fs::write(tmp_root.join(".native-source.json"), b);
    }

    let old_root = cache_base.join(format!(".old-{safe_id}-{ts}"));
    let moved_old = project_root.is_dir() && fs::rename(&project_root, &old_root).is_ok();
    if !moved_old && project_root.is_dir() {
        let _ = fs::remove_dir_all(&project_root);
    }
    if fs::rename(&tmp_root, &project_root).is_err() {
        if moved_old {
            let _ = fs::rename(&old_root, &project_root);
        }
        let _ = fs::remove_dir_all(&tmp_root);
        return None;
    }
    if moved_old {
        let _ = fs::remove_dir_all(&old_root);
    }
    Some(project_root)
}

fn extract_package_media(scene_pkg: &Path, output_root: &Path) -> bool {
    let Ok(mut file) = File::open(scene_pkg) else {
        return false;
    };
    let Some(entries) = read_pkg_entries(&mut file) else {
        return false;
    };
    extract_package_audio(&mut file, &entries, output_root);
    let (mut file_idx, mut written_ok) = (0usize, 0usize);

    let mut direct_videos: Vec<_> = entries
        .iter()
        .filter(|(p, _)| is_video_ext(Path::new(p)))
        .collect();
    direct_videos.sort_by_key(|a| std::cmp::Reverse(a.1.length));
    for (p, slice) in direct_videos.into_iter().take(2) {
        if copy_slice_to_path(
            &mut file,
            *slice,
            &build_safe_output_path(output_root, p, None, file_idx),
        ) {
            return true;
        }
    }

    let mut tex_entries: Vec<_> = entries
        .iter()
        .filter(|(p, s)| {
            s.length <= 128 * 1024 * 1024 && has_ext(Path::new(p), &["tex"]) && !is_auxiliary_name(p)
        })
        .collect();
    tex_entries.sort_by_key(|a| std::cmp::Reverse(a.1.length));

    let mut probed_tex = Vec::new();
    for (p, slice) in tex_entries.into_iter().take(12) {
        let mut probe = [0u8; 512];
        let n = slice.length.min(probe.len());
        if file.seek(SeekFrom::Start(slice.abs_offset)).is_err()
            || file.read_exact(&mut probe[..n]).is_err()
        {
            continue;
        }
        let hdr = inspect_tex_header(&probe[..n]);
        let embedded = detect_embedded_media(&probe[..n]);
        if let Some(h) = hdr {
            if h.is_video_mp4
                && let Some((".mp4", sig_off)) = embedded
            {
                if let Some(payload) = read_slice_bytes(&mut file, *slice) {
                    let sliced = slice_embedded_payload(&payload, sig_off, ".mp4");
                    if sliced.len() >= 256
                        && fs::write(
                            build_safe_output_path(output_root, p, Some(".mp4"), 0),
                            sliced,
                        )
                        .is_ok()
                    {
                        return true;
                    }
                }
                continue;
            }
            if h.is_sprite_sheet {
                continue;
            }
            let est_score =
                score_image(Path::new(p), h.image_width, h.image_height, slice.length as i64);
            if est_score > 0.0 {
                probed_tex.push((p.as_str(), *slice, None, est_score));
            }
        } else if let Some((".mp4", sig_off)) = embedded {
            if let Some(payload) = read_slice_bytes(&mut file, *slice) {
                let sliced = slice_embedded_payload(&payload, sig_off, ".mp4");
                if sliced.len() >= 256
                    && fs::write(
                        build_safe_output_path(output_root, p, Some(".mp4"), 0),
                        sliced,
                    )
                    .is_ok()
                {
                    return true;
                }
            }
        } else if embedded.is_some() {
            probed_tex.push((p.as_str(), *slice, embedded, slice.length as f64 * 0.1));
        }
    }

    let entry_map = entries_to_lookup_map(&entries);
    let comp_path = output_root.join("00-scene-composite.png");
    if try_composite_2d_scene(&mut file, &entry_map, &comp_path) {
        return true;
    }
    let _ = fs::remove_file(&comp_path);

    let mut direct_images: Vec<_> = entries
        .iter()
        .filter(|(p, _)| is_image_ext(Path::new(p)) && !is_auxiliary_name(p))
        .collect();
    direct_images.sort_by_key(|a| std::cmp::Reverse(a.1.length));
    for (p, slice) in direct_images.into_iter().take(6) {
        if copy_slice_to_path(
            &mut file,
            *slice,
            &build_safe_output_path(output_root, p, None, file_idx),
        ) {
            file_idx += 1;
            written_ok += 1;
        }
    }

    probed_tex.sort_by(|a, b| b.3.total_cmp(&a.3));
    let mut decode_jobs = Vec::new();
    for (path, slice, embedded, _) in probed_tex.into_iter().take(6) {
        let Some(payload) = read_slice_bytes(&mut file, slice) else {
            continue;
        };
        if let Some((ext, sig_off)) = embedded {
            let sliced = slice_embedded_payload(&payload, sig_off, ext);
            if sliced.len() >= 256
                && fs::write(
                    build_safe_output_path(output_root, path, Some(ext), file_idx),
                    sliced,
                )
                .is_ok()
            {
                file_idx += 1;
                written_ok += 1;
            }
        } else {
            decode_jobs.push((
                build_safe_output_path(output_root, path, Some(".png"), file_idx),
                payload,
            ));
            file_idx += 1;
        }
    }
    let decoded_ok = decode_jobs
        .into_par_iter()
        .filter(|(out, payload)| try_decode_to_png(payload, out))
        .count();
    written_ok + decoded_ok > 0
}

fn extract_package_audio(file: &mut File, entries: &[(String, PkgSlice)], output_root: &Path) {
    let mut audio_entries: Vec<_> = entries
        .iter()
        .filter(|(p, s)| {
            is_audio_ext(Path::new(p)) && (64 * 1024..=64 * 1024 * 1024).contains(&s.length)
        })
        .collect();
    if audio_entries.is_empty() {
        return;
    }
    audio_entries.sort_by_key(|a| std::cmp::Reverse(a.1.length));
    let audio_dir = output_root.join("audio");
    if fs::create_dir_all(&audio_dir).is_err() {
        return;
    }
    for (idx, (p, slice)) in audio_entries.into_iter().take(6).enumerate() {
        let _ = copy_slice_to_path(file, *slice, &build_safe_output_path(&audio_dir, p, None, idx));
    }
}

fn read_slice_bytes(src: &mut File, slice: PkgSlice) -> Option<Vec<u8>> {
    src.seek(SeekFrom::Start(slice.abs_offset)).ok()?;
    let mut buf = vec![0u8; slice.length];
    src.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn copy_slice_to_path(src: &mut File, slice: PkgSlice, dest: &Path) -> bool {
    if src.seek(SeekFrom::Start(slice.abs_offset)).is_err() {
        return false;
    }
    let Ok(mut out) = File::create(dest) else {
        return false;
    };
    let (mut buf, mut rem) = ([0u8; 64 * 1024], slice.length);
    while rem > 0 {
        let n = rem.min(buf.len());
        if src.read_exact(&mut buf[..n]).is_err() || out.write_all(&buf[..n]).is_err() {
            let _ = fs::remove_file(dest);
            return false;
        }
        rem -= n;
    }
    out.flush().is_ok()
}

fn detect_embedded_media(header: &[u8]) -> Option<(&'static str, usize)> {
    const PNG_SIG: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    if let Some(pos) = header.windows(PNG_SIG.len()).position(|w| w == PNG_SIG) {
        return Some((".png", pos));
    }
    if let Some(pos) = header.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) {
        return Some((".jpg", pos));
    }
    if let Some(pos) = header.windows(4).enumerate().find_map(|(i, w)| {
        if w != b"ftyp" || i < 4 {
            return None;
        }
        let box_sz = u32::from_be_bytes(header[i - 4..i].try_into().ok()?);
        (8..=256).contains(&box_sz).then_some(i)
    }) {
        return Some((".mp4", pos - 4));
    }
    None
}

fn slice_embedded_payload<'a>(buffer: &'a [u8], sig_off: usize, ext: &str) -> &'a [u8] {
    let remaining = buffer.len().saturating_sub(sig_off);
    if remaining == 0 {
        return &[];
    }
    if sig_off >= 4 {
        let declared =
            i32::from_le_bytes(buffer[sig_off - 4..sig_off].try_into().unwrap_or([0; 4]));
        if declared > 256 && (declared as usize) <= remaining {
            return &buffer[sig_off..sig_off + declared as usize];
        }
    }
    if ext == ".png"
        && let Some(iend) = buffer[sig_off..].windows(4).rposition(|w| w == b"IEND")
        && sig_off + iend + 8 <= buffer.len()
    {
        return &buffer[sig_off..sig_off + iend + 8];
    }
    &buffer[sig_off..]
}

fn build_safe_output_path(
    output_root: &Path,
    entry_path: &str,
    override_ext: Option<&str>,
    index: usize,
) -> PathBuf {
    let p = Path::new(entry_path);
    let safe_base: String = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .chars()
        .map(|c| if is_bad_win_char(c) { '_' } else { c })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .chars()
        .take(64)
        .collect();
    let base = if safe_base.is_empty() {
        format!("asset-{}", index + 1)
    } else {
        safe_base
    };
    let ext = override_ext
        .map(ToString::to_string)
        .or_else(|| {
            let clean: String = p
                .extension()?
                .to_str()?
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(12)
                .collect();
            (!clean.is_empty()).then(|| format!(".{clean}"))
        })
        .unwrap_or_default();
    output_root.join(format!("{:02}-{base}{ext}", index + 1))
}

fn resolve_safe_sub_path(output_root: &Path, relative_entry_path: &str) -> Option<PathBuf> {
    let norm = relative_entry_path.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR);
    let norm = norm.trim_start_matches(std::path::MAIN_SEPARATOR);
    if norm.trim().is_empty() {
        return None;
    }
    let mut clean = output_root.to_path_buf();
    for comp in Path::new(norm).components() {
        let std::path::Component::Normal(s) = comp else {
            return None;
        };
        let seg = s.to_str()?;
        if seg.ends_with([' ', '.'])
            || seg.chars().any(is_bad_win_char)
            || crate::actions::is_windows_reserved_name(seg)
        {
            return None;
        }
        clean.push(s);
        if clean.exists() && is_reparse_point(&clean) {
            return None;
        }
    }
    (clean != output_root).then_some(clean)
}

#[inline]
fn is_bad_win_char(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
}

fn is_auxiliary_name(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    AUXILIARY_TERMS.iter().any(|t| lower.contains(t))
}

fn score_image(path: &Path, width: i32, height: i32, file_size: i64) -> f64 {
    if width < 256
        || height < 256
        || (width.max(height) as f64) / (width.min(height).max(1) as f64) > 4.0
    {
        return 0.0;
    }
    let mut score = (width as f64) * (height as f64) + (file_size as f64) * 0.1;
    if is_auxiliary_name(&path.to_string_lossy()) {
        score *= 0.1;
    }
    score
}

fn has_ext(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| allowed.iter().any(|a| e.eq_ignore_ascii_case(a)))
}
fn is_image_ext(p: &Path) -> bool {
    has_ext(p, &["png", "jpg", "jpeg", "webp"])
}
fn is_video_ext(p: &Path) -> bool {
    has_ext(p, &["mp4", "webm", "mkv", "avi", "mov"])
}
fn is_audio_ext(p: &Path) -> bool {
    has_ext(p, &["mp3", "ogg", "wav", "flac", "m4a"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkg_unpack_rejects_traversal_and_extracts_valid_entries() {
        let dir = std::env::temp_dir().join(format!("wallpull_pkg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let pkg_path = dir.join("test.pkg");
        let (e1, d1, e2, d2) = (b"scene.json", b"{\"ok\":true}", b"../evil.txt", b"bad");
        let mut pkg = Vec::new();
        let magic = b"PKGV0002";
        pkg.extend_from_slice(&(magic.len() as u32).to_le_bytes());
        pkg.extend_from_slice(magic);
        pkg.extend_from_slice(&2u32.to_le_bytes());
        for (p, off, len) in [
            (&e1[..], 0u32, d1.len() as u32),
            (&e2[..], d1.len() as u32, d2.len() as u32),
        ] {
            pkg.extend_from_slice(&(p.len() as u32).to_le_bytes());
            pkg.extend_from_slice(p);
            pkg.extend_from_slice(&off.to_le_bytes());
            pkg.extend_from_slice(&len.to_le_bytes());
        }
        pkg.extend_from_slice(d1);
        pkg.extend_from_slice(d2);
        fs::write(&pkg_path, pkg).unwrap();

        let out_dir = dir.join("out");
        assert_eq!(
            unpack_pkg_file(&pkg_path, &out_dir, false)
                .unwrap()
                .extracted_files,
            1
        );
        assert!(out_dir.join("scene.json").is_file() && !dir.join("evil.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extraction_marker_uses_csharp_pascal_case() {
        let json = serde_json::to_string(&ExtractionMarker {
            file_length: 12345,
            last_write_ticks: 638000000000000000,
            extractor_version: EXTRACTOR_VERSION,
        })
        .unwrap();
        assert!(
            json.contains("\"FileLength\":12345")
                && json.contains("\"LastWriteTicks\":638000000000000000")
                && json.contains("\"ExtractorVersion\":7")
        );
    }

    #[test]
    fn safe_output_path_sanitizes_ads_and_illegal_extensions() {
        let out = build_safe_output_path(Path::new("C:\\out"), "foo.png:evil$DATA", None, 0);
        assert!(!out.file_name().unwrap().to_string_lossy().contains(':'));
        assert!(resolve_safe_sub_path(Path::new("C:\\out"), "bad/file. ").is_none());
        assert!(resolve_safe_sub_path(Path::new("C:\\out"), "bad/file:ads").is_none());
    }

    #[test]
    fn extract_package_media_returns_false_when_all_tex_fail() {
        let dir = std::env::temp_dir().join(format!("wallpull_bad_tex_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let pkg_path = dir.join("scene.pkg");
        let name = b"materials/broken.tex";
        let mut bad_tex = Vec::new();
        bad_tex.extend_from_slice(b"TEXV0005\0TEXI0001\0");
        bad_tex.extend_from_slice(&0i32.to_le_bytes());
        bad_tex.extend_from_slice(&0i32.to_le_bytes());
        bad_tex.extend_from_slice(&1920i32.to_le_bytes());
        bad_tex.extend_from_slice(&1080i32.to_le_bytes());
        bad_tex.extend_from_slice(&1920i32.to_le_bytes());
        bad_tex.extend_from_slice(&1080i32.to_le_bytes());
        bad_tex.extend_from_slice(&0i32.to_le_bytes());
        bad_tex.extend_from_slice(b"TEXB0003\0");
        bad_tex.extend_from_slice(&1i32.to_le_bytes());
        let mut pkg = Vec::new();
        let magic = b"PKGV0002";
        pkg.extend_from_slice(&(magic.len() as u32).to_le_bytes());
        pkg.extend_from_slice(magic);
        pkg.extend_from_slice(&1u32.to_le_bytes());
        pkg.extend_from_slice(&(name.len() as u32).to_le_bytes());
        pkg.extend_from_slice(name);
        pkg.extend_from_slice(&0u32.to_le_bytes());
        pkg.extend_from_slice(&(bad_tex.len() as u32).to_le_bytes());
        pkg.extend_from_slice(&bad_tex);
        fs::write(&pkg_path, pkg).unwrap();
        let out_dir = dir.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        assert!(!extract_package_media(&pkg_path, &out_dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn repack_pkg_with_overrides_preserves_untouched_and_replaces_targets() {
        let base = std::env::temp_dir().join(format!("wallpull_repack_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let src = base.join("orig.pkg");
        let dst = base.join("repacked.pkg");

        let mut pkg = Vec::new();
        let magic = b"PKGV0021";
        pkg.extend_from_slice(&(magic.len() as u32).to_le_bytes());
        pkg.extend_from_slice(magic);
        pkg.extend_from_slice(&2u32.to_le_bytes());
        let p1 = b"scene.json";
        let d1 = b"{\"objects\":[]}";
        let p2 = b"materials/bg.tex";
        let d2 = b"OLD_TEX";
        pkg.extend_from_slice(&(p1.len() as u32).to_le_bytes());
        pkg.extend_from_slice(p1);
        pkg.extend_from_slice(&0u32.to_le_bytes());
        pkg.extend_from_slice(&(d1.len() as u32).to_le_bytes());
        pkg.extend_from_slice(&(p2.len() as u32).to_le_bytes());
        pkg.extend_from_slice(p2);
        pkg.extend_from_slice(&(d1.len() as u32).to_le_bytes());
        pkg.extend_from_slice(&(d2.len() as u32).to_le_bytes());
        pkg.extend_from_slice(d1);
        pkg.extend_from_slice(d2);
        fs::write(&src, &pkg).unwrap();

        let mut overrides = HashMap::new();
        overrides.insert(
            "materials/bg.tex".to_string(),
            b"NEW_UPSCALED_TEX_BYTES".to_vec(),
        );
        repack_pkg_with_overrides(&src, &dst, &overrides).unwrap();

        let mut df = File::open(&dst).unwrap();
        let emap = read_pkg_entry_map(&mut df).unwrap();
        assert_eq!(
            read_slice_bytes(&mut df, emap["scene.json"]).as_deref(),
            Some(d1.as_slice())
        );
        assert_eq!(
            read_slice_bytes(&mut df, emap["materials/bg.tex"]).as_deref(),
            Some(b"NEW_UPSCALED_TEX_BYTES".as_slice())
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn tex_container_with_jpeg_like_bytes_is_decoded_not_raw_sliced_and_ftyp_checks_box_size() {
        let mut bogus_ftyp = [0u8; 32];
        bogus_ftyp[4..8].copy_from_slice(&0xDEAD_BEEFu32.to_be_bytes());
        bogus_ftyp[8..12].copy_from_slice(b"ftyp");
        assert_eq!(detect_embedded_media(&bogus_ftyp), None);

        let mut valid_ftyp = [0u8; 32];
        valid_ftyp[4..8].copy_from_slice(&24u32.to_be_bytes());
        valid_ftyp[8..12].copy_from_slice(b"ftyp");
        assert_eq!(detect_embedded_media(&valid_ftyp), Some((".mp4", 4)));

        let dir = std::env::temp_dir().join(format!("wallpull_tex_warm_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let pkg_path = dir.join("scene.pkg");
        let pixels = [0xFFu8, 0xD8, 0xFF, 0xFF].repeat(256 * 256);
        let mut tex = Vec::with_capacity(96 + pixels.len());
        tex.extend_from_slice(b"TEXV0005\0TEXI0001\0");
        for v in [0u32, 0, 256, 256, 256, 256, 0] {
            tex.extend_from_slice(&v.to_le_bytes());
        }
        tex.extend_from_slice(b"TEXB0003\0");
        tex.extend_from_slice(&1u32.to_le_bytes());
        tex.extend_from_slice(&(-1i32).to_le_bytes());
        for v in [1u32, 256, 256, 0, 0, pixels.len() as u32] {
            tex.extend_from_slice(&v.to_le_bytes());
        }
        tex.extend_from_slice(&pixels);
        let (emb_ext, sig_off) =
            detect_embedded_media(&tex[..512]).expect("warm RGBA triggers .jpg sig");
        assert_eq!(emb_ext, ".jpg");
        assert!(image::load_from_memory(slice_embedded_payload(&tex, sig_off, emb_ext)).is_err());

        let name = b"materials/warm_hero.tex";
        let magic = b"PKGV0002";
        let mut pkg = Vec::new();
        pkg.extend_from_slice(&(magic.len() as u32).to_le_bytes());
        pkg.extend_from_slice(magic);
        pkg.extend_from_slice(&1u32.to_le_bytes());
        pkg.extend_from_slice(&(name.len() as u32).to_le_bytes());
        pkg.extend_from_slice(name);
        pkg.extend_from_slice(&0u32.to_le_bytes());
        pkg.extend_from_slice(&(tex.len() as u32).to_le_bytes());
        pkg.extend_from_slice(&tex);
        fs::write(&pkg_path, pkg).unwrap();

        let out_dir = dir.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        assert!(extract_package_media(&pkg_path, &out_dir));
        let extracted: Vec<PathBuf> = fs::read_dir(&out_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].extension().and_then(|s| s.to_str()), Some("png"));
        assert_eq!(image::image_dimensions(&extracted[0]).unwrap(), (256, 256));
        let _ = fs::remove_dir_all(&dir);
    }
}
