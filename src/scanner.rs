use crate::duplicates::compute_visual_profile;
use crate::media::{
    create_image_thumbnail_cancellable, detect_media_type, existing_image_thumbnail_path,
    existing_video_preview_clip_path, existing_video_preview_path, find_executable,
    is_recognized_media_path, probe_or_fallback_cancellable, try_create_video_preview_cancellable,
    try_create_video_preview_clip_cancellable, video_has_audio_stream_cancellable,
};
use crate::models::{
    ItemPrecomputedMeta, ResolvedMediaAsset, WallpaperItem, WallpaperScanCache,
    WallpaperScanCacheProject, WallpaperScanEntry, WallpaperScanReport, WallpaperScanResult,
    WorkshopExtraMetadata, WorkshopPropertyOption, WorkshopUserProperty, canonical_path_key,
    clean_path_str, is_reparse_point, strip_verbatim_prefix,
};
use crate::pkg::extract_scene_assets_cancellable;
use crate::scene_studio::has_inspectable_2d_scene;
use crate::settings::{cache_root, locate_workshop_roots};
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
pub struct ScanProgressInfo<'a> {
    pub message: &'a str,
    pub phase: &'a str,
    pub current: usize,
    pub total: usize,
}

fn enrich_item_visual_profile(item: &mut WallpaperItem) {
    if item.color_bucket.is_some() && item.visual_fingerprint.is_some() {
        return;
    }
    let img_path = if Path::new(&item.preview_path).is_file() {
        Some(Path::new(&item.preview_path))
    } else if item.item_type == "image" && Path::new(&item.source_path).is_file() {
        Some(Path::new(&item.source_path))
    } else {
        None
    };
    let Some(img_path) = img_path else {
        return;
    };
    let src_opt = if Path::new(&item.source_path).is_file() {
        Some(Path::new(&item.source_path))
    } else {
        None
    };
    if let Some((bucket, fp)) = compute_visual_profile(img_path, src_opt) {
        if item.color_bucket.is_none() {
            item.color_bucket = Some(bucket);
        }
        if item.visual_fingerprint.is_none() {
            item.visual_fingerprint = Some(fp);
        }
    }
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false)
}

fn html_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<.*?>").expect("valid html tag regex"))
}

pub fn inspect_workshop_extra(workshop_dir: &str) -> WorkshopExtraMetadata {
    if workshop_dir.trim().is_empty() {
        return WorkshopExtraMetadata::default();
    }
    let project_json = Path::new(workshop_dir).join("project.json");
    let Ok(bytes) = fs::read(&project_json) else {
        return WorkshopExtraMetadata::default();
    };
    let Ok(root) = serde_json::from_slice::<Value>(&bytes) else {
        return WorkshopExtraMetadata::default();
    };
    if !root.is_object() {
        return WorkshopExtraMetadata::default();
    }
    WorkshopExtraMetadata {
        content_rating: parse_content_rating(&root),
        tags: parse_tags(&root),
        properties: parse_properties(&root),
    }
}

pub fn rewrite_as_offline_project_json(
    src_project_json: &Path,
    dest_project_json: &Path,
    title_prefix: Option<&str>,
) -> Result<(), String> {
    let bytes =
        fs::read(src_project_json).map_err(|e| format!("读取 project.json 失败：{e}"))?;
    let mut root: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 project.json 失败：{e}"))?;
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "project.json 内容无效。".to_string())?;
    obj.remove("workshopid");
    obj.remove("steamworkshopid");

    if let Some(prefix) = title_prefix.filter(|p| !p.is_empty()) {
        let existing = obj
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Offline Wallpaper");
        if !existing.starts_with(prefix) {
            obj.insert(
                "title".to_string(),
                Value::String(format!("{prefix}{existing}")),
            );
        }
    }

    if let Some(parent) = dest_project_json.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建目标目录：{e}"))?;
    }
    let formatted =
        serde_json::to_vec_pretty(&root).map_err(|e| format!("序列化 project.json 失败：{e}"))?;
    fs::write(dest_project_json, formatted).map_err(|e| format!("写出 project.json 失败：{e}"))
}

fn parse_content_rating(root: &Value) -> String {
    let rating = root
        .get("contentrating")
        .and_then(|v| v.as_str())
        .map(str::trim);
    let mut normalized = match rating.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("mature") => "Mature".to_string(),
        Some("questionable") => "Questionable".to_string(),
        _ => "Everyone".to_string(),
    };
    if normalized == "Everyone"
        && let Some(sex) = root.get("ratingsex").and_then(|v| v.as_str()) {
            let trimmed = sex.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none") {
                normalized = "Questionable".to_string();
            }
        }
    normalized
}

fn parse_tags(root: &Value) -> Vec<String> {
    let Some(arr) = root.get("tags").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for v in arr {
        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty())
            && seen.insert(s.to_ascii_lowercase()) {
                out.push(s.to_string());
            }
    }
    out
}

fn parse_properties(root: &Value) -> Vec<WorkshopUserProperty> {
    let Some(props) = root
        .get("general")
        .and_then(|g| g.get("properties"))
        .and_then(|p| p.as_object())
    else {
        return Vec::new();
    };

    let mut raw_items: Vec<(i64, i64, bool, WorkshopUserProperty)> = Vec::new();
    for (key, val) in props {
        let Some(obj) = val.as_object() else {
            continue;
        };
        let raw_type = obj
            .get("type")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(
            raw_type.as_str(),
            "bool" | "combo" | "slider" | "textinput" | "color"
        ) {
            continue;
        }
        let raw_text = obj.get("text").and_then(|v| v.as_str());
        let is_scheme = key.eq_ignore_ascii_case("schemecolor")
            || raw_text.is_some_and(|t| {
                let s = t.trim();
                s.eq_ignore_ascii_case("ui_browse_properties_scheme_color")
                    || s.eq_ignore_ascii_case("scheme color")
                    || s == "主题配色"
            });
        if is_scheme {
            continue;
        }
        let clean_label = clean_label(raw_text, key);
        let default_value = obj.get("value").cloned().unwrap_or(Value::Null);
        let options = parse_options(obj);
        let min = obj.get("min").and_then(|v| v.as_f64());
        let max = obj.get("max").and_then(|v| v.as_f64());
        let order = obj.get("order").and_then(|v| v.as_i64()).unwrap_or(1000);
        let index = obj.get("index").and_then(|v| v.as_i64()).unwrap_or(1000);

        raw_items.push((
            order,
            index,
            false,
            WorkshopUserProperty {
                key: key.clone(),
                label: clean_label,
                prop_type: raw_type,
                default_value,
                options,
                min,
                max,
            },
        ));
    }

    let has_custom = raw_items.iter().any(|item| !item.2);
    raw_items.retain(|item| !(has_custom && item.2));
    raw_items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    raw_items.into_iter().map(|t| t.3).collect()
}

fn parse_options(prop_obj: &Map<String, Value>) -> Vec<WorkshopPropertyOption> {
    let Some(opts) = prop_obj.get("options").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for opt in opts {
        let Some(obj) = opt.as_object() else {
            continue;
        };
        let Some(val_el) = obj.get("value") else {
            continue;
        };
        let val_str = match val_el.as_str() {
            Some(s) => s.to_string(),
            None => val_el.to_string(),
        };
        let label = obj
            .get("label")
            .and_then(|v| v.as_str())
            .map(|raw| clean_label(Some(raw), &val_str))
            .unwrap_or_else(|| val_str.clone());
        out.push(WorkshopPropertyOption {
            label,
            value: val_str,
        });
    }
    out
}

fn clean_label(text: Option<&str>, fallback: &str) -> String {
    let Some(t) = text else {
        return fallback.to_string();
    };
    let stripped = html_tag_regex().replace_all(t, "");
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn get_official_titles(workshop_ids: &[String], fetch_online: bool) -> HashMap<String, String> {
    let titles_path = cache_root().join("workshop-titles.json");
    let mut cached: HashMap<String, String> = fs::read(&titles_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();

    if !fetch_online || workshop_ids.is_empty() {
        return cached;
    }

    let mut seen = HashSet::new();
    let uncached: Vec<String> = workshop_ids
        .iter()
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        .filter(|id| !cached.contains_key(*id))
        .filter(|id| seen.insert((*id).clone()))
        .cloned()
        .collect();

    if uncached.is_empty() {
        return cached;
    }

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .build();

    let mut updated = false;
    for chunk in uncached.chunks(100) {
        let mut form: Vec<(String, String)> = Vec::with_capacity(1 + chunk.len());
        form.push(("itemcount".to_string(), chunk.len().to_string()));
        for (i, id) in chunk.iter().enumerate() {
            form.push((format!("publishedfileids[{i}]"), id.clone()));
        }
        let form_refs: Vec<(&str, &str)> = form
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let Ok(resp) = agent
            .post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/")
            .send_form(&form_refs)
        else {
            continue;
        };
        let Ok(doc) = resp.into_json::<Value>() else {
            continue;
        };
        let Some(details) = doc
            .get("response")
            .and_then(|r| r.get("publishedfiledetails"))
            .and_then(|d| d.as_array())
        else {
            continue;
        };
        for detail in details {
            let id = detail.get("publishedfileid").and_then(|v| v.as_str());
            let title = detail.get("title").and_then(|v| v.as_str());
            if let (Some(id), Some(title)) = (id, title) {
                let t = title.trim();
                if !id.trim().is_empty() && !t.is_empty() {
                    cached.insert(id.to_string(), t.to_string());
                    updated = true;
                }
            }
        }
    }

    if updated {
        if let Some(dir) = titles_path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&cached) {
            let _ = fs::write(&titles_path, bytes);
        }
    }
    cached
}

pub fn compute_items_meta(
    items: &[WallpaperItem],
    export_dir: &str,
) -> HashMap<String, ItemPrecomputedMeta> {
    let mut unique_dirs: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    let mut hint_ws_dir: Option<&str> = None;
    for item in items {
        if hint_ws_dir.is_none() && !item.workshop_directory.trim().is_empty() {
            hint_ws_dir = Some(item.workshop_directory.as_str());
        }
        let key = item.workshop_directory.to_ascii_lowercase();
        if !key.is_empty() && seen.insert(key) {
            unique_dirs.push((item.workshop_directory.clone(), item.workshop_id.clone()));
        }
    }

    let archived_ids = crate::actions::collect_archived_workshop_ids(hint_ws_dir, export_dir);

    unique_dirs
        .into_par_iter()
        .map(|(dir, ws_id)| {
            let has_scene_layers = items
                .iter()
                .any(|i| i.workshop_directory.eq_ignore_ascii_case(&dir) && i.item_type == "image")
                && has_inspectable_2d_scene(&dir);
            let can_run_original = items
                .iter()
                .any(|i| i.workshop_directory.eq_ignore_ascii_case(&dir) && crate::live_scene::is_runnable_scene_project(i));
            let live_poster_path = if can_run_original {
                crate::live_scene::existing_scene_live_poster(&ws_id, Path::new(&dir))
            } else {
                None
            };
            let extra = inspect_workshop_extra(&dir);
            let archived = archived_ids.contains(&ws_id);
            let dir_path = Path::new(&dir);
            let is_vault_only = crate::actions::is_dir_inside_offline_vault(dir_path);
            let is_we_local_project = crate::actions::is_dir_inside_we_local_projects(dir_path);
            (
                dir.to_ascii_lowercase(),
                ItemPrecomputedMeta {
                    has_scene_layers,
                    can_run_original,
                    is_archived_offline: archived || is_vault_only,
                    is_vault_only,
                    is_we_local_project,
                    live_poster_path,
                    extra,
                },
            )
        })
        .collect()
}

fn sanitize_item_paths(item: &mut WallpaperItem) {
    item.preview_path = strip_verbatim_prefix(&item.preview_path);
    item.source_path = strip_verbatim_prefix(&item.source_path);
    item.workshop_directory = strip_verbatim_prefix(&item.workshop_directory);
    item.preview_video_path = item
        .preview_video_path
        .as_deref()
        .map(strip_verbatim_prefix);
    item.asset_paths = item
        .asset_paths
        .take()
        .map(|v| v.into_iter().map(|s| strip_verbatim_prefix(&s)).collect());
    item.audio_paths = item
        .audio_paths
        .take()
        .map(|v| v.into_iter().map(|s| strip_verbatim_prefix(&s)).collect());
}

const MIN_VALID_SUBSCRIBED_TS: u64 = 1_300_000_000;

#[derive(Debug, PartialEq, Eq)]
enum AcfTok<'a> {
    Open,
    Close,
    Str(&'a str),
}

fn walk_acf_workshop(
    text: &str,
    mut on_id: impl FnMut(&str),
    mut on_kv: impl FnMut(&str, &str, &str),
) {
    let bytes = text.as_bytes();
    let (mut i, mut toks) = (0usize, Vec::new());
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' => {
                toks.push(AcfTok::Open);
                i += 1;
            }
            b'}' => {
                toks.push(AcfTok::Close);
                i += 1;
            }
            b'"' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        2
                    } else {
                        1
                    };
                }
                if i < bytes.len() {
                    toks.push(AcfTok::Str(&text[start..i]));
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    let (mut idx, mut depth) = (0usize, 0usize);
    let (mut pending, mut det_d, mut trk_d, mut cur_ws) =
        (None::<&str>, None::<usize>, None::<usize>, None::<&str>);
    while idx < toks.len() {
        match toks[idx] {
            AcfTok::Open => {
                depth += 1;
                if let Some(k) = pending.take() {
                    if det_d.is_none() && k.eq_ignore_ascii_case("WorkshopItemDetails") {
                        det_d = Some(depth);
                        trk_d = Some(depth);
                    } else if trk_d.is_none() && k.eq_ignore_ascii_case("WorkshopItemsInstalled") {
                        trk_d = Some(depth);
                    } else if trk_d.is_some_and(|sd| depth == sd + 1)
                        && !k.is_empty()
                        && k.bytes().all(|c| c.is_ascii_digit())
                    {
                        on_id(k);
                        if det_d.is_some_and(|d| depth == d + 1) {
                            cur_ws = Some(k);
                        }
                    }
                }
                idx += 1;
            }
            AcfTok::Close => {
                if det_d.is_some_and(|d| depth == d + 1) {
                    cur_ws = None;
                }
                if det_d == Some(depth) {
                    det_d = None;
                    cur_ws = None;
                }
                if trk_d == Some(depth) {
                    trk_d = None;
                }
                depth = depth.saturating_sub(1);
                pending = None;
                idx += 1;
            }
            AcfTok::Str(k) => {
                if let Some(AcfTok::Str(v)) = toks.get(idx + 1) {
                    if let Some(ws) = cur_ws {
                        on_kv(ws, k, v);
                    }
                    pending = None;
                    idx += 2;
                } else {
                    pending = Some(k);
                    idx += 1;
                }
            }
        }
    }
}

pub(crate) fn parse_steam_workshop_acf_text(content: &str) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    walk_acf_workshop(
        content,
        |_| {},
        |ws_id, key, val| {
            if (key.eq_ignore_ascii_case("timetouched")
                || key.eq_ignore_ascii_case("timeupdated"))
                && let Ok(ts) = val.parse::<u64>()
                && ts >= MIN_VALID_SUBSCRIBED_TS
            {
                out.entry(ws_id.to_string())
                    .and_modify(|prev: &mut u64| *prev = (*prev).min(ts))
                    .or_insert(ts);
            }
        },
    );
    out
}

/// Parses all workshop IDs currently tracked by Steam (`WorkshopItemsInstalled` + `WorkshopItemDetails`).
pub fn parse_steam_workshop_tracked_ids(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    walk_acf_workshop(
        text,
        |id| {
            out.insert(id.to_string());
        },
        |_, _, _| {},
    );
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
    val.get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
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
        if !is_steam_431960 || !root_path.is_dir() {
            continue;
        }
        let Some(acf_path) = root_path
            .parent()
            .and_then(Path::parent)
            .map(|p| p.join("appworkshop_431960.acf"))
        else {
            continue;
        };
        let Ok(acf_text) = fs::read_to_string(&acf_path) else {
            continue;
        };
        let tracked = parse_steam_workshop_tracked_ids(&acf_text);
        if tracked.is_empty() {
            continue;
        }
        acf_found = true;

        let Ok(entries) = fs::read_dir(root_path) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if name.starts_with("99") && name.len() >= 15 {
                continue;
            }
            if tracked.contains(name) {
                continue;
            }
            let key = canonical_path_key(&p.to_string_lossy());
            if key.is_empty() || !seen_zombie_dirs.insert(key) {
                continue;
            }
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

    let hint_ws_dir = current_wallpapers
        .iter()
        .find(|w| !w.workshop_directory.trim().is_empty())
        .map(|w| w.workshop_directory.as_str());
    let archived_ids = crate::actions::collect_archived_workshop_ids(hint_ws_dir, export_dir);

    let mut by_ws: HashMap<String, &WallpaperItem> = HashMap::new();
    for item in current_wallpapers {
        let wid = item.workshop_id.as_str();
        if wid.is_empty() || !wid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if wid.starts_with("99") && wid.len() >= 15 {
            continue;
        }
        by_ws.entry(wid.to_string()).or_insert(item);
    }

    let mut delisted = Vec::new();
    let mut online_checked = false;
    let mut online_note = String::new();

    if check_steam_online && !by_ws.is_empty() {
        let ws_ids: Vec<String> = by_ws.keys().cloned().collect();
        let mut agent_builder = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(10));
        if let Some(proxy_url) = crate::updater::detect_system_proxy()
            && let Ok(proxy) = ureq::Proxy::new(&proxy_url)
        {
            agent_builder = agent_builder.proxy(proxy);
        }
        let agent = agent_builder.build();
        let mut any_ok = false;
        let mut any_err = false;
        for chunk in ws_ids.chunks(100) {
            let mut form: Vec<(String, String)> = Vec::with_capacity(1 + chunk.len());
            form.push(("itemcount".into(), chunk.len().to_string()));
            for (i, id) in chunk.iter().enumerate() {
                form.push((format!("publishedfileids[{i}]"), id.clone()));
            }
            let refs: Vec<(&str, &str)> = form
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let Ok(resp) = agent
                .post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/")
                .send_form(&refs)
            else {
                any_err = true;
                continue;
            };
            let Ok(doc) = resp.into_json::<Value>() else {
                any_err = true;
                continue;
            };
            let Some(details) = doc
                .get("response")
                .and_then(|r| r.get("publishedfiledetails"))
                .and_then(Value::as_array)
            else {
                any_err = true;
                continue;
            };
            any_ok = true;
            for d in details {
                let Some(wid) = d.get("publishedfileid").and_then(Value::as_str) else {
                    continue;
                };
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
                if let Some(reason_str) = reason
                    && let Some(item) = by_ws.get(wid)
                {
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
            online_note = format!(
                "已联网核验 {} 项工坊壁纸，暂未发现已下架绝版项。",
                ws_ids.len()
            );
        } else if any_ok {
            online_note = format!(
                "已联网核验 {} 项工坊壁纸，发现 {} 项已下架/私密绝版壁纸。",
                ws_ids.len(),
                delisted.len()
            );
        }
    } else if !check_steam_online {
        online_note =
            "未启用联网绝版核验，点击「联网核验绝版壁纸」可检测作者已删库壁纸。".into();
    }

    delisted.sort_by(|a, b| {
        a.is_archived
            .cmp(&b.is_archived)
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });

    WorkshopHealthReport {
        acf_found,
        zombies,
        zombie_total_bytes,
        delisted,
        online_checked,
        online_note,
    }
}

fn load_steam_workshop_subscribed_times(roots: &[String]) -> HashMap<String, u64> {
    let mut merged = HashMap::new();
    let mut seen = HashSet::new();
    for root in roots {
        let p = Path::new(root);
        let Some(workshop_dir) = p.parent().and_then(Path::parent) else {
            continue;
        };
        let acf = workshop_dir.join("appworkshop_431960.acf");
        let key = crate::models::canonical_path_key(&acf.to_string_lossy());
        if !key.is_empty()
            && seen.insert(key)
            && let Ok(txt) = fs::read_to_string(&acf)
        {
            merged.extend(parse_steam_workshop_acf_text(&txt));
        }
    }
    merged
}

fn resolve_subscribed_at(project_dir: &Path, acf_ts: Option<u64>) -> u64 {
    let meta = fs::metadata(project_dir).ok();
    let created = meta
        .as_ref()
        .and_then(|m| m.created().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .filter(|&s| s >= MIN_VALID_SUBSCRIBED_TS);
    let modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .filter(|&s| s >= MIN_VALID_SUBSCRIBED_TS);
    match (created, acf_ts.filter(|&s| s >= MIN_VALID_SUBSCRIBED_TS)) {
        (Some(c), Some(a)) => c.min(a),
        (Some(c), None) => c,
        (None, Some(a)) => a,
        (None, None) => modified.unwrap_or(0),
    }
}

fn synthetic_local_workshop_id(entry_path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let norm = crate::models::canonical_path_key(&entry_path.to_string_lossy());
    let hash = Sha256::digest(norm.as_bytes());
    let n = u64::from_le_bytes(hash[..8].try_into().unwrap_or([0; 8])) % 100_000_000_000_000;
    format!("99{n:014}")
}

fn resolve_non_workshop_folder_id(folder_name: &str, entry_path: &Path, is_vault: bool) -> String {
    if folder_name.len() >= 6 && folder_name.bytes().all(|b| b.is_ascii_digit()) {
        return folder_name.to_string();
    }
    if let Some(rest) = folder_name.strip_prefix("WallPull_")
        && let Some((id, _)) = rest.split_once('_')
        && !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
    {
        return id.to_string();
    }
    if is_vault
        && let Some(s) = folder_name.rfind('[')
        && let Some(e) = folder_name[s + 1..].find(']')
    {
        let id = folder_name[s + 1..s + 1 + e].trim();
        if id.len() >= 6 && id.bytes().all(|b| b.is_ascii_digit()) {
            return id.to_string();
        }
    }
    synthetic_local_workshop_id(entry_path)
}

/// Classifies a subdirectory under a scan root into `(workshop_id, priority)`.
/// Lower priority wins: 0=Steam/Imported, 1=OfflineVault, 2=WE local backup, 3=broken 431960 dir.
pub fn classify_scannable_project_dir(root_path: &Path, entry_path: &Path) -> Option<(String, u8)> {
    let meta = fs::symlink_metadata(entry_path).ok()?;
    if crate::models::is_metadata_reparse(&meta) || !meta.is_dir() {
        return None;
    }
    let folder_name = entry_path.file_name()?.to_str()?.trim();
    if folder_name.is_empty() || folder_name.starts_with('.') || folder_name.contains(".partial_") {
        return None;
    }
    let root_name = root_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let has_pj = entry_path.join("project.json").is_file();
    if root_name.eq_ignore_ascii_case("431960") {
        if !folder_name.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return Some((folder_name.to_string(), if has_pj { 0 } else { 3 }));
    }
    if root_name.eq_ignore_ascii_case("ImportedWallpapers") {
        if folder_name.bytes().all(|b| b.is_ascii_digit()) {
            return Some((folder_name.to_string(), if has_pj { 0 } else { 3 }));
        }
        return has_pj.then(|| (resolve_non_workshop_folder_id(folder_name, entry_path, false), 0));
    }
    if !has_pj {
        return None;
    }
    let is_vault = crate::actions::is_offline_vault_root(root_path);
    let prio = if is_vault { 1 } else { 2 };
    Some((resolve_non_workshop_folder_id(folder_name, entry_path, is_vault), prio))
}

#[allow(clippy::too_many_arguments)]
pub fn scan_wallpapers<FProgress, FBatch>(
    workshop_roots: &[String],
    parse_scenes: bool,
    force_rescan: bool,
    fetch_online_titles: bool,
    use_hw_decode: bool,
    cache_path_override: Option<&Path>,
    cancel: Option<&AtomicBool>,
    on_progress: FProgress,
    on_batch: FBatch,
) -> WallpaperScanResult
where
    FProgress: Fn(&str) + Sync,
    FBatch: Fn(&[WallpaperItem]) + Sync,
{
    scan_wallpapers_with_progress(
        workshop_roots,
        parse_scenes,
        force_rescan,
        fetch_online_titles,
        use_hw_decode,
        cache_path_override,
        cancel,
        |info| on_progress(info.message),
        on_batch,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn scan_wallpapers_with_progress<FProgress, FBatch>(
    workshop_roots: &[String],
    parse_scenes: bool,
    force_rescan: bool,
    fetch_online_titles: bool,
    use_hw_decode: bool,
    cache_path_override: Option<&Path>,
    cancel: Option<&AtomicBool>,
    on_progress: FProgress,
    on_batch: FBatch,
) -> WallpaperScanResult
where
    FProgress: Fn(ScanProgressInfo<'_>) + Sync,
    FBatch: Fn(&[WallpaperItem]) + Sync,
{
    let catalog_path = cache_path_override
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_root().join("wallpaper-catalog.json"));

    let roots = if workshop_roots.is_empty() {
        locate_workshop_roots(None)
    } else {
        workshop_roots.to_vec()
    };

    let scan_cache: WallpaperScanCache = fs::read(&catalog_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<WallpaperScanCache>(&b).ok())
        .filter(|c| {
            c.version == 5
                || c.version == 6
                || c.version == WallpaperScanCache::CURRENT_VERSION
        })
        .unwrap_or_else(WallpaperScanCache::empty);

    let mut cached_map: HashMap<String, WallpaperScanCacheProject> = HashMap::new();
    for mut p in scan_cache.projects {
        p.project_directory = strip_verbatim_prefix(&p.project_directory);
        for it in &mut p.items {
            sanitize_item_paths(it);
        }
        let key = normalize_project_key(&p.project_directory);
        if !key.is_empty() {
            cached_map.insert(key, p);
        }
    }

    let ffmpeg_path = find_executable("ffmpeg.exe");
    let ffprobe_path = find_executable("ffprobe.exe");
    let has_ffmpeg = ffmpeg_path.is_some() && ffprobe_path.is_some();

    let mut discovered_projects = 0usize;
    let mut items: Vec<WallpaperItem> = Vec::new();
    let mut entries: Vec<WallpaperScanEntry> = Vec::new();
    let mut live_projects: HashMap<String, (String, String)> = HashMap::new();
    let mut pending: Vec<(String, String, String)> = Vec::new();
    let mut freshly_parsed_ids: HashSet<String> = HashSet::new();
    let mut reused_batch_buf: Vec<WallpaperItem> = Vec::with_capacity(200);
    let mut backfill_indices: Vec<usize> = Vec::new();
    let mut upgrade_media_indices: Vec<(usize, String)> = Vec::new();

    let acf_times = load_steam_workshop_subscribed_times(&roots);
    let mut raw_candidates: Vec<(u8, String, String, String)> = Vec::new();
    let mut seen_dir_keys: HashSet<String> = HashSet::new();

    for root in &roots {
        let root_path = Path::new(root);
        let Ok(dir_entries) = fs::read_dir(root_path) else {
            let is_431960 = root_path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("431960"));
            if is_431960 || roots.len() == 1 {
                entries.push(WallpaperScanEntry {
                    workshop_id: root_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("workshop")
                        .to_string(),
                    title: root.clone(),
                    state: "failed".to_string(),
                    message: format!("无法读取创意工坊目录：{root}"),
                    item_count: 0,
                    workshop_directory: clean_path_str(root_path),
                });
            }
            continue;
        };

        for entry in dir_entries.flatten() {
            if is_cancelled(cancel) {
                break;
            }
            let p = entry.path();
            let Some((ws_id, priority)) = classify_scannable_project_dir(root_path, &p) else {
                continue;
            };
            let p_str = clean_path_str(&p);
            let key = normalize_project_key(&p_str);
            if key.is_empty() || !seen_dir_keys.insert(key.clone()) {
                continue;
            }
            raw_candidates.push((priority, ws_id, p_str, key));
        }
    }

    raw_candidates.sort_by_key(|(prio, _, _, _)| *prio);
    let mut seen_ws_ids: HashSet<String> = HashSet::with_capacity(raw_candidates.len());
    let mut unique_dirs: Vec<(String, String, String)> = Vec::with_capacity(raw_candidates.len());
    for (_, ws_id, p_str, key) in raw_candidates {
        if !seen_ws_ids.insert(ws_id.clone()) {
            continue;
        }
        live_projects.insert(key.clone(), (ws_id.clone(), p_str.clone()));
        unique_dirs.push((ws_id, p_str, key));
    }

    for (ws_id, p_str, key) in unique_dirs {
        if is_cancelled(cancel) {
            break;
        }
        discovered_projects += 1;
        let resolved_sub_ts = resolve_subscribed_at(Path::new(&p_str), acf_times.get(&ws_id).copied());

        if !force_rescan
            && let Some(cached) = cached_map.get(&key)
                && can_reuse_cached(cached, &ws_id, has_ffmpeg, &p_str) {
                    if !cached.items.is_empty() && !is_cancelled(cancel) {
                        for (item_idx, orig_it) in cached.items.iter().enumerate() {
                            let mut it = orig_it.clone();
                            if resolved_sub_ts > 0 && it.subscribed_at != resolved_sub_ts {
                                it.subscribed_at = resolved_sub_ts;
                            }
                            let mkey = item_media_cache_key(&it, &p_str, item_idx);
                                let src_p = Path::new(&it.source_path);
                                let mut needs_media_upgrade = false;

                                if it.item_type == "image" {
                                    let is_v5 = it
                                        .preview_path
                                        .to_ascii_lowercase()
                                        .ends_with("-img-thumb-v5.jpg")
                                        && Path::new(&it.preview_path).is_file();
                                    if !is_v5 {
                                        if let Some(existing) = existing_image_thumbnail_path(src_p, &mkey) {
                                            it.preview_path = existing;
                                            it.has_preview = true;
                                        } else {
                                            it.preview_path = it.source_path.clone();
                                            it.has_preview = true;
                                            needs_media_upgrade = true;
                                        }
                                    }
                                } else if it.item_type == "video" {
                                    if it
                                        .preview_video_path
                                        .as_deref()
                                        .map(|vp| is_legacy_square_path(vp) || !Path::new(vp).is_file())
                                        .unwrap_or(false)
                                    {
                                        it.preview_video_path = None;
                                    }
                                    if is_legacy_square_path(&it.preview_path)
                                        || !Path::new(&it.preview_path).is_file()
                                    {
                                        it.preview_path.clear();
                                        it.has_preview = false;
                                    }
                                    if !it.preview_path.to_ascii_lowercase().ends_with("-aspect-v6.jpg") {
                                        if let Some(existing) = existing_video_preview_path(src_p, &mkey) {
                                            it.preview_path = existing;
                                            it.has_preview = true;
                                        } else if has_ffmpeg {
                                            needs_media_upgrade = true;
                                        }
                                    }
                                    let has_v4_clip = it
                                        .preview_video_path
                                        .as_deref()
                                        .map(|vp| {
                                            vp.to_ascii_lowercase().ends_with("-aspect-v4.mp4")
                                                && Path::new(vp).is_file()
                                        })
                                        .unwrap_or(false);
                                    if !has_v4_clip {
                                        if let Some(existing_clip) = existing_video_preview_clip_path(src_p, &mkey) {
                                            it.preview_video_path = Some(existing_clip);
                                        } else if has_ffmpeg {
                                            needs_media_upgrade = true;
                                        }
                                    }
                                }

                                if it.item_type == "video"
                                    && it.audio_paths.is_none()
                                    && src_p.is_file()
                                {
                                    if video_has_audio_stream_cancellable(
                                        src_p,
                                        ffprobe_path.as_deref(),
                                        cancel,
                                    ) {
                                        it.audio_paths = Some(vec![it.source_path.clone()]);
                                    } else if !is_cancelled(cancel) {
                                        it.audio_paths = Some(Vec::new());
                                    }
                                }
                                let idx = items.len();
                                if needs_media_upgrade {
                                    upgrade_media_indices.push((idx, mkey));
                                }
                                if it.color_bucket.is_none() || it.visual_fingerprint.is_none() {
                                    backfill_indices.push(idx);
                                }
                                items.push(it.clone());
                                reused_batch_buf.push(it);
                            }
                            if reused_batch_buf.len() >= 200 {
                                on_batch(&reused_batch_buf);
                                reused_batch_buf.clear();
                            }
                        }
                        let mut reused_entry = cached.entry.clone();
                        reused_entry.state = if reused_entry.state == "warning" {
                            "warning".to_string()
                        } else {
                            "success".to_string()
                        };
                        reused_entry.message = "已复用上次解析结果".to_string();
                        reused_entry.item_count = cached.items.len();
                        if reused_entry.workshop_directory.is_empty() {
                            reused_entry.workshop_directory = p_str.clone();
                        }
                        entries.push(reused_entry);
                        continue;
                    }
        pending.push((ws_id, p_str, key));
    }

    if !reused_batch_buf.is_empty() && !is_cancelled(cancel) {
        on_batch(&reused_batch_buf);
        reused_batch_buf.clear();
    }

    let worker_threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(4, 8))
        .unwrap_or(4);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(worker_threads)
        .build()
        .ok();

    if !upgrade_media_indices.is_empty() && !is_cancelled(cancel) {
        let total = upgrade_media_indices.len();
        on_progress(ScanProgressInfo {
            message: &format!("正在优化新版等比缩略图 (0 / {total})…"),
            phase: "scan",
            current: 0,
            total,
        });
        let done_counter = AtomicUsize::new(0);
        let last_emit = Mutex::new(Instant::now());
        let upgrade_batch_buf: Mutex<Vec<WallpaperItem>> = Mutex::new(Vec::with_capacity(8));
        let snapshots: Vec<(usize, WallpaperItem, String)> = upgrade_media_indices
            .into_iter()
            .map(|(idx, mkey)| (idx, items[idx].clone(), mkey))
            .collect();

        let run_upgrades = || {
            snapshots
                .into_par_iter()
                .filter_map(|(idx, mut it, mkey)| {
                    if is_cancelled(cancel) {
                        return None;
                    }
                    let src_p = Path::new(&it.source_path);
                    let mut changed = false;
                    if it.item_type == "image" {
                        if let Some(thumb) = create_image_thumbnail_cancellable(
                            src_p,
                            &mkey,
                            ffmpeg_path.as_deref(),
                            cancel,
                        ) {
                            it.preview_path = thumb;
                            it.has_preview = true;
                            changed = true;
                        }
                    } else if it.item_type == "video" {
                        if !it.preview_path.to_ascii_lowercase().ends_with("-aspect-v6.jpg")
                            && let Some(gp) = try_create_video_preview_cancellable(
                                src_p,
                                &mkey,
                                ffmpeg_path.as_deref(),
                                use_hw_decode,
                                cancel,
                            ) {
                                it.preview_path = gp;
                                it.has_preview = true;
                                changed = true;
                            }
                        if !it
                            .preview_video_path
                            .as_deref()
                            .map(|vp| vp.to_ascii_lowercase().ends_with("-aspect-v4.mp4"))
                            .unwrap_or(false)
                            && let Some(clip) = try_create_video_preview_clip_cancellable(
                                src_p,
                                &mkey,
                                ffmpeg_path.as_deref(),
                                use_hw_decode,
                                cancel,
                            ) {
                                it.preview_video_path = Some(clip);
                                changed = true;
                            }
                    }

                    if changed && !is_cancelled(cancel) {
                        let flush_chunk = upgrade_batch_buf.lock().ok().and_then(|mut buf| {
                            buf.push(it.clone());
                            if buf.len() >= 6 {
                                Some(std::mem::take(&mut *buf))
                            } else {
                                None
                            }
                        });
                        if let Some(chunk) = flush_chunk {
                            on_batch(&chunk);
                        }
                    }

                    let done = done_counter.fetch_add(1, Ordering::SeqCst) + 1;
                    let should_emit = done == total
                        || last_emit
                            .lock()
                            .map(|mut t| {
                                if t.elapsed() >= Duration::from_millis(60) {
                                    *t = Instant::now();
                                    true
                                } else {
                                    false
                                }
                            })
                            .unwrap_or(false);
                    if should_emit {
                        on_progress(ScanProgressInfo {
                            message: &format!("正在优化新版等比缩略图 ({done} / {total})…"),
                            phase: "scan",
                            current: done,
                            total,
                        });
                    }
                    Some((idx, it))
                })
                .collect::<Vec<_>>()
        };

        let upgraded = match &pool {
            Some(p) => p.install(run_upgrades),
            None => run_upgrades(),
        };
        if let Ok(mut buf) = upgrade_batch_buf.lock()
            && !buf.is_empty() && !is_cancelled(cancel) {
                on_batch(&buf);
                buf.clear();
            }
        if !is_cancelled(cancel) {
            for (idx, it) in upgraded {
                items[idx] = it;
            }
            if pending.is_empty() {
                try_save_catalog(&items, &entries, &live_projects, &catalog_path);
            }
        }
    }

    if !backfill_indices.is_empty() && !is_cancelled(cancel) {
        let total = backfill_indices.len();
        on_progress(ScanProgressInfo {
            message: &format!("正在构建色彩光谱与视觉指纹 (0 / {total})…"),
            phase: "color-index",
            current: 0,
            total,
        });
        let done_counter = AtomicUsize::new(0);
        let last_emit = Mutex::new(Instant::now());
        let snapshots: Vec<(usize, WallpaperItem)> = backfill_indices
            .iter()
            .map(|&idx| (idx, items[idx].clone()))
            .collect();

        let run_backfill = || {
            snapshots
                .into_par_iter()
                .filter_map(|(idx, mut it)| {
                    if is_cancelled(cancel) {
                        return None;
                    }
                    enrich_item_visual_profile(&mut it);
                    let done = done_counter.fetch_add(1, Ordering::SeqCst) + 1;
                    let should_emit = done == total
                        || last_emit
                            .lock()
                            .map(|mut t| {
                                if t.elapsed() >= Duration::from_millis(60) {
                                    *t = Instant::now();
                                    true
                                } else {
                                    false
                                }
                            })
                            .unwrap_or(false);
                    if should_emit {
                        on_progress(ScanProgressInfo {
                            message: &format!("正在构建色彩光谱与视觉指纹 ({done} / {total})…"),
                            phase: "color-index",
                            current: done,
                            total,
                        });
                    }
                    Some((idx, it))
                })
                .collect::<Vec<_>>()
        };

        let enriched = match &pool {
            Some(p) => p.install(run_backfill),
            None => run_backfill(),
        };
        if !is_cancelled(cancel) {
            let mut updated_batch = Vec::with_capacity(enriched.len());
            for (idx, it) in enriched {
                items[idx] = it.clone();
                updated_batch.push(it);
            }
            for chunk in updated_batch.chunks(200) {
                on_batch(chunk);
            }
        }
    }

    if !pending.is_empty() && !is_cancelled(cancel) {
        let total = pending.len();
        on_progress(ScanProgressInfo {
            message: &format!("正在解析壁纸 (0 / {total})…"),
            phase: "scan",
            current: 0,
            total,
        });
        let done_counter = AtomicUsize::new(0);
        let last_emit = Mutex::new(Instant::now());
        let pending_batch_buf: Mutex<Vec<WallpaperItem>> = Mutex::new(Vec::with_capacity(24));

        let run_pending = || {
            pending
                .par_iter()
                .filter_map(|(ws_id, proj_dir, _key)| {
                    if is_cancelled(cancel) {
                        return None;
                    }
                    let (mut parsed_items, entry) = try_read_project(
                        ws_id,
                        Path::new(proj_dir),
                        parse_scenes,
                        ffmpeg_path.as_deref(),
                        ffprobe_path.as_deref(),
                        use_hw_decode,
                        cancel,
                    );
                    let resolved_sub_ts = resolve_subscribed_at(Path::new(proj_dir), acf_times.get(ws_id).copied());
                    if resolved_sub_ts > 0 {
                        for it in &mut parsed_items {
                            it.subscribed_at = resolved_sub_ts;
                        }
                    }
                    if is_cancelled(cancel) {
                        return None;
                    }
                    if !parsed_items.is_empty() {
                        let flush_chunk = pending_batch_buf.lock().ok().and_then(|mut buf| {
                            buf.extend(parsed_items.iter().cloned());
                            if buf.len() >= 4 {
                                Some(std::mem::take(&mut *buf))
                            } else {
                                None
                            }
                        });
                        if let Some(chunk) = flush_chunk {
                            on_batch(&chunk);
                        }
                    }
                    let done = done_counter.fetch_add(1, Ordering::SeqCst) + 1;
                    let should_emit = done == total
                        || last_emit
                            .lock()
                            .map(|mut t| {
                                if t.elapsed() >= Duration::from_millis(60) {
                                    *t = Instant::now();
                                    true
                                } else {
                                    false
                                }
                            })
                            .unwrap_or(false);
                    if should_emit {
                        on_progress(ScanProgressInfo {
                            message: &format!("正在解析壁纸 ({done} / {total})…"),
                            phase: "scan",
                            current: done,
                            total,
                        });
                    }
                    Some((ws_id.clone(), parsed_items, entry))
                })
                .collect::<Vec<_>>()
        };

        let outcomes = match &pool {
            Some(p) => p.install(run_pending),
            None => run_pending(),
        };

        if let Ok(mut buf) = pending_batch_buf.lock()
            && !buf.is_empty() && !is_cancelled(cancel) {
                on_batch(&buf);
                buf.clear();
            }

        for (ws_id, parsed_items, entry) in outcomes {
            if !parsed_items.is_empty() && matches!(entry.state.as_str(), "success" | "warning") {
                freshly_parsed_ids.insert(ws_id);
            }
            items.extend(parsed_items);
            entries.push(entry);
        }
    }

    if !is_cancelled(cancel) && !pending.is_empty() {
        try_save_catalog(&items, &entries, &live_projects, &catalog_path);
    }
    if !is_cancelled(cancel) && cache_path_override.is_none() && !seen_ws_ids.is_empty() {
        let live_ids = seen_ws_ids;
        let _ = std::thread::Builder::new()
            .name("wallpull-cache-prune".into())
            .spawn(move || crate::pkg::prune_stale_cache_entries(&live_ids));
    }

    let mut titles_updated = false;
    if !is_cancelled(cancel)
        && fetch_online_titles
        && !freshly_parsed_ids.is_empty()
        && !items.is_empty()
    {
        let ids: Vec<String> = freshly_parsed_ids.iter().cloned().collect();
        let official_titles = get_official_titles(&ids, true);
        for item in &mut items {
            if freshly_parsed_ids.contains(&item.workshop_id)
                && let Some(t) = official_titles.get(&item.workshop_id) {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() && item.title != trimmed {
                        item.title = trimmed.to_string();
                        titles_updated = true;
                    }
                }
        }
    }

    let mut title_by_ws: HashMap<String, String> = HashMap::new();
    for item in &items {
        title_by_ws
            .entry(item.workshop_id.clone())
            .or_insert_with(|| item.title.clone());
    }
    for entry in &mut entries {
        if let Some(t) = title_by_ws.get(&entry.workshop_id) {
            entry.title = t.clone();
        }
    }

    let aspect_bucket = |w: &WallpaperItem| -> i32 {
        if let Some(res) = w.resolution.as_deref() {
            let parts: Vec<&str> = res.split(['×', 'x', 'X']).collect();
            if parts.len() == 2
                && let (Ok(pw), Ok(ph)) = (parts[0].trim().parse::<f64>(), parts[1].trim().parse::<f64>())
                    && pw > 0.0 && ph > 0.0 {
                        return ((pw / ph) * 20.0).round() as i32;
                    }
        }
        if w.item_type == "video" { 36 } else { 20 }
    };
    items.sort_by(|a, b| {
        aspect_bucket(b)
            .cmp(&aspect_bucket(a))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    entries.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "failed" => 0,
            "warning" => 1,
            _ => 2,
        };
        rank(&a.state)
            .cmp(&rank(&b.state))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });

    let successful = entries
        .iter()
        .filter(|e| matches!(e.state.as_str(), "success" | "warning"))
        .count();
    let failed = entries.iter().filter(|e| e.state == "failed").count();
    let skipped = entries.iter().filter(|e| e.state == "skipped").count();

    let report = WallpaperScanReport {
        discovered_projects,
        successful_projects: successful,
        failed_projects: failed,
        skipped_projects: skipped,
        entries: entries.clone(),
    };

    if !is_cancelled(cancel) && (titles_updated || pending.is_empty()) {
        try_save_catalog(&items, &entries, &live_projects, &catalog_path);
    }

    if !is_cancelled(cancel) {
        static PRUNED_LEGACY: OnceLock<()> = OnceLock::new();
        PRUNED_LEGACY.get_or_init(|| {
            let root = cache_root();
            std::thread::spawn(move || {
                for sub in ["video-previews", "video-clips"] {
                    let dir = root.join(sub);
                    if let Ok(rd) = fs::read_dir(&dir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                                let lower = name.to_ascii_lowercase();
                                if lower.ends_with("-img-thumb-v2.jpg")
                                    || lower.ends_with("-square-v3.jpg")
                                    || lower.ends_with("-480p-v1.mp4")
                                {
                                    let _ = fs::remove_file(&p);
                                }
                            }
                        }
                    }
                }
            });
        });
    }

    WallpaperScanResult { items, report }
}

pub fn scan_single_imported_dir(project_dir: &Path, use_hw_decode: bool) -> Vec<WallpaperItem> {
    let Some(ws_id) = project_dir.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let ffmpeg = find_executable("ffmpeg.exe");
    let ffprobe = find_executable("ffprobe.exe");
    let (mut parsed_items, _entry) = try_read_project(
        ws_id,
        project_dir,
        true,
        ffmpeg.as_deref(),
        ffprobe.as_deref(),
        use_hw_decode,
        None,
    );
    for item in &mut parsed_items {
        enrich_item_visual_profile(item);
    }
    parsed_items
}

fn try_read_project(
    workshop_id: &str,
    project_dir: &Path,
    parse_scenes: bool,
    ffmpeg: Option<&Path>,
    ffprobe: Option<&Path>,
    use_hw_decode: bool,
    cancel: Option<&AtomicBool>,
) -> (Vec<WallpaperItem>, WallpaperScanEntry) {
    let project_file = project_dir.join("project.json");
    if !project_file.is_file() {
        return (
            Vec::new(),
            WallpaperScanEntry {
                workshop_id: workshop_id.to_string(),
                title: format!("创意工坊项目 {workshop_id}"),
                state: "failed".to_string(),
                message: "缺少 project.json".to_string(),
                item_count: 0,
                workshop_directory: clean_path_str(project_dir),
            },
        );
    }

    let Ok(bytes) = fs::read(&project_file) else {
        return (
            Vec::new(),
            WallpaperScanEntry {
                workshop_id: workshop_id.to_string(),
                title: format!("创意工坊项目 {workshop_id}"),
                state: "failed".to_string(),
                message: "读取 project.json 失败".to_string(),
                item_count: 0,
                workshop_directory: clean_path_str(project_dir),
            },
        );
    };
    let Ok(root) = serde_json::from_slice::<Value>(&bytes) else {
        return (
            Vec::new(),
            WallpaperScanEntry {
                workshop_id: workshop_id.to_string(),
                title: format!("创意工坊项目 {workshop_id}"),
                state: "failed".to_string(),
                message: "project.json JSON 格式损坏".to_string(),
                item_count: 0,
                workshop_directory: clean_path_str(project_dir),
            },
        );
    };

    let original_type = root
        .get("type")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "unknown".to_string());
    let title = root
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("创意工坊项目 {workshop_id}"));

    let preview_path = find_preview(project_dir);
    let folder_size = crate::settings::calculate_directory_bytes(project_dir) as i64;
    let loose_audio = discover_project_audio(project_dir);

    let rel_source = root.get("file").and_then(|v| v.as_str());
    let source_path = rel_source
        .and_then(|rel| resolve_existing_file(project_dir, rel))
        .or_else(|| find_primary_source(project_dir, &original_type));

    let Some(source_path) = source_path else {
        return (
            Vec::new(),
            WallpaperScanEntry {
                workshop_id: workshop_id.to_string(),
                title,
                state: "failed".to_string(),
                message: "没有找到可解析的原图、原视频或场景包".to_string(),
                item_count: 0,
                workshop_directory: clean_path_str(project_dir),
            },
        );
    };

    let detected_type = detect_media_type(&source_path);
    let is_scene = detected_type.is_none()
        && (original_type == "scene"
            || source_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("pkg"))
                .unwrap_or(false));

    if is_scene {
        if !parse_scenes {
            return (
                Vec::new(),
                WallpaperScanEntry {
                    workshop_id: workshop_id.to_string(),
                    title,
                    state: "skipped".to_string(),
                    message: "场景解析已跳过".to_string(),
                    item_count: 0,
                    workshop_directory: clean_path_str(project_dir),
                },
            );
        }

        let fallback_prev = preview_path.as_deref().unwrap_or(&source_path);
        let assets = extract_scene_assets_cancellable(
            workshop_id,
            &source_path,
            fallback_prev,
            ffmpeg,
            ffprobe,
            use_hw_decode,
            cancel,
        );
        if assets.is_empty() {
            return (
                Vec::new(),
                WallpaperScanEntry {
                    workshop_id: workshop_id.to_string(),
                    title,
                    state: "skipped".to_string(),
                    message: "场景包含过多图层或没有可确定的主画面，未强行猜测".to_string(),
                    item_count: 0,
                    workshop_directory: clean_path_str(project_dir),
                },
            );
        }

        let count = assets.len();
        let mut resolved_items = Vec::with_capacity(count);
        let mut gen_scene_preview = false;

        for (index, mut asset) in assets.into_iter().enumerate() {
            let verified_type = detect_media_type(Path::new(&asset.source_path))
                .map(ToString::to_string)
                .unwrap_or_else(|| asset.media_type.clone());
            asset.media_type = verified_type.clone();
            let mut has_prev = is_image_preview(Path::new(&asset.preview_path));

            if verified_type == "video"
                && let Some(gp) = try_create_video_preview_cancellable(
                    Path::new(&asset.source_path),
                    &format!("{workshop_id}-scene-video-{}", index + 1),
                    ffmpeg,
                    use_hw_decode,
                    cancel,
                ) {
                    asset.preview_path = gp;
                    has_prev = true;
                    gen_scene_preview = true;
                }
            if verified_type == "image" {
                if preview_path.is_some() && has_large_transparent_cutout(Path::new(&asset.source_path)) {
                    asset.preview_path = clean_path_str(preview_path.as_deref().unwrap_or(Path::new(&asset.source_path)));
                    has_prev = true;
                } else if let Some(thumb) = create_image_thumbnail_cancellable(
                    Path::new(&asset.source_path),
                    &format!("{workshop_id}-scene-img-{}", index + 1),
                    ffmpeg,
                    cancel,
                ) {
                    asset.preview_path = thumb;
                    has_prev = true;
                }
            }
            if verified_type == "video"
                && asset
                    .preview_video_path
                    .as_deref()
                    .map(|s| s.is_empty())
                    .unwrap_or(true)
            {
                asset.preview_video_path = try_create_video_preview_clip_cancellable(
                    Path::new(&asset.source_path),
                    &format!("{workshop_id}-scene-video-{}", index + 1),
                    ffmpeg,
                    use_hw_decode,
                    cancel,
                );
            }

            let mut merged_audio = merge_audio_paths(asset.audio_paths.take(), &loose_audio);
            if merged_audio.is_none() && verified_type == "video" {
                if video_has_audio_stream_cancellable(
                    Path::new(&asset.source_path),
                    ffprobe,
                    cancel,
                ) {
                    merged_audio = Some(vec![strip_verbatim_prefix(&asset.source_path)]);
                } else if !is_cancelled(cancel) {
                    merged_audio = Some(Vec::new());
                }
            }
            resolved_items.push(to_wallpaper_item(
                workshop_id,
                &title,
                &original_type,
                project_dir,
                asset,
                count,
                index,
                has_prev,
                folder_size,
                merged_audio,
            ));
        }

        let msg = if preview_path.is_none() {
            "已从场景包解析原始媒体；项目本身没有预览图"
        } else if gen_scene_preview {
            "已从场景包解析原始媒体，并从原视频生成清晰首帧预览"
        } else {
            "已从场景包解析原始媒体"
        };
        return (
            resolved_items,
            WallpaperScanEntry {
                workshop_id: workshop_id.to_string(),
                title,
                state: "success".to_string(),
                message: msg.to_string(),
                item_count: count,
                workshop_directory: clean_path_str(project_dir),
            },
        );
    }

    let Some(effective_type) = detected_type else {
        return (
            Vec::new(),
            WallpaperScanEntry {
                workshop_id: workshop_id.to_string(),
                title,
                state: "failed".to_string(),
                message: "原文件不是可识别的图片或视频".to_string(),
                item_count: 0,
                workshop_directory: clean_path_str(project_dir),
            },
        );
    };

    let media_info = probe_or_fallback_cancellable(&source_path, ffprobe, cancel);
    let src_str = clean_path_str(&source_path);
    let mut gen_video_preview = false;
    let mut resolved_preview = if effective_type == "image" {
        Some(src_str.clone())
    } else if let Some(gp) = try_create_video_preview_cancellable(
        &source_path,
        &format!("{workshop_id}-direct-video"),
        ffmpeg,
        use_hw_decode,
        cancel,
    ) {
        gen_video_preview = true;
        Some(gp)
    } else {
        preview_path
            .as_ref()
            .filter(|p| is_image_preview(p))
            .map(|p| clean_path_str(p))
    };

    if effective_type == "image"
        && let Some(thumb) = create_image_thumbnail_cancellable(
            &source_path,
            &format!("{workshop_id}-direct-img"),
            ffmpeg,
            cancel,
        ) {
            resolved_preview = Some(thumb);
        }

    let has_preview = effective_type == "image" || resolved_preview.is_some();
    let final_preview = resolved_preview.unwrap_or_else(|| src_str.clone());
    let preview_clip = if effective_type == "video" {
        try_create_video_preview_clip_cancellable(
            &source_path,
            &format!("{workshop_id}-direct-video"),
            ffmpeg,
            use_hw_decode,
            cancel,
        )
    } else {
        None
    };

    let mut audio_paths = merge_audio_paths(None, &loose_audio);
    if audio_paths.is_none() && effective_type == "video" {
        if video_has_audio_stream_cancellable(&source_path, ffprobe, cancel) {
            audio_paths = Some(vec![strip_verbatim_prefix(&src_str)]);
        } else if !is_cancelled(cancel) {
            audio_paths = Some(Vec::new());
        }
    }

    let item = to_wallpaper_item(
        workshop_id,
        &title,
        &original_type,
        project_dir,
        ResolvedMediaAsset {
            media_type: effective_type.to_string(),
            source_path: src_str.clone(),
            preview_path: final_preview,
            media_info,
            asset_paths: vec![src_str],
            preview_video_path: preview_clip,
            audio_paths: None,
        },
        1,
        0,
        has_preview,
        folder_size,
        audio_paths,
    );

    let mut notes = Vec::new();
    if matches!(original_type.as_str(), "image" | "video")
        && !original_type.eq_ignore_ascii_case(effective_type)
    {
        notes.push(format!(
            "资料写的是{}，实际文件是{}，已自动纠正",
            if original_type == "video" {
                "视频"
            } else {
                "图片"
            },
            if effective_type == "video" {
                "视频"
            } else {
                "图片"
            }
        ));
    }
    if preview_path.is_none() {
        notes.push(if gen_video_preview {
            "没有 preview 文件，已从原视频生成本地首帧预览".to_string()
        } else {
            "没有 preview 文件，已保留原始媒体".to_string()
        });
    } else if gen_video_preview {
        notes.push("已从原视频生成清晰首帧预览".to_string());
    }

    let state = if notes.is_empty() {
        "success"
    } else {
        "warning"
    };
    let msg = if notes.is_empty() {
        "解析成功".to_string()
    } else {
        notes.join("；")
    };

    (
        vec![item],
        WallpaperScanEntry {
            workshop_id: workshop_id.to_string(),
            title,
            state: state.to_string(),
            message: msg,
            item_count: 1,
            workshop_directory: clean_path_str(project_dir),
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn to_wallpaper_item(
    workshop_id: &str,
    title: &str,
    original_type: &str,
    project_dir: &Path,
    asset: ResolvedMediaAsset,
    asset_count: usize,
    index: usize,
    has_preview: bool,
    folder_size: i64,
    audio_paths: Option<Vec<String>>,
) -> WallpaperItem {
    let id = if asset_count == 1 {
        workshop_id.to_string()
    } else {
        format!("{workshop_id}:{}:{}", asset.media_type, index + 1)
    };
    let mut item = WallpaperItem {
        id,
        workshop_id: workshop_id.to_string(),
        title: title.to_string(),
        item_type: asset.media_type,
        preview_path: strip_verbatim_prefix(&asset.preview_path),
        source_path: strip_verbatim_prefix(&asset.source_path),
        workshop_directory: clean_path_str(project_dir),
        original_type: original_type.to_string(),
        resolution: asset.media_info.resolution(),
        duration: asset.media_info.duration_seconds.map(format_duration),
        file_size: asset.media_info.file_size,
        asset_paths: Some(
            asset
                .asset_paths
                .into_iter()
                .map(|s| strip_verbatim_prefix(&s))
                .collect(),
        ),
        has_preview,
        preview_video_path: asset
            .preview_video_path
            .as_deref()
            .map(strip_verbatim_prefix),
        folder_size,
        audio_paths: audio_paths.map(|v| v.into_iter().map(|s| strip_verbatim_prefix(&s)).collect()),
        color_bucket: None,
        visual_fingerprint: None,
        subscribed_at: resolve_subscribed_at(project_dir, None),
    };
    enrich_item_visual_profile(&mut item);
    item
}

fn format_duration(seconds: f64) -> String {
    let total = seconds.round().max(0.0) as u64;
    let hrs = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hrs > 0 {
        format!("{hrs}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

fn has_large_transparent_cutout(path: &Path) -> bool {
    let Ok(img) = crate::image_capture::load_oriented_image(path) else { return false };
    let sample = img.resize_exact(32, 32, image::imageops::FilterType::Nearest).to_rgba8();
    let total = 32usize * 32usize;
    let transparent = sample.pixels().filter(|px| px[3] < 240).count();
    transparent * 4 >= total
}

fn find_preview(project_dir: &Path) -> Option<PathBuf> {
    let mut matches = Vec::new();
    let entries = fs::read_dir(project_dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().starts_with("preview.") {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        if matches!(
            ext.as_deref(),
            Some("jpg" | "jpeg" | "png" | "webp" | "gif")
        )
            && let Some(resolved) = resolve_existing_file(project_dir, name) {
                matches.push(resolved);
            }
    }
    matches.sort_by_key(|a| a.to_string_lossy().to_ascii_lowercase());
    matches.into_iter().next()
}

fn find_primary_source(project_dir: &Path, original_type: &str) -> Option<PathBuf> {
    if original_type == "scene"
        && let Some(scene) = resolve_existing_file(project_dir, "scene.pkg") {
            return Some(scene);
        }
    let entries = fs::read_dir(project_dir).ok()?;
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.starts_with("preview.") || !is_recognized_media_path(&p) {
            continue;
        }
        let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if best.as_ref().map(|b| len > b.0).unwrap_or(true) {
            best = Some((len, p));
        }
    }
    best.map(|b| PathBuf::from(clean_path_str(&b.1)))
}

pub fn resolve_existing_file(root_dir: &Path, relative_path: &str) -> Option<PathBuf> {
    let trimmed = relative_path.trim();
    if trimmed.is_empty() || Path::new(trimmed).is_absolute() {
        return None;
    }
    let root_canon = fs::canonicalize(root_dir).ok()?;
    let rel_norm = trimmed.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR);
    let cand = fs::canonicalize(root_canon.join(rel_norm)).ok()?;
    if !cand.starts_with(&root_canon) || !cand.is_file() {
        return None;
    }
    // Preserve lexical path under `root_dir` so NTFS Junction migrations keep consistent roots.
    let rel_inside = cand.strip_prefix(&root_canon).ok()?;
    Some(PathBuf::from(clean_path_str(&root_dir.join(rel_inside))))
}

fn discover_project_audio(project_dir: &Path) -> Vec<String> {
    let mut list: Vec<(u64, String)> = Vec::new();
    let mut stack = vec![(project_dir.to_path_buf(), 0u32)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if is_reparse_point(&p) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                if depth < 12 {
                    stack.push((p, depth + 1));
                }
            } else if meta.is_file() {
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase());
                if matches!(ext.as_deref(), Some("mp3" | "ogg" | "wav" | "flac" | "m4a")) {
                    let len = meta.len();
                    if len >= 64 * 1024 {
                        list.push((len, clean_path_str(&p)));
                    }
                }
            }
        }
    }
    list.sort_by_key(|a| std::cmp::Reverse(a.0));
    list.into_iter().take(6).map(|(_, p)| p).collect()
}

fn merge_audio_paths(extracted: Option<Vec<String>>, loose: &[String]) -> Option<Vec<String>> {
    let mut merged = Vec::new();
    let mut seen = HashSet::new();
    if let Some(ext) = extracted {
        for p in ext {
            if Path::new(&p).is_file() && seen.insert(p.to_ascii_lowercase()) {
                merged.push(p);
            }
        }
    }
    for p in loose {
        if Path::new(p).is_file() && seen.insert(p.to_ascii_lowercase()) {
            merged.push(p.clone());
        }
    }
    if merged.is_empty() {
        None
    } else {
        Some(merged)
    }
}

fn is_image_preview(p: &Path) -> bool {
    p.is_file() && detect_media_type(p) == Some("image")
}

fn file_sig(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some((meta.len(), mtime_ms))
}

fn is_legacy_square_path(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    lower.ends_with("-img-thumb-v2.jpg")
        || lower.ends_with("-square-v3.jpg")
        || lower.ends_with("-480p-v1.mp4")
}

fn item_media_cache_key(it: &WallpaperItem, proj_dir: &str, item_idx: usize) -> String {
    let proj_norm = normalize_project_key(proj_dir);
    let src_norm = normalize_project_key(&it.source_path);
    let in_proj = !proj_norm.is_empty() && src_norm.starts_with(&proj_norm);
    if !in_proj {
        if it.item_type == "video" {
            format!("{}-scene-video-{}", it.workshop_id, item_idx + 1)
        } else {
            format!("{}-scene-img-{}", it.workshop_id, item_idx + 1)
        }
    } else if it.item_type == "video" {
        format!("{}-direct-video", it.workshop_id)
    } else {
        format!("{}-direct-img", it.workshop_id)
    }
}

fn can_reuse_cached(
    cached: &WallpaperScanCacheProject,
    workshop_id: &str,
    _has_ffmpeg: bool,
    project_dir: &str,
) -> bool {
    if cached.workshop_id != workshop_id
        || cached.type_override.is_some()
        || cached.items.is_empty()
    {
        return false;
    }
    let proj_path = Path::new(project_dir);
    if let Some(expected_pj) = cached.project_json_sig
        && file_sig(&proj_path.join("project.json")) != Some(expected_pj) {
            return false;
        }
    if let Some(expected_src) = cached.source_sig
        && file_sig(Path::new(&cached.items[0].source_path)) != Some(expected_src) {
            return false;
        }
    if let Some(expected_pkg) = cached.pkg_sig
        && file_sig(&proj_path.join("scene.pkg")) != Some(expected_pkg) {
            return false;
        }
    cached.items.iter().all(|item| {
        item.workshop_id == workshop_id
            && Path::new(&item.source_path).is_file()
            && item
                .asset_paths
                .as_ref()
                .map(|a| a.iter().all(|p| Path::new(p).is_file()))
                .unwrap_or(true)
            && item
                .audio_paths
                .as_ref()
                .map(|a| a.iter().all(|p| Path::new(p).is_file()))
                .unwrap_or(true)
    })
}

fn normalize_project_key(project_dir: &str) -> String {
    strip_verbatim_prefix(&clean_path_str(Path::new(project_dir)))
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

fn try_save_catalog(
    items: &[WallpaperItem],
    entries: &[WallpaperScanEntry],
    live_projects: &HashMap<String, (String, String)>,
    catalog_path: &Path,
) {
    let mut entry_by_ws: HashMap<String, WallpaperScanEntry> = HashMap::new();
    for e in entries {
        if matches!(e.state.as_str(), "success" | "warning") {
            entry_by_ws.insert(e.workshop_id.clone(), e.clone());
        }
    }

    let mut grouped: HashMap<String, Vec<WallpaperItem>> = HashMap::new();
    for item in items {
        let key = normalize_project_key(&item.workshop_directory);
        if !key.is_empty() {
            grouped.entry(key).or_default().push(item.clone());
        }
    }

    let mut projects = Vec::new();
    for (key, proj_items) in grouped {
        let Some((ws_id, orig_dir)) = live_projects.get(&key) else {
            continue;
        };
        let Some(mut entry) = entry_by_ws.get(ws_id).cloned() else {
            continue;
        };
        let proj_path = Path::new(orig_dir);
        let project_json_sig = file_sig(&proj_path.join("project.json"));
        let source_sig = proj_items.first().and_then(|it| file_sig(Path::new(&it.source_path)));
        let pkg_sig = file_sig(&proj_path.join("scene.pkg"));
        entry.item_count = proj_items.len();
        projects.push(WallpaperScanCacheProject {
            workshop_id: ws_id.clone(),
            project_directory: orig_dir.clone(),
            type_override: None,
            items: proj_items,
            entry,
            project_json_sig,
            source_sig,
            pkg_sig,
            cached_scene_layers: None,
            cached_runnable: None,
            cached_extra: None,
        });
    }

    if let Some(dir) = catalog_path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let cache = WallpaperScanCache {
        version: WallpaperScanCache::CURRENT_VERSION,
        projects,
    };
    if let Ok(bytes) = serde_json::to_vec(&cache) {
        let tmp = catalog_path.with_extension(format!("{}.tmp", std::process::id()));
        if fs::write(&tmp, bytes).is_ok()
            && fs::rename(&tmp, catalog_path).is_err() {
                let _ = fs::remove_file(catalog_path);
                let _ = fs::rename(&tmp, catalog_path);
            }
        let _ = fs::remove_file(tmp);
    }
}

#[cfg(test)]
mod phase1_tests {
    use super::*;

    #[test]
    fn acf_parser_handles_multiline_and_single_line_blocks() {
        let acf = r#"
        "AppWorkshop"
        {
            "WorkshopItemDetails"
            {
                "3009657615"
                {
                    "timeupdated" "1730000001"
                }
                "3572877776" { "timeupdated" "1730000002" "manifest" "99" }
            }
        }
        "#;
        let parsed = parse_steam_workshop_acf_text(acf);
        assert_eq!(parsed.get("3009657615"), Some(&1730000001));
        assert_eq!(parsed.get("3572877776"), Some(&1730000002));
    }

    #[test]
    fn offline_vault_classification_assigns_expected_priority() {
        let base = std::env::temp_dir().join(format!("wp_vault_cls_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let vault = base.join("离线永久保险箱");
        let item = vault.join("测试壁纸 [3486806915]");
        fs::create_dir_all(&item).unwrap();
        fs::write(item.join("project.json"), b"{}").unwrap();
        assert_eq!(
            classify_scannable_project_dir(&vault, &item),
            Some(("3486806915".to_string(), 1))
        );
        let partial = vault.join(".测试壁纸 [3486806915].partial_123");
        fs::create_dir_all(&partial).unwrap();
        fs::write(partial.join("project.json"), b"{}").unwrap();
        assert_eq!(classify_scannable_project_dir(&vault, &partial), None);
        let _ = fs::remove_dir_all(&base);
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
        let p_good = ws.join("1001");
        let p_trav = ws.join("1002");
        let p_bad = ws.join("1003");
        fs::create_dir_all(&p_good).unwrap();
        fs::create_dir_all(&p_trav).unwrap();
        fs::create_dir_all(&p_bad).unwrap();

        let img = image::RgbaImage::from_pixel(32, 32, image::Rgba([20, 40, 200, 255]));
        img.save(p_good.join("wall.png")).unwrap();
        fs::write(
            p_good.join("project.json"),
            r#"{"title":"Valid Img","type":"image","file":"wall.png"}"#,
        )
        .unwrap();

        fs::write(ws.join("outside.png"), b"fake").unwrap();
        fs::write(
            p_trav.join("project.json"),
            r#"{"title":"Bad Traversal","type":"image","file":"../outside.png"}"#,
        )
        .unwrap();
        fs::write(p_bad.join("project.json"), b"{invalid").unwrap();

        let catalog = base.join("catalog.json");
        let res = scan_wallpapers(
            &[ws.to_string_lossy().into_owned()],
            true,
            true,
            false,
            false,
            Some(&catalog),
            None,
            |_| {},
            |_| {},
        );
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].workshop_id, "1001");
        assert!(!res.items[0].source_path.starts_with(r"\\?\"));
        assert!(!res.items[0].preview_path.starts_with(r"\\?\"));
        assert!(res.report.failed_projects >= 2);
        // Modifying project.json must invalidate scan cache reuse
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(
            p_good.join("project.json"),
            r#"{"title":"Updated Title","type":"image","file":"wall.png"}"#,
        )
        .unwrap();
        let res2 = scan_wallpapers(
            &[ws.to_string_lossy().into_owned()],
            true,
            true,
            false,
            false,
            Some(&catalog),
            None,
            |_| {},
            |_| {},
        );
        assert_eq!(res2.items.len(), 1);
        assert_eq!(res2.items[0].title, "Updated Title");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn strip_verbatim_removes_windows_unc_and_drive_prefixes() {
        assert_eq!(
            strip_verbatim_prefix(r"\\?\C:\Steam\steamapps\workshop\content\431960\preview.gif"),
            r"C:\Steam\steamapps\workshop\content\431960\preview.gif"
        );
        assert_eq!(
            strip_verbatim_prefix(r"\\?\UNC\server\share\file.png"),
            r"\\server\share\file.png"
        );
    }

    #[test]
    fn optional_local_workshop_smoke_test_produces_clean_non_verbatim_previews() {
        let Ok(raw_dirs) = std::env::var("WALLPULL_TEST_WORKSHOP_DIRS") else {
            return;
        };
        let dirs: Vec<PathBuf> = raw_dirs
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        if dirs.is_empty() {
            return;
        }
        let ffmpeg = find_executable("ffmpeg.exe");
        let ffprobe = find_executable("ffprobe.exe");
        if ffmpeg.is_none() || ffprobe.is_none() {
            return;
        }
        for dir in &dirs {
            let ws_id = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("sample");
            let (items, entry) = try_read_project(
                ws_id,
                dir,
                true,
                ffmpeg.as_deref(),
                ffprobe.as_deref(),
                true,
                None,
            );
            assert_eq!(items.len(), 1, "expected 1 item for {ws_id}, got entry: {:?}", entry);
            let item = &items[0];
            assert_eq!(item.item_type, "video");
            assert!(!item.source_path.starts_with(r"\\?\"));
            assert!(!item.preview_path.starts_with(r"\\?\"));
            assert!(!item.workshop_directory.starts_with(r"\\?\"));
            assert!(
                item.preview_path.to_ascii_lowercase().ends_with("-aspect-v6.jpg"),
                "expected clean extracted aspect-preserving frame for {ws_id}, got {}",
                item.preview_path
            );
            let dims = image::image_dimensions(&item.preview_path).expect("valid preview jpg");
            assert!(dims.0 > 0 && dims.1 > 0 && dims.0 <= 1920 && dims.1 <= 1920);
            let clip = item.preview_video_path.as_deref().expect("expected aspect clip");
            assert!(clip.to_ascii_lowercase().ends_with("-aspect-v4.mp4"));
            assert!(Path::new(clip).is_file());
        }
    }
}
