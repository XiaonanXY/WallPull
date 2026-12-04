use crate::duplicates::{compute_visual_profile, compute_visual_profile_from_image};
use crate::media::{
    create_image_thumbnail_with_image_cancellable, detect_media_type, existing_image_thumbnail_path,
    existing_video_preview_clip_path, existing_video_preview_path, find_executable,
    is_recognized_media_path, probe_media_full_cancellable, try_create_video_preview_cancellable,
    try_create_video_preview_clip_cancellable, video_has_audio_stream_opt_cancellable,
};
use crate::models::{
    ItemPrecomputedMeta, ResolvedMediaAsset, WallpaperItem, WallpaperScanCache,
    WallpaperScanCacheProject, WallpaperScanEntry, WallpaperScanReport, WallpaperScanResult,
    WorkshopExtraMetadata, WorkshopPropertyOption, WorkshopUserProperty, canonical_path_key,
    clean_path_str, is_metadata_reparse, parse_resolution_dims, strip_verbatim_prefix,
};
use crate::pkg::extract_scene_assets_cancellable;
use crate::scene_studio::has_inspectable_2d_scene;
use crate::settings::{cache_root, locate_workshop_roots};
use image::DynamicImage;
use rayon::prelude::*;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct ScanProgressInfo<'a> { pub message: &'a str, pub phase: &'a str, pub current: usize, pub total: usize }

fn scan_entry(workshop_id: &str, title: String, state: &str, message: impl Into<String>, item_count: usize, dir: String) -> WallpaperScanEntry {
    WallpaperScanEntry { workshop_id: workshop_id.into(), title, state: state.into(), message: message.into(), item_count, workshop_directory: dir }
}

fn enrich_item_visual_profile(item: &mut WallpaperItem, preloaded_img: Option<&DynamicImage>) {
    if item.color_bucket.is_some() && item.visual_fingerprint.is_some() { return; }
    let src_opt = Path::new(&item.source_path).is_file().then(|| Path::new(&item.source_path));
    let profile = if let Some(img) = preloaded_img {
        Some(compute_visual_profile_from_image(img, src_opt))
    } else {
        let img_path = if Path::new(&item.preview_path).is_file() { Some(Path::new(&item.preview_path)) }
            else if item.item_type == "image" && Path::new(&item.source_path).is_file() { Some(Path::new(&item.source_path)) }
            else { None };
        img_path.and_then(|p| compute_visual_profile(p, src_opt))
    };
    if let Some((bucket, fp)) = profile {
        if item.color_bucket.is_none() { item.color_bucket = Some(bucket); }
        if item.visual_fingerprint.is_none() { item.visual_fingerprint = Some(fp); }
    }
}

#[inline]
fn is_cancelled(cancel: Option<&AtomicBool>) -> bool { cancel.is_some_and(|c| c.load(Ordering::SeqCst)) }

fn html_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)</?[a-zA-Z][^>]*>").expect("valid html tag regex"))
}

pub fn inspect_workshop_extra(workshop_dir: &str) -> WorkshopExtraMetadata {
    if workshop_dir.trim().is_empty() { return WorkshopExtraMetadata::default(); }
    let Ok(bytes) = fs::read(Path::new(workshop_dir).join("project.json")) else { return WorkshopExtraMetadata::default() };
    let Ok(root) = serde_json::from_slice::<Value>(&bytes) else { return WorkshopExtraMetadata::default() };
    if !root.is_object() { return WorkshopExtraMetadata::default(); }
    WorkshopExtraMetadata { content_rating: parse_content_rating(&root), tags: parse_tags(&root), properties: parse_properties(&root) }
}

pub fn rewrite_as_offline_project_json(src: &Path, dest: &Path, title_prefix: Option<&str>) -> Result<(), String> {
    let bytes = fs::read(src).map_err(|e| format!("读取 project.json 失败：{e}"))?;
    let mut root: Value = serde_json::from_slice(&bytes).map_err(|e| format!("解析 project.json 失败：{e}"))?;
    let obj = root.as_object_mut().ok_or_else(|| "project.json 内容无效。".to_string())?;
    obj.remove("workshopid");
    obj.remove("steamworkshopid");
    if let Some(prefix) = title_prefix.filter(|p| !p.is_empty()) {
        let existing = obj.get("title").and_then(Value::as_str).unwrap_or("Offline Wallpaper");
        if !existing.starts_with(prefix) { obj.insert("title".into(), Value::String(format!("{prefix}{existing}"))); }
    }
    if let Some(parent) = dest.parent() { fs::create_dir_all(parent).map_err(|e| format!("无法创建目标目录：{e}"))?; }
    let formatted = serde_json::to_vec_pretty(&root).map_err(|e| format!("序列化 project.json 失败：{e}"))?;
    fs::write(dest, formatted).map_err(|e| format!("写出 project.json 失败：{e}"))
}

fn parse_content_rating(root: &Value) -> String {
    let mut norm = match root.get("contentrating").and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("mature") => "Mature",
        Some("questionable") => "Questionable",
        _ => "Everyone",
    };
    if norm == "Everyone"
        && let Some(sex) = root.get("ratingsex").and_then(Value::as_str).map(str::trim)
        && !sex.is_empty() && !sex.eq_ignore_ascii_case("none")
    {
        norm = "Questionable";
    }
    norm.to_string()
}

fn parse_tags(root: &Value) -> Vec<String> {
    let Some(arr) = root.get("tags").and_then(Value::as_array) else { return Vec::new() };
    let mut seen = HashSet::new();
    arr.iter().filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
        .filter(|s| seen.insert(s.to_ascii_lowercase())).map(ToString::to_string).collect()
}

fn parse_properties(root: &Value) -> Vec<WorkshopUserProperty> {
    let Some(props) = root.get("general").and_then(|g| g.get("properties")).and_then(Value::as_object) else { return Vec::new() };
    let mut raw: Vec<(i64, i64, WorkshopUserProperty)> = props.iter().filter_map(|(key, val)| {
        let obj = val.as_object()?;
        let raw_type = obj.get("type").and_then(Value::as_str)?.trim().to_ascii_lowercase();
        if !matches!(raw_type.as_str(), "bool" | "combo" | "slider" | "textinput" | "color") { return None; }
        let raw_text = obj.get("text").and_then(Value::as_str);
        let is_scheme = key.eq_ignore_ascii_case("schemecolor") || raw_text.is_some_and(|t| {
            let s = t.trim();
            s.eq_ignore_ascii_case("ui_browse_properties_scheme_color") || s.eq_ignore_ascii_case("scheme color") || s == "主题配色"
        });
        if is_scheme { return None; }
        Some((
            obj.get("order").and_then(Value::as_i64).unwrap_or(1000),
            obj.get("index").and_then(Value::as_i64).unwrap_or(1000),
            WorkshopUserProperty {
                key: key.clone(), label: clean_label(raw_text, key), prop_type: raw_type,
                default_value: obj.get("value").cloned().unwrap_or(Value::Null),
                options: parse_options(obj), min: obj.get("min").and_then(Value::as_f64), max: obj.get("max").and_then(Value::as_f64),
            },
        ))
    }).collect();
    raw.sort_by_key(|(ord, idx, _)| (*ord, *idx));
    raw.into_iter().map(|t| t.2).collect()
}

fn parse_options(prop_obj: &Map<String, Value>) -> Vec<WorkshopPropertyOption> {
    let Some(opts) = prop_obj.get("options").and_then(Value::as_array) else { return Vec::new() };
    opts.iter().filter_map(|opt| {
        let obj = opt.as_object()?;
        let val_el = obj.get("value")?;
        let val_str = val_el.as_str().map(ToString::to_string).unwrap_or_else(|| val_el.to_string());
        let label = obj.get("label").and_then(Value::as_str).map(|r| clean_label(Some(r), &val_str)).unwrap_or_else(|| val_str.clone());
        Some(WorkshopPropertyOption { label, value: val_str })
    }).collect()
}

fn clean_label(text: Option<&str>, fallback: &str) -> String {
    let Some(t) = text else { return fallback.to_string() };
    let stripped = html_tag_regex().replace_all(t, "");
    let trimmed = stripped.trim();
    if trimmed.is_empty() { fallback.to_string() } else { trimmed.to_string() }
}

pub fn get_official_titles(workshop_ids: &[String], fetch_online: bool) -> HashMap<String, String> {
    let titles_path = cache_root().join("workshop-titles.json");
    let mut cached: HashMap<String, String> = fs::read(&titles_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if !fetch_online || workshop_ids.is_empty() { return cached; }

    let mut seen = HashSet::new();
    let uncached: Vec<String> = workshop_ids.iter()
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && !cached.contains_key(*id) && seen.insert((*id).clone()))
        .cloned().collect();
    if uncached.is_empty() { return cached; }

    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(6)).build();
    let mut updated = false;
    for chunk in uncached.chunks(100) {
        let mut form: Vec<(String, String)> = Vec::with_capacity(1 + chunk.len());
        form.push(("itemcount".into(), chunk.len().to_string()));
        for (i, id) in chunk.iter().enumerate() { form.push((format!("publishedfileids[{i}]"), id.clone())); }
        let refs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let Ok(resp) = agent.post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/").send_form(&refs) else { continue };
        let Ok(doc) = resp.into_json::<Value>() else { continue };
        let Some(details) = doc.get("response").and_then(|r| r.get("publishedfiledetails")).and_then(Value::as_array) else { continue };
        for d in details {
            if let (Some(id), Some(title)) = (d.get("publishedfileid").and_then(Value::as_str), d.get("title").and_then(Value::as_str))
                && !id.trim().is_empty() && !title.trim().is_empty()
            {
                cached.insert(id.to_string(), title.trim().to_string());
                updated = true;
            }
        }
    }
    if updated && let Ok(bytes) = serde_json::to_vec_pretty(&cached) { let _ = crate::settings::atomic_write_file(&titles_path, &bytes); }
    cached
}

/// Computes per-directory metadata keyed by `canonical_path_key` (aligned 1:1 with `bridge.rs`).
pub fn compute_items_meta(items: &[WallpaperItem], export_dir: &str) -> HashMap<String, ItemPrecomputedMeta> {
    let hint_ws_dir = items.iter().find(|w| !w.workshop_directory.trim().is_empty()).map(|w| w.workshop_directory.as_str());
    let archived_ids = crate::actions::collect_archived_workshop_ids(hint_ws_dir, export_dir);
    let poster_dir_nonempty = fs::read_dir(cache_root().join("scene-live-posters")).map(|mut rd| rd.next().is_some()).unwrap_or(false);
    compute_items_meta_with_cache(items, &archived_ids, poster_dir_nonempty)
}

/// Batch-friendly variant reusing precomputed `archived_ids` and `poster_dir_nonempty` across streaming scan batches.
pub fn compute_items_meta_with_cache(
    items: &[WallpaperItem], archived_ids: &HashSet<String>, poster_dir_nonempty: bool,
) -> HashMap<String, ItemPrecomputedMeta> {
    let mut dir_map: HashMap<String, (String, String, bool, bool, bool)> = HashMap::new();
    for item in items {
        let key = canonical_path_key(&item.workshop_directory);
        if key.is_empty() { continue; }
        let entry = dir_map.entry(key).or_insert_with(|| (item.workshop_directory.clone(), item.workshop_id.clone(), false, false, false));
        if item.item_type == "image" { entry.2 = true; }
        if crate::live_scene::is_runnable_scene_project(item) { entry.3 = true; }
        if item.original_type.eq_ignore_ascii_case("scene") && item.item_type == "image" { entry.4 = true; }
    }
    dir_map.into_par_iter().map(|(key, (dir, ws_id, has_img, can_run_original, is_scene_img))| (key, ItemPrecomputedMeta {
        has_scene_layers: has_img && has_inspectable_2d_scene(&dir),
        can_run_original,
        is_archived_offline: archived_ids.contains(&ws_id),
        live_poster_path: (poster_dir_nonempty && is_scene_img)
            .then(|| crate::live_scene::existing_scene_live_poster(&ws_id, Path::new(&dir)))
            .flatten(),
        extra: inspect_workshop_extra(&dir),
    })).collect()
}

fn sanitize_item_paths(item: &mut WallpaperItem) {
    item.preview_path = strip_verbatim_prefix(&item.preview_path);
    item.source_path = strip_verbatim_prefix(&item.source_path);
    item.workshop_directory = strip_verbatim_prefix(&item.workshop_directory);
    item.preview_video_path = item.preview_video_path.as_deref().map(strip_verbatim_prefix);
    item.asset_paths = item.asset_paths.take().map(|v| v.into_iter().map(|s| strip_verbatim_prefix(&s)).collect());
    item.audio_paths = item.audio_paths.take().map(|v| v.into_iter().map(|s| strip_verbatim_prefix(&s)).collect());
}

struct ProgressGate { done: AtomicUsize, last_emit: Mutex<Instant>, total: usize, phase: &'static str }
impl ProgressGate {
    fn new(total: usize, phase: &'static str) -> Self { Self { done: AtomicUsize::new(0), last_emit: Mutex::new(Instant::now()), total, phase } }
    fn tick(&self, label: &str, on_progress: &(impl Fn(ScanProgressInfo<'_>) + Sync)) -> usize {
        let done = self.done.fetch_add(1, Ordering::SeqCst) + 1;
        let emit = done == self.total || self.last_emit.lock().is_ok_and(|mut t| if t.elapsed() >= Duration::from_millis(60) { *t = Instant::now(); true } else { false });
        if emit { on_progress(ScanProgressInfo { message: &format!("{label} ({done} / {})…", self.total), phase: self.phase, current: done, total: self.total }); }
        done
    }
}

fn run_in_pool<R: Send>(pool: Option<&rayon::ThreadPool>, f: impl FnOnce() -> R + Send) -> R {
    match pool { Some(p) => p.install(f), None => f() }
}

fn push_batch_item(buf: &Mutex<Vec<WallpaperItem>>, items: &[WallpaperItem], threshold: usize, cancel: Option<&AtomicBool>, on_batch: &(impl Fn(&[WallpaperItem]) + Sync)) {
    if !items.is_empty() && !is_cancelled(cancel)
        && let Some(chunk) = buf.lock().ok().and_then(|mut b| { b.extend(items.iter().cloned()); (b.len() >= threshold).then(|| std::mem::take(&mut *b)) })
    {
        on_batch(&chunk);
    }
}

fn flush_batch_buf(buf: &Mutex<Vec<WallpaperItem>>, cancel: Option<&AtomicBool>, on_batch: &(impl Fn(&[WallpaperItem]) + Sync)) {
    if let Ok(mut b) = buf.lock() && !b.is_empty() && !is_cancelled(cancel) {
        on_batch(&b);
        b.clear();
    }
}

fn audio_from_probe(detected: Option<bool>, source_path: &str) -> Option<Vec<String>> {
    detected.map(|has| if has { vec![strip_verbatim_prefix(source_path)] } else { Vec::new() })
}

#[allow(clippy::too_many_arguments)]
pub fn scan_wallpapers<FProgress, FBatch>(
    workshop_roots: &[String], parse_scenes: bool, force_rescan: bool, fetch_online_titles: bool, use_hw_decode: bool,
    cache_path_override: Option<&Path>, cancel: Option<&AtomicBool>, on_progress: FProgress, on_batch: FBatch,
) -> WallpaperScanResult
where FProgress: Fn(&str) + Sync, FBatch: Fn(&[WallpaperItem]) + Sync {
    scan_wallpapers_with_progress(
        workshop_roots, parse_scenes, force_rescan, fetch_online_titles, use_hw_decode,
        cache_path_override, cancel, |info| on_progress(info.message), on_batch,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn scan_wallpapers_with_progress<FProgress, FBatch>(
    workshop_roots: &[String], parse_scenes: bool, force_rescan: bool, fetch_online_titles: bool, use_hw_decode: bool,
    cache_path_override: Option<&Path>, cancel: Option<&AtomicBool>, on_progress: FProgress, on_batch: FBatch,
) -> WallpaperScanResult
where FProgress: Fn(ScanProgressInfo<'_>) + Sync, FBatch: Fn(&[WallpaperItem]) + Sync {
    let catalog_path = cache_path_override.map(PathBuf::from).unwrap_or_else(|| cache_root().join("wallpaper-catalog.json"));
    let roots = if workshop_roots.is_empty() { locate_workshop_roots(None) } else { workshop_roots.to_vec() };
    let scan_cache: WallpaperScanCache = fs::read(&catalog_path).ok()
        .and_then(|b| serde_json::from_slice::<WallpaperScanCache>(&b).ok())
        .filter(|c| matches!(c.version, 5 | 6 | WallpaperScanCache::CURRENT_VERSION))
        .unwrap_or_else(WallpaperScanCache::empty);

    let mut cached_map: HashMap<String, WallpaperScanCacheProject> = HashMap::with_capacity(scan_cache.projects.len());
    for mut p in scan_cache.projects {
        p.project_directory = strip_verbatim_prefix(&p.project_directory);
        for it in &mut p.items { sanitize_item_paths(it); }
        let key = canonical_path_key(&p.project_directory);
        if !key.is_empty() { cached_map.insert(key, p); }
    }

    let (ffmpeg_path, ffprobe_path) = (find_executable("ffmpeg.exe"), find_executable("ffprobe.exe"));
    let has_ffmpeg = ffmpeg_path.is_some() && ffprobe_path.is_some();
    let workers = std::thread::available_parallelism().map(|n| (n.get() / 2).clamp(4, 8)).unwrap_or(4);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build().ok();

    let (mut entries, mut discovered_dirs, mut live_projects) = (Vec::new(), Vec::new(), HashMap::new());
    for root in &roots {
        let Ok(rd) = fs::read_dir(root) else {
            let ws_name = Path::new(root).file_name().and_then(|n| n.to_str()).unwrap_or("workshop");
            entries.push(scan_entry(ws_name, root.clone(), "failed", format!("无法读取创意工坊目录：{root}"), 0, clean_path_str(Path::new(root))));
            continue;
        };
        for entry in rd.flatten() {
            if is_cancelled(cancel) { break; }
            let p = entry.path();
            if !p.is_dir() { continue; }
            let Some(ws_id) = p.file_name().and_then(|n| n.to_str()).map(ToString::to_string) else { continue };
            if ws_id.is_empty() || !ws_id.bytes().all(|b| b.is_ascii_digit()) { continue; }
            let p_str = clean_path_str(&p);
            let key = canonical_path_key(&p_str);
            live_projects.insert(key.clone(), (ws_id.clone(), p_str.clone()));
            discovered_dirs.push((ws_id, p_str, key));
        }
    }
    let discovered_projects = discovered_dirs.len();

    let acf_times = load_steam_workshop_subscribed_times(&roots);

    // Parallel warm-cache validation (never runs sync ffprobe here).
    let scenes_prefix = canonical_path_key(&cache_root().join("scenes").to_string_lossy());
    enum DirOutcome {
        Reused { items: Vec<(WallpaperItem, Option<String>, bool, bool)>, entry: WallpaperScanEntry, dirty: bool },
        Pending(String, String, String),
    }
    let dir_outcomes: Vec<DirOutcome> = run_in_pool(pool.as_ref(), || {
        discovered_dirs.into_par_iter().map(|(ws_id, p_str, key)| {
            if force_rescan || is_cancelled(cancel) { return DirOutcome::Pending(ws_id, p_str, key); }
            let Some(cached) = cached_map.get(&key) else { return DirOutcome::Pending(ws_id, p_str, key) };
            if !can_reuse_cached(cached, &ws_id, &p_str, &scenes_prefix) { return DirOutcome::Pending(ws_id, p_str, key); }
            let resolved_sub_ts = resolve_subscribed_at(Path::new(&p_str), acf_times.get(&ws_id).copied());
            let (mut dirty, mut out_items) = (false, Vec::with_capacity(cached.items.len()));
            for (item_idx, orig_it) in cached.items.iter().enumerate() {
                let mut it = orig_it.clone();
                if resolved_sub_ts > 0 && it.subscribed_at != resolved_sub_ts {
                    it.subscribed_at = resolved_sub_ts;
                    dirty = true;
                }
                let mkey = item_media_cache_key(&it, &p_str, item_idx);
                let src_p = Path::new(&it.source_path);
                let mut needs_media_upgrade = false;
                if it.item_type == "image" {
                    let p_low = it.preview_path.to_ascii_lowercase();
                    let valid_preview = (p_low.ends_with("-img-thumb-v3.jpg")
                        || (p_low.contains("scene-live-posters") && p_low.ends_with("-v2.jpg")))
                        && Path::new(&it.preview_path).is_file();
                    if !valid_preview {
                        if let Some(ex) = existing_image_thumbnail_path(src_p, &mkey) { it.preview_path = ex; }
                        else { it.preview_path = it.source_path.clone(); needs_media_upgrade = true; }
                        it.has_preview = true;
                        dirty = true;
                    }
                } else if it.item_type == "video" {
                    if it.preview_video_path.as_deref().is_some_and(|vp| is_legacy_square_path(vp) || !Path::new(vp).is_file()) {
                        it.preview_video_path = None; dirty = true;
                    }
                    if is_legacy_square_path(&it.preview_path) || !Path::new(&it.preview_path).is_file() {
                        it.preview_path.clear(); it.has_preview = false; dirty = true;
                    }
                    if !it.preview_path.to_ascii_lowercase().ends_with("-aspect-v4.jpg") {
                        if let Some(ex) = existing_video_preview_path(src_p, &mkey) { it.preview_path = ex; it.has_preview = true; dirty = true; }
                        else if has_ffmpeg { needs_media_upgrade = true; }
                    }
                    if !it.preview_video_path.as_deref().is_some_and(|vp| vp.to_ascii_lowercase().ends_with("-aspect-v2.mp4") && Path::new(vp).is_file()) {
                        if let Some(clip) = existing_video_preview_clip_path(src_p, &mkey) { it.preview_video_path = Some(clip); dirty = true; }
                        else if has_ffmpeg { needs_media_upgrade = true; }
                    }
                }
                let needs_audio = it.item_type == "video" && it.audio_paths.is_none();
                let needs_profile = it.color_bucket.is_none() || it.visual_fingerprint.is_none();
                out_items.push((it, (needs_media_upgrade || needs_audio).then_some(mkey), needs_audio, needs_profile));
            }
            let mut reused_entry = cached.entry.clone();
            reused_entry.state = if reused_entry.state == "warning" { "warning".into() } else { "success".into() };
            reused_entry.message = "已复用上次解析结果".into();
            reused_entry.item_count = cached.items.len();
            if reused_entry.workshop_directory.is_empty() { reused_entry.workshop_directory = p_str; }
            DirOutcome::Reused { items: out_items, entry: reused_entry, dirty }
        }).collect()
    });

    let (mut items, mut pending, mut upgrade_media_indices, mut backfill_indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut reused_batch_buf, mut catalog_dirty) = (Vec::with_capacity(200), false);
    for outcome in dir_outcomes {
        match outcome {
            DirOutcome::Pending(ws_id, p_str, key) => pending.push((ws_id, p_str, key)),
            DirOutcome::Reused { items: reused, entry, dirty } => {
                catalog_dirty |= dirty;
                if !is_cancelled(cancel) {
                    for (it, upgrade_key, needs_audio, needs_profile) in reused {
                        let idx = items.len();
                        if let Some(mkey) = upgrade_key { upgrade_media_indices.push((idx, mkey, needs_audio)); }
                        if needs_profile { backfill_indices.push(idx); }
                        items.push(it.clone());
                        reused_batch_buf.push(it);
                    }
                    if reused_batch_buf.len() >= 200 { on_batch(&reused_batch_buf); reused_batch_buf.clear(); }
                }
                entries.push(entry);
            }
        }
    }
    if !reused_batch_buf.is_empty() && !is_cancelled(cancel) { on_batch(&reused_batch_buf); }

    // Stage 1: Upgrade thumbnails / preview clips / unprobed video audio in parallel.
    if !upgrade_media_indices.is_empty() && !is_cancelled(cancel) {
        let total = upgrade_media_indices.len();
        on_progress(ScanProgressInfo { message: &format!("正在优化新版等比缩略图 (0 / {total})…"), phase: "scan", current: 0, total });
        let (gate, batch_buf) = (ProgressGate::new(total, "scan"), Mutex::new(Vec::with_capacity(8)));
        let snaps: Vec<_> = upgrade_media_indices.into_iter().map(|(i, k, a)| (i, items[i].clone(), k, a)).collect();
        let upgraded: Vec<(usize, WallpaperItem)> = run_in_pool(pool.as_ref(), || {
            snaps.into_par_iter().filter_map(|(idx, mut it, mkey, needs_audio)| {
                if is_cancelled(cancel) { return None; }
                crate::pkg::ensure_wallpaper_materialized(&it);
                let src_p = Path::new(&it.source_path);
                let mut changed = false;
                if it.item_type == "image" {
                    if let Some((thumb, img_opt)) = create_image_thumbnail_with_image_cancellable(src_p, &mkey, ffmpeg_path.as_deref(), cancel) {
                        it.preview_path = thumb; it.has_preview = true;
                        if img_opt.is_some() { enrich_item_visual_profile(&mut it, img_opt.as_ref()); }
                        changed = true;
                    }
                } else if it.item_type == "video" {
                    if !it.preview_path.to_ascii_lowercase().ends_with("-aspect-v4.jpg")
                        && let Some(gp) = try_create_video_preview_cancellable(src_p, &mkey, ffmpeg_path.as_deref(), use_hw_decode, cancel)
                    {
                        it.preview_path = gp; it.has_preview = true; changed = true;
                    }
                    if !it.preview_video_path.as_deref().is_some_and(|vp| vp.to_ascii_lowercase().ends_with("-aspect-v2.mp4"))
                        && let Some(clip) = try_create_video_preview_clip_cancellable(src_p, &mkey, ffmpeg_path.as_deref(), use_hw_decode, cancel)
                    {
                        it.preview_video_path = Some(clip); changed = true;
                    }
                    if needs_audio && src_p.is_file()
                        && let Some(ap) = audio_from_probe(video_has_audio_stream_opt_cancellable(src_p, ffprobe_path.as_deref(), cancel), &it.source_path)
                    {
                        it.audio_paths = Some(ap); changed = true;
                    }
                }
                if changed { push_batch_item(&batch_buf, std::slice::from_ref(&it), 6, cancel, &on_batch); }
                gate.tick("正在优化新版等比缩略图", &on_progress);
                Some((idx, it))
            }).collect()
        });
        flush_batch_buf(&batch_buf, cancel, &on_batch);
        if !is_cancelled(cancel) && !upgraded.is_empty() {
            catalog_dirty = true;
            for (idx, it) in upgraded { items[idx] = it; }
        }
    }

    // Stage 2: Backfill missing color spectrum & visual fingerprints.
    backfill_indices.retain(|&idx| items[idx].color_bucket.is_none() || items[idx].visual_fingerprint.is_none());
    if !backfill_indices.is_empty() && !is_cancelled(cancel) {
        let total = backfill_indices.len();
        on_progress(ScanProgressInfo { message: &format!("正在构建色彩光谱与视觉指纹 (0 / {total})…"), phase: "color-index", current: 0, total });
        let gate = ProgressGate::new(total, "color-index");
        let snaps: Vec<_> = backfill_indices.iter().map(|&idx| (idx, items[idx].clone())).collect();
        let enriched: Vec<(usize, WallpaperItem)> = run_in_pool(pool.as_ref(), || {
            snaps.into_par_iter().filter_map(|(idx, mut it)| {
                if is_cancelled(cancel) { return None; }
                if !Path::new(&it.preview_path).is_file() && !Path::new(&it.source_path).is_file() { crate::pkg::ensure_wallpaper_materialized(&it); }
                enrich_item_visual_profile(&mut it, None);
                gate.tick("正在构建色彩光谱与视觉指纹", &on_progress);
                Some((idx, it))
            }).collect()
        });
        if !is_cancelled(cancel) && !enriched.is_empty() {
            catalog_dirty = true;
            let mut updated_batch = Vec::with_capacity(enriched.len());
            for (idx, it) in enriched { items[idx] = it.clone(); updated_batch.push(it); }
            for chunk in updated_batch.chunks(200) { on_batch(chunk); }
        }
    }

    // Stage 3: Parse newly added / modified projects in parallel.
    let mut freshly_parsed_ids: HashSet<String> = HashSet::new();
    if !pending.is_empty() && !is_cancelled(cancel) {
        let total = pending.len();
        on_progress(ScanProgressInfo { message: &format!("正在解析壁纸 (0 / {total})…"), phase: "scan", current: 0, total });
        let (gate, batch_buf) = (ProgressGate::new(total, "scan"), Mutex::new(Vec::with_capacity(24)));
        let outcomes: Vec<_> = run_in_pool(pool.as_ref(), || {
            pending.par_iter().filter_map(|(ws_id, proj_dir, _)| {
                if is_cancelled(cancel) { return None; }
                let (mut parsed_items, entry) = try_read_project(ws_id, Path::new(proj_dir), parse_scenes, ffmpeg_path.as_deref(), ffprobe_path.as_deref(), use_hw_decode, cancel);
                if is_cancelled(cancel) { return None; }
                let resolved_sub_ts = resolve_subscribed_at(Path::new(proj_dir), acf_times.get(ws_id).copied());
                if resolved_sub_ts > 0 {
                    for it in &mut parsed_items { it.subscribed_at = resolved_sub_ts; }
                }
                push_batch_item(&batch_buf, &parsed_items, 4, cancel, &on_batch);
                let done = gate.tick("正在解析壁纸", &on_progress);
                if !cfg!(test) && done.is_multiple_of(24) { crate::pkg::maybe_prune_scenes_cache_budget(Some(ws_id), false); }
                Some((ws_id.clone(), parsed_items, entry))
            }).collect()
        });
        flush_batch_buf(&batch_buf, cancel, &on_batch);
        for (ws_id, parsed_items, entry) in outcomes {
            if !parsed_items.is_empty() && matches!(entry.state.as_str(), "success" | "warning") { freshly_parsed_ids.insert(ws_id); }
            items.extend(parsed_items);
            entries.push(entry);
        }
        catalog_dirty = true;
    }

    if !is_cancelled(cancel) && fetch_online_titles && !freshly_parsed_ids.is_empty() && !items.is_empty() {
        let official = get_official_titles(&freshly_parsed_ids.iter().cloned().collect::<Vec<_>>(), true);
        for item in &mut items {
            if freshly_parsed_ids.contains(&item.workshop_id)
                && let Some(t) = official.get(&item.workshop_id).map(|s| s.trim()).filter(|s| !s.is_empty())
                && item.title != t
            {
                item.title = t.to_string();
                catalog_dirty = true;
            }
        }
    }

    let mut title_by_dir: HashMap<String, String> = HashMap::with_capacity(items.len());
    for item in &items { title_by_dir.entry(canonical_path_key(&item.workshop_directory)).or_insert_with(|| item.title.clone()); }
    for entry in &mut entries {
        if let Some(t) = title_by_dir.get(&canonical_path_key(&entry.workshop_directory)) { entry.title = t.clone(); }
    }

    items.sort_by_cached_key(|w| {
        let bucket = parse_resolution_dims(w.resolution.as_deref())
            .map_or(if w.item_type == "video" { 36 } else { 20 }, |(pw, ph)| ((pw as f64 / ph as f64) * 20.0).round() as i32);
        (std::cmp::Reverse(bucket), w.title.to_lowercase(), w.id.clone())
    });
    entries.sort_by_cached_key(|e| (match e.state.as_str() { "failed" => 0u8, "warning" => 1, _ => 2 }, e.title.to_lowercase()));

    let successful = entries.iter().filter(|e| matches!(e.state.as_str(), "success" | "warning")).count();
    let failed = entries.iter().filter(|e| e.state == "failed").count();
    let skipped = entries.iter().filter(|e| e.state == "skipped").count();
    let report = WallpaperScanReport { discovered_projects, successful_projects: successful, failed_projects: failed, skipped_projects: skipped, entries: entries.clone() };

    let removed_cached = cached_map.len() != live_projects.len() || cached_map.keys().any(|k| !live_projects.contains_key(k));
    if !is_cancelled(cancel) && (catalog_dirty || removed_cached) { try_save_catalog(&items, &entries, &live_projects, &catalog_path); }
    if !is_cancelled(cancel) && !cfg!(test) {
        let live_ws_ids: HashSet<String> = live_projects.values().map(|(id, _)| id.clone()).collect();
        std::thread::spawn(move || crate::pkg::prune_stale_cache_entries(&live_ws_ids));
    }
    WallpaperScanResult { items, report }
}

pub fn scan_single_imported_dir(project_dir: &Path, use_hw_decode: bool) -> Vec<WallpaperItem> {
    let Some(ws_id) = project_dir.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
    let (ffmpeg, ffprobe) = (find_executable("ffmpeg.exe"), find_executable("ffprobe.exe"));
    let (mut parsed_items, _) = try_read_project(ws_id, project_dir, true, ffmpeg.as_deref(), ffprobe.as_deref(), use_hw_decode, None);
    for item in &mut parsed_items { enrich_item_visual_profile(item, None); }
    parsed_items
}

struct ProjectDirScan {
    folder_size: i64, preview_path: Option<PathBuf>, top_primary_media: Option<PathBuf>,
    loose_audio: Vec<String>, nested_videos: Vec<(u64, PathBuf)>, nested_images: Vec<(u64, PathBuf)>,
}

/// Single-pass directory walk collecting folder size, preview, top-level media, loose audio, and nested candidates.
fn scan_project_dir_once(project_dir: &Path) -> ProjectDirScan {
    let (mut folder_size, mut previews, mut top_best): (u64, Vec<PathBuf>, Option<(u64, PathBuf)>) = (0, Vec::new(), None);
    let (mut audio_list, mut nested_videos, mut nested_images) = (Vec::new(), Vec::new(), Vec::new());
    let mut stack = vec![(project_dir.to_path_buf(), 0u32)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else { continue };
            if is_metadata_reparse(&meta) { continue; }
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
            let lower = name.to_ascii_lowercase();
            if meta.is_dir() {
                if depth < 12 && !matches!(lower.as_str(), "node_modules" | "__macosx") { stack.push((p, depth + 1)); }
                continue;
            }
            if !meta.is_file() { continue; }
            let len = meta.len();
            folder_size = folder_size.saturating_add(len);
            let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
            if depth == 0 && lower.starts_with("preview.") && matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif") {
                if let Some(resolved) = resolve_existing_file(project_dir, name) { previews.push(resolved); }
                continue;
            }
            if matches!(ext.as_str(), "mp3" | "ogg" | "wav" | "flac" | "m4a") && len >= 64 * 1024 {
                audio_list.push((len, clean_path_str(&p)));
            }
            if depth == 0 && !lower.starts_with("preview.") && is_recognized_media_path(&p) && top_best.as_ref().is_none_or(|b| len > b.0) {
                top_best = Some((len, PathBuf::from(clean_path_str(&p))));
            }
            if depth <= 4 && !lower.starts_with('.') {
                if matches!(ext.as_str(), "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "wmv" | "flv" | "mpeg" | "mpg") && len >= 64 * 1024 {
                    nested_videos.push((len, PathBuf::from(clean_path_str(&p))));
                } else if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "avif") && len >= 16 * 1024 {
                    nested_images.push((len, PathBuf::from(clean_path_str(&p))));
                }
            }
        }
    }
    previews.sort_by_key(|a| a.to_string_lossy().to_ascii_lowercase());
    audio_list.sort_by_key(|(len, _)| std::cmp::Reverse(*len));
    ProjectDirScan {
        folder_size: folder_size as i64, preview_path: previews.into_iter().next(), top_primary_media: top_best.map(|(_, p)| p),
        loose_audio: audio_list.into_iter().take(6).map(|(_, p)| p).collect(), nested_videos, nested_images,
    }
}

fn select_nested_media(scan: &ProjectDirScan) -> Option<(&'static str, Vec<PathBuf>)> {
    if !scan.nested_videos.is_empty() {
        let mut vids: Vec<_> = scan.nested_videos.iter().filter(|(_, p)| detect_media_type(p) == Some("video")).cloned().collect();
        if !vids.is_empty() {
            vids.sort_by_cached_key(|(len, p)| (std::cmp::Reverse(*len), p.to_string_lossy().to_ascii_lowercase()));
            return Some(("video", vids.into_iter().take(6).map(|(_, p)| p).collect()));
        }
    }
    let mut imgs: Vec<_> = scan.nested_images.iter().filter_map(|(len, p)| {
        if detect_media_type(p) != Some("image") { return None; }
        let (w, h) = image::image_dimensions(p).unwrap_or((0, 0));
        let (max_e, min_e) = (w.max(h), w.min(h));
        (!is_likely_ui_chrome_asset(p, max_e) && ((max_e >= 640 && min_e >= 360) || (w == 0 && *len >= 128 * 1024)))
            .then(|| ((w as u64) * (h as u64), *len, p.clone()))
    }).collect();
    if imgs.is_empty() { return None; }
    imgs.sort_by_cached_key(|(area, len, p)| (std::cmp::Reverse(*area), std::cmp::Reverse(*len), p.to_string_lossy().to_ascii_lowercase()));
    let best_area = imgs[0].0;
    let kept: Vec<PathBuf> = imgs.into_iter()
        .filter(|(area, _, _)| best_area == 0 || area.saturating_mul(100) >= best_area.saturating_mul(35))
        .take(12).map(|(_, _, p)| p).collect();
    (!kept.is_empty()).then_some(("image", kept))
}

fn try_read_project(
    workshop_id: &str, project_dir: &Path, parse_scenes: bool, ffmpeg: Option<&Path>, ffprobe: Option<&Path>,
    use_hw_decode: bool, cancel: Option<&AtomicBool>,
) -> (Vec<WallpaperItem>, WallpaperScanEntry) {
    let (dir_str, fallback_title) = (clean_path_str(project_dir), format!("创意工坊项目 {workshop_id}"));
    let project_file = project_dir.join("project.json");
    if !project_file.is_file() { return (Vec::new(), scan_entry(workshop_id, fallback_title, "failed", "缺少 project.json", 0, dir_str)); }
    let Ok(bytes) = fs::read(&project_file) else { return (Vec::new(), scan_entry(workshop_id, fallback_title, "failed", "读取 project.json 失败", 0, dir_str)) };
    let Ok(root) = serde_json::from_slice::<Value>(&bytes) else { return (Vec::new(), scan_entry(workshop_id, fallback_title, "failed", "project.json JSON 格式损坏", 0, dir_str)) };

    let original_type = root.get("type").and_then(Value::as_str).map(str::to_ascii_lowercase).unwrap_or_else(|| "unknown".into());
    let title = root.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(ToString::to_string).unwrap_or(fallback_title);

    let dir_scan = scan_project_dir_once(project_dir);
    let initial_source = root.get("file").and_then(Value::as_str).and_then(|rel| resolve_existing_file(project_dir, rel))
        .or_else(|| (original_type == "scene").then(|| resolve_existing_file(project_dir, "scene.pkg")).flatten())
        .or_else(|| dir_scan.top_primary_media.clone());
    let initial_detected = initial_source.as_deref().and_then(detect_media_type);
    let is_scene = initial_detected.is_none() && initial_source.as_deref().is_some_and(|src| {
        original_type == "scene" || src.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pkg"))
    });

    if is_scene {
        let Some(source_path) = initial_source else { return (Vec::new(), scan_entry(workshop_id, title, "failed", "没有找到可解析的场景包文件", 0, dir_str)) };
        if !parse_scenes { return (Vec::new(), scan_entry(workshop_id, title, "skipped", "场景解析已跳过", 0, dir_str)); }
        let assets = extract_scene_assets_cancellable(workshop_id, &source_path, dir_scan.preview_path.as_deref().unwrap_or(&source_path), ffmpeg, ffprobe, use_hw_decode, cancel);
        if assets.is_empty() { return (Vec::new(), scan_entry(workshop_id, title, "skipped", "场景包含过多图层或没有可确定的主画面，未强行猜测", 0, dir_str)); }

        let (count, mut resolved_items, mut gen_scene_preview) = (assets.len(), Vec::with_capacity(assets.len()), false);
        let is_inspectable_scene = has_inspectable_2d_scene(&dir_str);
        for (index, mut asset) in assets.into_iter().enumerate() {
            let verified_type = detect_media_type(Path::new(&asset.source_path)).map(ToString::to_string).unwrap_or_else(|| asset.media_type.clone());
            asset.media_type = verified_type.clone();
            let (mut has_prev, mut preloaded_img) = (is_image_preview(Path::new(&asset.preview_path)), None);
            if verified_type == "video" {
                let key = format!("{workshop_id}-scene-video-{}", index + 1);
                if asset.preview_path.to_ascii_lowercase().ends_with("-aspect-v4.jpg") {
                    gen_scene_preview = true;
                } else if let Some(gp) = try_create_video_preview_cancellable(Path::new(&asset.source_path), &key, ffmpeg, use_hw_decode, cancel) {
                    asset.preview_path = gp; has_prev = true; gen_scene_preview = true;
                }
                if asset.preview_video_path.as_deref().is_none_or(str::is_empty) {
                    asset.preview_video_path = try_create_video_preview_clip_cancellable(Path::new(&asset.source_path), &key, ffmpeg, use_hw_decode, cancel);
                }
            } else if verified_type == "image" {
                if let Some(live_poster) = crate::live_scene::existing_scene_live_poster(workshop_id, project_dir) {
                    asset.preview_path = live_poster; has_prev = true;
                } else {
                    let usable_wp = is_inspectable_scene.then_some(dir_scan.preview_path.as_deref()).flatten().filter(|p| {
                        !p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("gif"))
                            && is_image_preview(p) && { let (pw, ph) = crate::media::read_image_dimensions(p); pw >= 640 && ph >= 360 }
                    });
                    let (thumb_src, thumb_key) = match usable_wp {
                        Some(p) => (p, format!("{workshop_id}-scene-cover-{}", index + 1)),
                        None => (Path::new(&asset.source_path), format!("{workshop_id}-scene-img-{}", index + 1)),
                    };
                    if let Some((thumb, img_opt)) = create_image_thumbnail_with_image_cancellable(thumb_src, &thumb_key, ffmpeg, cancel) {
                        asset.preview_path = thumb; has_prev = true; preloaded_img = img_opt;
                    }
                }
            }
            let mut merged_audio = merge_audio_paths(asset.audio_paths.take(), &dir_scan.loose_audio);
            if merged_audio.is_none() && verified_type == "video" {
                merged_audio = audio_from_probe(video_has_audio_stream_opt_cancellable(Path::new(&asset.source_path), ffprobe, cancel), &asset.source_path);
            }
            resolved_items.push(to_wallpaper_item(workshop_id, &title, &original_type, project_dir, asset, count, index, has_prev, dir_scan.folder_size, merged_audio, preloaded_img.as_ref()));
        }
        let msg = if dir_scan.preview_path.is_none() { "已从场景包解析原始媒体；项目本身没有预览图" }
            else if gen_scene_preview { "已从场景包解析原始媒体，并从原视频生成清晰首帧预览" }
            else { "已从场景包解析原始媒体" };
        return (resolved_items, scan_entry(workshop_id, title, "success", msg, count, dir_str));
    }

    let mut nested_assets: Option<Vec<String>> = None;
    let (source_path, effective_type) = match (initial_source, initial_detected) {
        (Some(src), Some(kind)) => (src, kind),
        (fallback_src, _) => if let Some((kind, assets)) = select_nested_media(&dir_scan) {
            let first = assets[0].clone();
            nested_assets = Some(assets.iter().map(|p| clean_path_str(p)).collect());
            (first, kind)
        } else {
            let msg = if fallback_src.is_some() { "原文件不是可识别的图片或视频（可能是纯脚本/网页/程序壁纸）" } else { "没有找到可解析的原图、原视频或场景包" };
            return (Vec::new(), scan_entry(workshop_id, title, "failed", msg, 0, dir_str));
        },
    };

    let (media_info, probed_audio) = probe_media_full_cancellable(&source_path, ffprobe, cancel);
    let (src_str, mut gen_video_preview, mut preloaded_img) = (clean_path_str(&source_path), false, None);
    let resolved_preview = if effective_type == "image" {
        if let Some((thumb, img_opt)) = create_image_thumbnail_with_image_cancellable(&source_path, &format!("{workshop_id}-direct-img"), ffmpeg, cancel) {
            preloaded_img = img_opt; Some(thumb)
        } else { Some(src_str.clone()) }
    } else if let Some(gp) = try_create_video_preview_cancellable(&source_path, &format!("{workshop_id}-direct-video"), ffmpeg, use_hw_decode, cancel) {
        gen_video_preview = true; Some(gp)
    } else {
        dir_scan.preview_path.as_ref().filter(|p| is_image_preview(p)).map(|p| clean_path_str(p))
    };
    let has_preview = effective_type == "image" || resolved_preview.is_some();
    let final_preview = resolved_preview.unwrap_or_else(|| src_str.clone());
    let preview_clip = (effective_type == "video")
        .then(|| try_create_video_preview_clip_cancellable(&source_path, &format!("{workshop_id}-direct-video"), ffmpeg, use_hw_decode, cancel))
        .flatten();
    let mut audio_paths = merge_audio_paths(None, &dir_scan.loose_audio);
    if audio_paths.is_none() && effective_type == "video" {
        let detected = probed_audio.or_else(|| video_has_audio_stream_opt_cancellable(&source_path, ffprobe, cancel));
        audio_paths = audio_from_probe(detected, &src_str);
    }
    let asset_paths_list = nested_assets.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| vec![src_str.clone()]);
    let item = to_wallpaper_item(
        workshop_id, &title, &original_type, project_dir,
        ResolvedMediaAsset { media_type: effective_type.into(), source_path: src_str, preview_path: final_preview, media_info, asset_paths: asset_paths_list, preview_video_path: preview_clip, audio_paths: None },
        1, 0, has_preview, dir_scan.folder_size, audio_paths, preloaded_img.as_ref(),
    );

    let mut notes = Vec::new();
    if nested_assets.is_some() { notes.push("已从子目录提取组件/模板中的原始媒体".to_string()); }
    if matches!(original_type.as_str(), "image" | "video") && !original_type.eq_ignore_ascii_case(effective_type) {
        notes.push(format!("资料写的是{}，实际文件是{}，已自动纠正", if original_type == "video" { "视频" } else { "图片" }, if effective_type == "video" { "视频" } else { "图片" }));
    }
    if dir_scan.preview_path.is_none() {
        notes.push(if gen_video_preview { "没有 preview 文件，已从原视频生成本地首帧预览" } else { "没有 preview 文件，已保留原始媒体" }.into());
    } else if gen_video_preview {
        notes.push("已从原视频生成清晰首帧预览".into());
    }
    let (state, msg) = if notes.is_empty() { ("success", "解析成功".to_string()) } else { ("warning", notes.join("；")) };
    (vec![item], scan_entry(workshop_id, title, state, msg, 1, dir_str))
}

#[allow(clippy::too_many_arguments)]
fn to_wallpaper_item(
    workshop_id: &str, title: &str, original_type: &str, project_dir: &Path, asset: ResolvedMediaAsset,
    asset_count: usize, index: usize, has_preview: bool, folder_size: i64, audio_paths: Option<Vec<String>>, preloaded_img: Option<&DynamicImage>,
) -> WallpaperItem {
    let id = if asset_count == 1 { workshop_id.to_string() } else { format!("{workshop_id}:{}:{}", asset.media_type, index + 1) };
    let mut item = WallpaperItem {
        id, workshop_id: workshop_id.into(), title: title.into(), item_type: asset.media_type,
        preview_path: strip_verbatim_prefix(&asset.preview_path), source_path: strip_verbatim_prefix(&asset.source_path),
        workshop_directory: clean_path_str(project_dir), original_type: original_type.into(),
        resolution: asset.media_info.resolution(), duration: asset.media_info.duration_seconds.map(format_duration),
        file_size: asset.media_info.file_size,
        asset_paths: Some(asset.asset_paths.into_iter().map(|s| strip_verbatim_prefix(&s)).collect()),
        has_preview, preview_video_path: asset.preview_video_path.as_deref().map(strip_verbatim_prefix), folder_size,
        audio_paths: audio_paths.map(|v| v.into_iter().map(|s| strip_verbatim_prefix(&s)).collect()),
        color_bucket: None, visual_fingerprint: None,
        subscribed_at: resolve_subscribed_at(project_dir, None),
    };
    enrich_item_visual_profile(&mut item, preloaded_img);
    item
}

const MIN_VALID_SUBSCRIBED_TS: u64 = 1_262_304_000;

fn parse_acf_quoted_tokens(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            i = start;
            while i < bytes.len() && bytes[i] != b'"' { i += 1; }
            if i < bytes.len() { out.push(&line[start..i]); }
        }
        i += 1;
    }
    out
}

fn parse_steam_workshop_acf_text(text: &str) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    let mut depth: usize = 0;
    let mut pending_key: Option<String> = None;
    let mut details_depth: Option<usize> = None;
    let mut current_ws_id: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") { continue; }
        if line == "{" {
            depth += 1;
            if let Some(k) = pending_key.take() {
                if details_depth.is_none() && k.eq_ignore_ascii_case("WorkshopItemDetails") {
                    details_depth = Some(depth);
                } else if details_depth.is_some_and(|d| depth == d + 1) && k.bytes().all(|b| b.is_ascii_digit()) {
                    current_ws_id = Some(k);
                }
            }
            continue;
        }
        if line == "}" {
            if details_depth.is_some_and(|d| depth == d + 1) { current_ws_id = None; }
            if details_depth == Some(depth) { details_depth = None; current_ws_id = None; }
            depth = depth.saturating_sub(1);
            pending_key = None;
            continue;
        }
        let tokens = parse_acf_quoted_tokens(line);
        if tokens.len() == 1 {
            pending_key = Some(tokens[0].to_string());
        } else if tokens.len() >= 2 {
            pending_key = None;
            if let Some(ws_id) = current_ws_id.as_deref()
                && tokens[0].eq_ignore_ascii_case("timetouched")
                && let Ok(ts) = tokens[1].parse::<u64>()
                && ts >= MIN_VALID_SUBSCRIBED_TS
            {
                out.entry(ws_id.to_string()).and_modify(|prev: &mut u64| *prev = (*prev).min(ts)).or_insert(ts);
            }
        }
    }
    out
}

fn load_steam_workshop_subscribed_times(roots: &[String]) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    let mut seen_acf = HashSet::new();
    for root in roots {
        let Some(acf_path) = Path::new(root).parent().and_then(Path::parent).map(|p| p.join("appworkshop_431960.acf")) else { continue };
        let key = canonical_path_key(&acf_path.to_string_lossy());
        if key.is_empty() || !seen_acf.insert(key) { continue; }
        if let Ok(text) = fs::read_to_string(&acf_path) {
            for (ws_id, ts) in parse_steam_workshop_acf_text(&text) {
                out.entry(ws_id).and_modify(|prev: &mut u64| *prev = (*prev).min(ts)).or_insert(ts);
            }
        }
    }
    out
}

/// Parses all workshop IDs currently tracked by Steam (`WorkshopItemsInstalled` + `WorkshopItemDetails`).
pub fn parse_steam_workshop_tracked_ids(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut depth: usize = 0;
    let mut pending_key: Option<String> = None;
    let mut section_depth: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") { continue; }
        if line == "{" {
            depth += 1;
            if let Some(key) = pending_key.take() {
                if section_depth.is_none()
                    && (key.eq_ignore_ascii_case("WorkshopItemsInstalled") || key.eq_ignore_ascii_case("WorkshopItemDetails"))
                {
                    section_depth = Some(depth);
                } else if section_depth.is_some_and(|sd| depth == sd + 1)
                    && !key.is_empty()
                    && key.bytes().all(|b| b.is_ascii_digit())
                {
                    out.insert(key);
                }
            }
            continue;
        }
        if line == "}" {
            if section_depth == Some(depth) { section_depth = None; }
            depth = depth.saturating_sub(1);
            pending_key = None;
            continue;
        }
        let tokens = parse_acf_quoted_tokens(line);
        if tokens.len() == 1 {
            pending_key = Some(tokens[0].to_string());
        } else {
            pending_key = None;
        }
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZombieWorkshopFolder {
    pub workshop_id: String,
    pub title: String,
    pub directory: String,
    pub size_bytes: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DelistedWallpaperAlert {
    pub id: String,
    pub workshop_id: String,
    pub title: String,
    pub directory: String,
    pub size_bytes: i64,
    pub is_archived: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopHealthReport {
    pub acf_found: bool,
    pub zombies: Vec<ZombieWorkshopFolder>,
    pub zombie_total_bytes: i64,
    pub delisted: Vec<DelistedWallpaperAlert>,
    pub online_checked: bool,
    pub online_note: String,
}

fn read_project_json_title(dir: &Path) -> Option<String> {
    let raw = fs::read(dir.join("project.json")).ok()?;
    let val: Value = serde_json::from_slice(&raw).ok()?;
    val.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(ToString::to_string)
}

pub fn inspect_workshop_health(
    workshop_roots: &[String],
    current_wallpapers: &[WallpaperItem],
    export_dir: &str,
    check_steam_online: bool,
) -> WorkshopHealthReport {
    let mut acf_found = false;
    let mut zombies = Vec::new();
    let mut seen_zombie_dirs = HashSet::new();

    for root in workshop_roots {
        let root_path = Path::new(root);
        let is_steam_431960 = root_path.file_name().and_then(|n| n.to_str()) == Some("431960");
        if !is_steam_431960 || !root_path.is_dir() { continue; }
        let Some(acf_path) = root_path.parent().and_then(Path::parent).map(|p| p.join("appworkshop_431960.acf")) else { continue };
        let Ok(acf_text) = fs::read_to_string(&acf_path) else { continue };
        let tracked = parse_steam_workshop_tracked_ids(&acf_text);
        if tracked.is_empty() { continue; }
        acf_found = true;

        let Ok(entries) = fs::read_dir(root_path) else { continue };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() { continue; }
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) { continue; }
            if name.starts_with("99") && name.len() >= 15 { continue; }
            if tracked.contains(name) { continue; }
            let key = canonical_path_key(&p.to_string_lossy());
            if key.is_empty() || !seen_zombie_dirs.insert(key) { continue; }
            let size_bytes = crate::settings::calculate_directory_bytes(&p) as i64;
            let title = read_project_json_title(&p).unwrap_or_else(|| format!("残留目录 #{name}"));
            zombies.push(ZombieWorkshopFolder {
                workshop_id: name.to_string(),
                title,
                directory: strip_verbatim_prefix(&p.to_string_lossy()),
                size_bytes,
                reason: "已在 Steam 退订，但本地工坊目录未被自动清理".into(),
            });
        }
    }
    zombies.sort_by_key(|a| std::cmp::Reverse(a.size_bytes));
    let zombie_total_bytes: i64 = zombies.iter().map(|z| z.size_bytes).sum();

    let hint_ws_dir = current_wallpapers.iter().find(|w| !w.workshop_directory.trim().is_empty()).map(|w| w.workshop_directory.as_str());
    let archived_ids = crate::actions::collect_archived_workshop_ids(hint_ws_dir, export_dir);

    let mut by_ws: HashMap<String, &WallpaperItem> = HashMap::new();
    for item in current_wallpapers {
        let wid = item.workshop_id.as_str();
        if wid.is_empty() || !wid.bytes().all(|b| b.is_ascii_digit()) { continue; }
        if wid.starts_with("99") && wid.len() >= 15 { continue; }
        by_ws.entry(wid.to_string()).or_insert(item);
    }

    let mut delisted = Vec::new();
    let mut online_checked = false;
    let mut online_note = String::new();

    if check_steam_online && !by_ws.is_empty() {
        let ws_ids: Vec<String> = by_ws.keys().cloned().collect();
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(6)).timeout_read(Duration::from_secs(10)).build();
        let mut any_ok = false;
        let mut any_err = false;
        for chunk in ws_ids.chunks(100) {
            let mut form: Vec<(String, String)> = Vec::with_capacity(1 + chunk.len());
            form.push(("itemcount".into(), chunk.len().to_string()));
            for (i, id) in chunk.iter().enumerate() { form.push((format!("publishedfileids[{i}]"), id.clone())); }
            let refs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let Ok(resp) = agent.post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/").send_form(&refs) else {
                any_err = true;
                continue;
            };
            let Ok(doc) = resp.into_json::<Value>() else { any_err = true; continue; };
            let Some(details) = doc.get("response").and_then(|r| r.get("publishedfiledetails")).and_then(Value::as_array) else {
                any_err = true;
                continue;
            };
            any_ok = true;
            for d in details {
                let Some(wid) = d.get("publishedfileid").and_then(Value::as_str) else { continue };
                let result_code = d.get("result").and_then(Value::as_i64).unwrap_or(1);
                let banned = d.get("banned").and_then(Value::as_i64).unwrap_or(0) != 0;
                let visibility = d.get("visibility").and_then(Value::as_i64).unwrap_or(0);
                let reason = if result_code == 9 {
                    Some("作者已从 Steam 创意工坊删除，本地为绝版副本")
                } else if banned {
                    Some("已被 Steam 创意工坊下架封禁，本地为绝版副本")
                } else if result_code != 1 || visibility == 2 {
                    Some("创意工坊页面已设为私密或不可访问，存在随时丢失风险")
                } else {
                    None
                };
                if let Some(reason_str) = reason && let Some(item) = by_ws.get(wid) {
                    delisted.push(DelistedWallpaperAlert {
                        id: item.id.clone(),
                        workshop_id: wid.to_string(),
                        title: item.title.clone(),
                        directory: item.workshop_directory.clone(),
                        size_bytes: item.folder_size.max(item.file_size),
                        is_archived: archived_ids.contains(wid),
                        reason: reason_str.to_string(),
                    });
                }
            }
        }
        online_checked = any_ok;
        if !any_ok && any_err {
            online_note = "连接 Steam 创意工坊接口超时，当前仅显示本地僵尸目录扫描结果。".into();
        } else if any_ok && delisted.is_empty() {
            online_note = format!("已联网核验 {} 项工坊壁纸，暂未发现已下架绝版项。", ws_ids.len());
        } else if any_ok {
            online_note = format!("已联网核验 {} 项工坊壁纸，发现 {} 项已下架/私密绝版壁纸。", ws_ids.len(), delisted.len());
        }
    } else if !check_steam_online {
        online_note = "未启用联网绝版核验，点击「联网核验绝版壁纸」可检测作者已删库壁纸。".into();
    }

    delisted.sort_by(|a, b| a.is_archived.cmp(&b.is_archived).then_with(|| b.size_bytes.cmp(&a.size_bytes)));

    WorkshopHealthReport {
        acf_found,
        zombies,
        zombie_total_bytes,
        delisted,
        online_checked,
        online_note,
    }
}

fn resolve_subscribed_at(project_dir: &Path, acf_ts: Option<u64>) -> u64 {
    let meta = fs::metadata(project_dir).ok();
    let created = meta.as_ref().and_then(|m| m.created().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs()).filter(|&s| s >= MIN_VALID_SUBSCRIBED_TS);
    let modified = meta.as_ref().and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs()).filter(|&s| s >= MIN_VALID_SUBSCRIBED_TS);
    match (created, acf_ts.filter(|&s| s >= MIN_VALID_SUBSCRIBED_TS)) {
        (Some(c), Some(a)) => c.min(a),
        (Some(c), None) => c,
        (None, Some(a)) => a,
        (None, None) => modified.unwrap_or(0),
    }
}

fn format_duration(seconds: f64) -> String {
    let total = seconds.round().max(0.0) as u64;
    let (hrs, mins, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hrs > 0 { format!("{hrs}:{mins:02}:{secs:02}") } else { format!("{mins}:{secs:02}") }
}

fn is_likely_ui_chrome_asset(path: &Path, max_edge: u32) -> bool {
    if max_edge >= 720 { return false; }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    ["icon", "cursor", "thumb", "favicon", "logo", "btn", "button", "checkbox", "slider", "toggle", "switch", "knob", "badge", "arrow"]
        .iter().any(|kw| stem.contains(kw))
}

pub fn resolve_existing_file(root_dir: &Path, relative_path: &str) -> Option<PathBuf> {
    let trimmed = relative_path.trim();
    if trimmed.is_empty() || Path::new(trimmed).is_absolute() { return None; }
    let root_canon = fs::canonicalize(root_dir).ok()?;
    let cand = fs::canonicalize(root_canon.join(trimmed.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR))).ok()?;
    (cand.starts_with(&root_canon) && cand.is_file()).then(|| PathBuf::from(strip_verbatim_prefix(&cand.to_string_lossy())))
}

fn merge_audio_paths(extracted: Option<Vec<String>>, loose: &[String]) -> Option<Vec<String>> {
    let (mut merged, mut seen) = (Vec::new(), HashSet::new());
    for p in extracted.into_iter().flatten().chain(loose.iter().cloned()) {
        if Path::new(&p).is_file() && seen.insert(p.to_ascii_lowercase()) { merged.push(p); }
    }
    (!merged.is_empty()).then_some(merged)
}

fn is_image_preview(p: &Path) -> bool { p.is_file() && detect_media_type(p) == Some("image") }

fn file_sig(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime_ms = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
    Some((meta.len(), mtime_ms))
}

fn is_legacy_square_path(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    l.ends_with("-img-thumb-v2.jpg") || l.ends_with("-square-v3.jpg") || l.ends_with("-480p-v1.mp4")
}

fn item_media_cache_key(it: &WallpaperItem, proj_dir: &str, item_idx: usize) -> String {
    let (proj_norm, src_norm) = (canonical_path_key(proj_dir), canonical_path_key(&it.source_path));
    match (!proj_norm.is_empty() && src_norm.starts_with(&proj_norm), it.item_type.as_str()) {
        (false, "video") => format!("{}-scene-video-{}", it.workshop_id, item_idx + 1),
        (false, _) => format!("{}-scene-img-{}", it.workshop_id, item_idx + 1),
        (true, "video") => format!("{}-direct-video", it.workshop_id),
        (true, _) => format!("{}-direct-img", it.workshop_id),
    }
}

fn can_reuse_cached(cached: &WallpaperScanCacheProject, workshop_id: &str, project_dir: &str, scenes_prefix: &str) -> bool {
    if cached.workshop_id != workshop_id || cached.type_override.is_some() || cached.items.is_empty() { return false; }
    let proj_path = Path::new(project_dir);
    if let Some(pj) = cached.project_json_sig && file_sig(&proj_path.join("project.json")) != Some(pj) { return false; }
    if let Some(pkg) = cached.pkg_sig {
        return file_sig(&proj_path.join("scene.pkg")) == Some(pkg)
            && cached.items.iter().all(|it| {
                it.workshop_id == workshop_id && Path::new(&it.workshop_directory).join("scene.pkg").is_file()
                    && (Path::new(&it.source_path).is_file() || (!scenes_prefix.is_empty() && canonical_path_key(&it.source_path).starts_with(scenes_prefix)))
            });
    }
    if let Some(src) = cached.source_sig && file_sig(Path::new(&cached.items[0].source_path)) != Some(src) { return false; }
    cached.items.iter().all(|it| {
        it.workshop_id == workshop_id && Path::new(&it.source_path).is_file()
            && it.asset_paths.as_ref().is_none_or(|a| a.iter().all(|p| Path::new(p).is_file()))
            && it.audio_paths.as_ref().is_none_or(|a| a.iter().all(|p| Path::new(p).is_file()))
    })
}

fn try_save_catalog(items: &[WallpaperItem], entries: &[WallpaperScanEntry], live_projects: &HashMap<String, (String, String)>, catalog_path: &Path) {
    let mut entry_by_dir: HashMap<String, WallpaperScanEntry> = HashMap::new();
    for e in entries.iter().filter(|e| matches!(e.state.as_str(), "success" | "warning")) {
        entry_by_dir.insert(canonical_path_key(&e.workshop_directory), e.clone());
    }
    let mut grouped: HashMap<String, Vec<WallpaperItem>> = HashMap::new();
    for item in items {
        let key = canonical_path_key(&item.workshop_directory);
        if !key.is_empty() { grouped.entry(key).or_default().push(item.clone()); }
    }
    let mut projects = Vec::with_capacity(grouped.len());
    for (key, proj_items) in grouped {
        let (Some((ws_id, orig_dir)), Some(mut entry)) = (live_projects.get(&key), entry_by_dir.get(&key).cloned()) else { continue };
        let proj_path = Path::new(orig_dir);
        entry.item_count = proj_items.len();
        projects.push(WallpaperScanCacheProject {
            workshop_id: ws_id.clone(), project_directory: orig_dir.clone(), type_override: None,
            project_json_sig: file_sig(&proj_path.join("project.json")),
            source_sig: proj_items.first().and_then(|it| file_sig(Path::new(&it.source_path))),
            pkg_sig: file_sig(&proj_path.join("scene.pkg")),
            items: proj_items, entry,
        });
    }
    if let Some(dir) = catalog_path.parent() { let _ = fs::create_dir_all(dir); }
    if let Ok(bytes) = serde_json::to_vec(&WallpaperScanCache { version: WallpaperScanCache::CURRENT_VERSION, projects }) {
        let _ = crate::settings::atomic_write_file(catalog_path, &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_isolates_malformed_and_rejects_traversal() {
        let base = std::env::temp_dir().join(format!("wallpull_scan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let ws = base.join("431960");
        let (p_good, p_trav, p_bad) = (ws.join("1001"), ws.join("1002"), ws.join("1003"));
        for d in [&p_good, &p_trav, &p_bad] { fs::create_dir_all(d).unwrap(); }
        image::RgbaImage::from_pixel(32, 32, image::Rgba([20, 40, 200, 255])).save(p_good.join("wall.png")).unwrap();
        fs::write(p_good.join("project.json"), r#"{"title":"Valid Img","type":"image","file":"wall.png"}"#).unwrap();
        fs::write(ws.join("outside.png"), b"fake").unwrap();
        fs::write(p_trav.join("project.json"), r#"{"title":"Bad Traversal","type":"image","file":"../outside.png"}"#).unwrap();
        fs::write(p_bad.join("project.json"), b"{invalid").unwrap();

        let catalog = base.join("catalog.json");
        let res = scan_wallpapers(&[ws.to_string_lossy().into_owned()], true, true, false, false, Some(&catalog), None, |_| {}, |_| {});
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].workshop_id, "1001");
        assert!(!res.items[0].source_path.starts_with(r"\\?\") && !res.items[0].preview_path.starts_with(r"\\?\"));
        assert!(res.report.failed_projects >= 2);

        std::thread::sleep(Duration::from_millis(20));
        fs::write(p_good.join("project.json"), r#"{"title":"Updated Title","type":"image","file":"wall.png"}"#).unwrap();
        let res2 = scan_wallpapers(&[ws.to_string_lossy().into_owned()], true, false, false, false, Some(&catalog), None, |_| {}, |_| {});
        assert_eq!((res2.items.len(), res2.items[0].title.as_str()), (1, "Updated Title"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn strip_verbatim_removes_windows_unc_and_drive_prefixes() {
        assert_eq!(strip_verbatim_prefix(r"\\?\C:\Steam\steamapps\workshop\content\431960\preview.gif"), r"C:\Steam\steamapps\workshop\content\431960\preview.gif");
        assert_eq!(strip_verbatim_prefix(r"\\?\UNC\server\share\file.png"), r"\\server\share\file.png");
    }

    #[test]
    fn optional_local_workshop_smoke_test_produces_clean_non_verbatim_previews() {
        let Ok(raw_dirs) = std::env::var("WALLPULL_TEST_WORKSHOP_DIRS") else { return };
        let dirs: Vec<PathBuf> = raw_dirs.split(';').map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).filter(|p| p.is_dir()).collect();
        let (Some(ffmpeg), Some(ffprobe)) = (find_executable("ffmpeg.exe"), find_executable("ffprobe.exe")) else { return };
        for dir in &dirs {
            let ws_id = dir.file_name().and_then(|s| s.to_str()).unwrap_or("sample");
            let (items, entry) = try_read_project(ws_id, dir, true, Some(&ffmpeg), Some(&ffprobe), true, None);
            assert_eq!(items.len(), 1, "expected 1 item for {ws_id}, got entry: {entry:?}");
            assert!(items[0].item_type == "video" && items[0].preview_path.to_ascii_lowercase().ends_with("-aspect-v4.jpg"));
            let clip = items[0].preview_video_path.as_deref().expect("expected aspect clip");
            assert!(clip.to_ascii_lowercase().ends_with("-aspect-v2.mp4") && Path::new(clip).is_file());
        }
    }

    #[test]
    fn scanner_discovers_nested_component_files_and_filters_small_ui_icons() {
        let base = std::env::temp_dir().join(format!("wallpull_nested_component_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (proj, files_dir) = (base.join("3675809743"), base.join("3675809743").join("files"));
        fs::create_dir_all(&files_dir).unwrap();
        fs::write(proj.join("project.json"), r#"{"title":"Day Night Toggle","type":"web","file":"files/index.html"}"#).unwrap();
        fs::write(files_dir.join("index.html"), "<html></html>").unwrap();
        image::RgbaImage::from_pixel(120, 120, image::Rgba([80, 80, 80, 255])).save(proj.join("preview.gif")).unwrap();
        let make_noisy = |seed: u8| {
            let mut img = image::RgbImage::new(800, 600);
            for (x, y, px) in img.enumerate_pixels_mut() {
                *px = image::Rgb([
                    ((x.wrapping_mul(37) ^ y.wrapping_mul(17)) as u8).wrapping_add(seed),
                    ((x.wrapping_mul(13) ^ y.wrapping_mul(53)) as u8).wrapping_add(seed.wrapping_mul(3)),
                    ((x ^ y) as u8).wrapping_add(seed.wrapping_mul(7)),
                ]);
            }
            img
        };
        make_noisy(11).save(files_dir.join("day.png")).unwrap();
        make_noisy(97).save(files_dir.join("night.png")).unwrap();
        image::RgbaImage::from_pixel(32, 32, image::Rgba([255, 255, 255, 255])).save(files_dir.join("icon_toggle.png")).unwrap();

        let (items, entry) = try_read_project("3675809743", &proj, true, None, None, false, None);
        assert_eq!(items.len(), 1, "expected 1 item, got entry={entry:?}");
        let assets = items[0].asset_paths.as_ref().expect("nested assets");
        assert_eq!(assets.len(), 2);
        assert!(assets.iter().any(|p| p.ends_with("day.png")) && assets.iter().any(|p| p.ends_with("night.png")));
        assert!(!assets.iter().any(|p| p.contains("icon_toggle")) && !entry.workshop_directory.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parse_steam_workshop_acf_extracts_timetouched_not_author_update() {
        let sample = r#"
"AppWorkshop"
{
    "appid" "431960"
    "WorkshopItemsInstalled"
    {
        "111111" { "timeupdated" "1550000000" }
    }
    "WorkshopItemDetails"
    {
        "111111"
        {
            "timeupdated" "1550000000"
            "timetouched" "1700000000"
        }
        "222222"
        {
            "timetouched" "1610000000"
        }
        "333333"
        {
            "timetouched" "0"
        }
    }
}
"#;
        let map = parse_steam_workshop_acf_text(sample);
        assert_eq!(map.get("111111"), Some(&1_700_000_000));
        assert_eq!(map.get("222222"), Some(&1_610_000_000));
        assert!(!map.contains_key("333333"));

        let tracked = parse_steam_workshop_tracked_ids(sample);
        assert!(tracked.contains("111111"));
        assert!(tracked.contains("222222"));
        assert!(tracked.contains("333333"));
        assert!(!tracked.contains("999999"));
    }
}
