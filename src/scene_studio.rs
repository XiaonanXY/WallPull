use crate::models::{SceneLayerGroup, SceneLayerItem, SceneLayerManifest, canonical_path_key};
use crate::tex::{
    DecodedTexRgba, encode_rgba_to_png_bytes, inspect_tex_header, try_decode_to_rgba,
    write_rgba_to_png_with_mode,
};
use rayon::prelude::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy)]
pub struct PkgSlice {
    pub abs_offset: u64,
    pub length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendKind {
    Translucent,
    Opaque,
    Additive,
}

#[derive(Debug, Clone, Copy)]
struct WorldTransform {
    x: f32,
    y: f32,
    scale_x: f32,
    scale_y: f32,
    angle_z: f32,
    alpha: f32,
    color: (f32, f32, f32),
}

#[derive(Debug, Clone)]
struct SceneNode {
    id: i32,
    parent_id: Option<i32>,
    attachment: Option<String>,
    name: String,
    visible: bool,
    image_model_path: Option<String>,
    instance_tex0: Option<String>,
    has_particle: bool,
    has_text: bool,
    origin_x: f32,
    origin_y: f32,
    scale_x: f32,
    scale_y: f32,
    angle_z: f32,
    size: Option<(f32, f32)>,
    alpha: f32,
    color: (f32, f32, f32),
}

#[derive(Debug, Clone)]
struct PuppetVertex {
    x: f32,
    y: f32,
    u: f32,
    v: f32,
}

#[derive(Debug, Clone)]
struct PuppetMesh {
    vertices: Vec<PuppetVertex>,
    indices: Vec<u16>,
}

#[derive(Debug, Clone)]
struct ResolvedLayer {
    node_id: i32,
    root_ancestor_id: Option<i32>,
    display_name: String,
    default_visible: bool,
    is_workshop_effect: bool,
    tex_path: String,
    tex_slice: PkgSlice,
    puppet_mdl_path: Option<String>,
    puppet_slice: Option<PkgSlice>,
    blend_mode: BlendKind,
    explicit_size: Option<(f32, f32)>,
    world: WorldTransform,
}

pub struct SceneStudioSession {
    scene_package_path: PathBuf,
    canvas_width: i32,
    canvas_height: i32,
    world_scale: f32,
    layers: Vec<ResolvedLayer>,
    pub manifest: SceneLayerManifest,
    cache: Mutex<SessionRenderCache>,
}

struct SessionRenderCache {
    decoded_tex: HashMap<String, Arc<DecodedTexRgba>>,
    puppet_meshes: HashMap<String, Option<Arc<PuppetMesh>>>,
    cached_bytes: usize,
}

pub struct StudioRenderResult {
    pub width: i32,
    pub height: i32,
    pub has_pixels: bool,
}

type DecodedAssetsBatch = (
    Vec<(String, Arc<DecodedTexRgba>)>,
    Vec<(String, Option<Arc<PuppetMesh>>)>,
);
type ParsedSceneHeader = (i32, i32, HashMap<i32, String>, Vec<ResolvedLayer>);

struct CanvasTarget<'a> {
    buf: &'a mut [u8],
    w: i32,
    h: i32,
    scale: f32,
}

const EFFECT_KEYWORDS: &[&str] = &[
    "flare", "lense", "lens", "glow", "bloom", "light", "ray", "particle", "ripple", "dust",
    "rain", "snow", "spark", "fog", "mist", "overlay", "光效", "炫光", "光晕", "光斑", "粒子",
    "水波", "雨滴", "飘雪", "滤镜",
];
const PART_SUFFIX_TOKENS: &[&str] = &[
    "发颌", "发头", "发下", "发左", "发右", "发间", "长发", "刘海", "呆毛", "蝴蝶结", "身体",
    "眉毛", "上眉", "眼眼", "右手", "左手", "右耳", "左耳", "阴影", "高光", "发", "头", "脸", "眼",
    "眉", "嘴", "口", "耳", "鼻", "手", "臂", "身", "胸", "腰", "腿", "脚", "裙", "衣", "领", "袖",
    "鞋", "袜", "饰", "hair", "head", "face", "body", "eye", "eyes", "brow", "bang", "arm", "hand",
    "leg", "foot", "dress", "ribbon", "ear", "mouth", "shadow", "back",
];

fn inspectable_cache() -> &'static Mutex<HashMap<String, (u128, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (u128, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn strip_trailing_copy_tokens(mut s: &str) -> &str {
    loop {
        let prev_len = s.len();
        s = s.trim_end_matches(|c: char| c.is_whitespace() || c == '.' || c.is_ascii_digit());
        if let Some(rest) = s.strip_suffix("副本").or_else(|| s.strip_suffix("拷贝")) {
            s = rest;
        } else if s.len() >= 4
            && s.is_char_boundary(s.len() - 4)
            && s[s.len() - 4..].eq_ignore_ascii_case("copy")
        {
            s = &s[..s.len() - 4];
        }
        if s.len() == prev_len {
            return s;
        }
    }
}

/// Dedicated compute pool for interactive Layer Studio decode & compositing so background
/// LocalSend / scanner / `scene.pkg` extraction can never starve 4K layer preview opening.
fn studio_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(2, 8);
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("wallpull-studio-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

pub fn try_read_pkg_header(pkg_file: &mut File) -> Option<HashMap<String, PkgSlice>> {
    crate::pkg::read_pkg_entry_map(pkg_file)
}

pub fn has_inspectable_2d_scene(workshop_dir: &str) -> bool {
    if workshop_dir.trim().is_empty() {
        return false;
    }
    let scene_pkg = Path::new(workshop_dir).join("scene.pkg");
    let Ok(meta) = std::fs::metadata(&scene_pkg) else {
        return false;
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let key = canonical_path_key(&scene_pkg.to_string_lossy());
    if let Ok(g) = inspectable_cache().lock()
        && let Some(&(cm, res)) = g.get(&key)
        && cm == mtime
    {
        return res;
    }
    let result = File::open(&scene_pkg)
        .ok()
        .and_then(|mut f| {
            let map = try_read_pkg_header(&mut f)?;
            try_parse_scene_header(&mut f, &map, false).map(|_| true)
        })
        .unwrap_or(false);
    if let Ok(mut g) = inspectable_cache().lock() {
        if g.len() > 2048 {
            g.clear();
        }
        g.insert(key, (mtime, result));
    }
    result
}

pub fn open_studio_session(scene_package_path: &Path) -> Option<SceneStudioSession> {
    if !scene_package_path.is_file() {
        return None;
    }
    let mut file = File::open(scene_package_path).ok()?;
    let entry_map = try_read_pkg_header(&mut file)?;
    let (ortho_w, ortho_h, root_names, layers) =
        try_parse_scene_header(&mut file, &entry_map, true)?;
    let (canvas_width, canvas_height, world_scale) =
        probe_effective_canvas(&mut file, ortho_w, ortho_h, &layers);
    let manifest = build_manifest(
        ortho_w,
        ortho_h,
        canvas_width,
        canvas_height,
        &layers,
        &root_names,
    );
    Some(SceneStudioSession {
        scene_package_path: scene_package_path.to_path_buf(),
        canvas_width,
        canvas_height,
        world_scale,
        layers,
        manifest,
        cache: Mutex::new(SessionRenderCache {
            decoded_tex: HashMap::new(),
            puppet_meshes: HashMap::new(),
            cached_bytes: 0,
        }),
    })
}

/// Inspects 96-byte `.tex` headers of visible hero layers (`>= 50%` of orthogonal projection) so scenes
/// upgraded in-place to 4K composite and export at full 4K resolution instead of downsampling back to 1080p.
fn probe_effective_canvas(
    pkg_file: &mut File,
    base_w: i32,
    base_h: i32,
    layers: &[ResolvedLayer],
) -> (i32, i32, f32) {
    if base_w <= 0 || base_h <= 0 {
        return (base_w, base_h, 1.0);
    }
    let (min_hero_w, min_hero_h) = (base_w as f32 * 0.5, base_h as f32 * 0.5);
    let mut seen = HashSet::new();
    let mut slices = Vec::new();
    for l in layers
        .iter()
        .filter(|l| l.default_visible && !l.is_workshop_effect)
    {
        if let Some((ew, eh)) = l.explicit_size
            && (ew * l.world.scale_x.abs() < min_hero_w
                || eh * l.world.scale_y.abs() < min_hero_h)
        {
            continue;
        }
        let key = l.tex_path.to_ascii_lowercase();
        if seen.insert(key.clone()) {
            slices.push((key, l.tex_slice));
        }
    }
    if slices.is_empty() {
        return (base_w, base_h, 1.0);
    }
    slices.sort_unstable_by_key(|(_, s)| s.abs_offset);
    let mut hdr_dims = HashMap::with_capacity(slices.len());
    let mut prefix = [0u8; 96];
    for (key, slice) in slices {
        let len = slice.length.min(prefix.len());
        if len < 32 || pkg_file.seek(SeekFrom::Start(slice.abs_offset)).is_err() {
            continue;
        }
        if pkg_file.read_exact(&mut prefix[..len]).is_ok()
            && let Some(h) = inspect_tex_header(&prefix[..len])
            && !h.is_sprite_sheet
            && !h.is_video_mp4
            && h.image_width > 0
            && h.image_height > 0
        {
            hdr_dims.insert(key, (h.image_width as f32, h.image_height as f32));
        }
    }
    let mut boost = 1.0f32;
    for l in layers
        .iter()
        .filter(|l| l.default_visible && !l.is_workshop_effect)
    {
        let Some(&(tw, th)) = hdr_dims.get(&l.tex_path.to_ascii_lowercase()) else {
            continue;
        };
        let (bw, bh) = l.explicit_size.unwrap_or((tw, th));
        let (sw, sh) = (bw * l.world.scale_x.abs(), bh * l.world.scale_y.abs());
        if sw >= min_hero_w && sh >= min_hero_h {
            boost = boost.max((tw / sw).min(th / sh));
        }
    }
    let max_side_cap = 7680.0_f32.max(base_w.max(base_h) as f32) / (base_w.max(base_h) as f32);
    let max_px_cap = (16_777_216.0 / ((base_w as f64) * (base_h as f64))).sqrt() as f32;
    let boost = boost.min(4.0).min(max_side_cap).min(max_px_cap.max(1.0));
    if boost <= 1.02 {
        return (base_w, base_h, 1.0);
    }
    let eff_w = (((base_w as f32 * boost).round() as i32) & !1).max(base_w);
    let sf = eff_w as f32 / base_w as f32;
    let eff_h = (((base_h as f32 * sf).round() as i32) & !1).max(base_h);
    (eff_w, eff_h, sf)
}

fn decode_assets_parallel(
    pkg_file: &mut File,
    mut tex_reqs: Vec<(String, PkgSlice)>,
    mut puppet_reqs: Vec<(String, PkgSlice)>,
) -> DecodedAssetsBatch {
    tex_reqs.sort_unstable_by_key(|(_, s)| s.abs_offset);
    puppet_reqs.sort_unstable_by_key(|(_, s)| s.abs_offset);
    let raw_tex: Vec<_> = tex_reqs
        .into_iter()
        .filter_map(|(k, s)| read_slice(pkg_file, s).map(|b| (k, b)))
        .collect();
    let raw_pup: Vec<_> = puppet_reqs
        .into_iter()
        .filter_map(|(k, s)| read_slice(pkg_file, s).map(|b| (k, b)))
        .collect();
    rayon::join(
        || {
            raw_tex
                .into_par_iter()
                .filter_map(|(k, b)| try_decode_to_rgba(&b).map(|d| (k, Arc::new(d))))
                .collect()
        },
        || {
            raw_pup
                .into_par_iter()
                .map(|(k, b)| (k, try_parse_puppet_mesh(&b).map(Arc::new)))
                .collect()
        },
    )
}

pub fn try_composite_2d_scene(
    pkg_file: &mut File,
    entry_map: &HashMap<String, PkgSlice>,
    output_png_path: &Path,
) -> bool {
    let Some((ortho_w, ortho_h, _, all_layers)) = try_parse_scene_header(pkg_file, entry_map, false)
    else {
        return false;
    };
    let visible: Vec<&ResolvedLayer> = all_layers.iter().filter(|l| l.default_visible).collect();
    if visible.len() < 2 {
        return false;
    }
    let (canvas_w, canvas_h, world_scale) =
        probe_effective_canvas(pkg_file, ortho_w, ortho_h, &all_layers);

    let mut seen_pup = HashSet::new();
    let mut pup_reqs = Vec::new();
    for l in &visible {
        if let (Some(ps), Some(pp)) = (l.puppet_slice, l.puppet_mdl_path.as_deref()) {
            let pk = pp.to_ascii_lowercase();
            if seen_pup.insert(pk.clone()) {
                pup_reqs.push((pk, ps));
            }
        }
    }
    let (_, puppet_list) = decode_assets_parallel(pkg_file, Vec::new(), pup_reqs);
    let puppet_map: HashMap<_, _> = puppet_list.into_iter().collect();

    let mut canvas = vec![0u8; (canvas_w as usize) * (canvas_h as usize) * 4];
    let (mut drawn_count, mut has_true_overlay) = (0usize, false);

    // Decode & composite in bounded 24-layer batches to cap peak RGBA RAM on 125+ layer 4K scenes.
    const BATCH_SIZE: usize = 24;
    for (batch_idx, chunk) in visible.chunks(BATCH_SIZE).enumerate() {
        let mut seen_tex = HashSet::new();
        let mut tex_reqs = Vec::with_capacity(chunk.len());
        for l in chunk {
            let tk = l.tex_path.to_ascii_lowercase();
            if seen_tex.insert(tk.clone()) {
                tex_reqs.push((tk, l.tex_slice));
            }
        }
        let (decoded_list, _) = decode_assets_parallel(pkg_file, tex_reqs, Vec::new());
        let tex_map: HashMap<_, _> = decoded_list.into_iter().collect();
        for (rel_idx, layer) in chunk.iter().enumerate() {
            let idx = batch_idx * BATCH_SIZE + rel_idx;
            let Some(tex) = tex_map.get(&layer.tex_path.to_ascii_lowercase()) else {
                if idx == 0 {
                    return false;
                }
                continue;
            };
            let puppet = layer
                .puppet_mdl_path
                .as_deref()
                .and_then(|p| puppet_map.get(&p.to_ascii_lowercase()))
                .and_then(|o| o.as_deref());
            let mut target = CanvasTarget {
                buf: &mut canvas,
                w: canvas_w,
                h: canvas_h,
                scale: world_scale,
            };
            if render_single_layer(&mut target, layer, tex, puppet, &mut has_true_overlay, drawn_count) {
                drawn_count += 1;
            }
        }
    }
    if drawn_count < 2 || !has_true_overlay {
        return false;
    }
    for px in canvas.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    write_rgba_to_png_with_mode(output_png_path, &canvas, canvas_w, canvas_w, canvas_h, true).is_ok()
}

impl SceneStudioSession {
    pub fn render_subset_to_png_bytes(
        &self,
        visible_layer_indices: &HashSet<usize>,
        max_dimension: i32,
        preserve_transparency: bool,
        trim_transparent_bounds: bool,
    ) -> Result<(Vec<u8>, StudioRenderResult), String> {
        let (rgba, width, height, has_pixels) = self.render_subset_rgba(
            visible_layer_indices,
            max_dimension,
            preserve_transparency,
            trim_transparent_bounds,
        )?;
        let bytes = encode_rgba_to_png_bytes(&rgba, width, width, height, max_dimension > 0)
            .map_err(|e| format!("内存编码 PNG 失败：{e}"))?;
        Ok((
            bytes,
            StudioRenderResult {
                width,
                height,
                has_pixels,
            },
        ))
    }

    /// Direct RGBA sub-rect crop + single PNG encode (avoids 4K PNG encode -> decode -> re-encode round-trip).
    #[allow(dead_code)]
    pub fn render_cropped_subset_to_png_bytes(
        &self,
        visible_layer_indices: &HashSet<usize>,
        preserve_transparency: bool,
        trim_transparent_bounds: bool,
        rect: (f64, f64, f64, f64),
    ) -> Result<(Vec<u8>, u32, u32), String> {
        let (rgba, width, height, has_pixels) = self.render_subset_rgba(
            visible_layer_indices,
            0,
            preserve_transparency,
            trim_transparent_bounds,
        )?;
        if !has_pixels || width <= 0 || height <= 0 {
            return Err("当前勾选图层画面为空，请至少保留一个可见图层。".to_string());
        }
        let (px, py, pw, ph) = crate::image_capture::compute_pixel_crop_rect(
            width as u32,
            height as u32,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
        );
        let start = ((py as usize) * (width as usize) + (px as usize)) * 4;
        let bytes = encode_rgba_to_png_bytes(&rgba[start..], width, pw as i32, ph as i32, false)
            .map_err(|e| format!("编码裁切 PNG 失败：{e}"))?;
        Ok((bytes, pw, ph))
    }

    pub fn render_subset_to_png(
        &self,
        output_png_path: &Path,
        visible_layer_indices: &HashSet<usize>,
        max_dimension: i32,
        preserve_transparency: bool,
        trim_transparent_bounds: bool,
    ) -> Result<StudioRenderResult, String> {
        let (rgba, width, height, has_pixels) = self.render_subset_rgba(
            visible_layer_indices,
            max_dimension,
            preserve_transparency,
            trim_transparent_bounds,
        )?;
        write_rgba_to_png_with_mode(output_png_path, &rgba, width, width, height, max_dimension > 0)
            .map_err(|e| format!("写入 PNG 失败：{e}"))?;
        Ok(StudioRenderResult {
            width,
            height,
            has_pixels,
        })
    }

    fn render_subset_rgba(
        &self,
        visible_layer_indices: &HashSet<usize>,
        max_dimension: i32,
        preserve_transparency: bool,
        trim_transparent_bounds: bool,
    ) -> Result<(Vec<u8>, i32, i32, bool), String> {
        match studio_pool() {
            Some(pool) => pool.install(|| {
                self.render_subset_rgba_inner(
                    visible_layer_indices,
                    max_dimension,
                    preserve_transparency,
                    trim_transparent_bounds,
                )
            }),
            None => self.render_subset_rgba_inner(
                visible_layer_indices,
                max_dimension,
                preserve_transparency,
                trim_transparent_bounds,
            ),
        }
    }

    fn render_subset_rgba_inner(
        &self,
        visible_layer_indices: &HashSet<usize>,
        max_dimension: i32,
        preserve_transparency: bool,
        trim_transparent_bounds: bool,
    ) -> Result<(Vec<u8>, i32, i32, bool), String> {
        let max_side = self.canvas_width.max(self.canvas_height);
        let (scale_factor, out_w, out_h) = if max_dimension > 0 && max_side > max_dimension {
            let sf = max_dimension as f32 / max_side as f32;
            (
                self.world_scale * sf,
                (self.canvas_width as f32 * sf).round().max(64.0) as i32,
                (self.canvas_height as f32 * sf).round().max(64.0) as i32,
            )
        } else {
            (self.world_scale, self.canvas_width, self.canvas_height)
        };

        let (mut seen_tex, mut seen_pup, mut missing_tex, mut missing_puppets) =
            (HashSet::new(), HashSet::new(), Vec::new(), Vec::new());
        {
            let guard = self.cache.lock().map_err(|_| "拆解台渲染锁异常。".to_string())?;
            for (_, l) in self
                .layers
                .iter()
                .enumerate()
                .filter(|(i, _)| visible_layer_indices.contains(i))
            {
                let tk = l.tex_path.to_ascii_lowercase();
                if !guard.decoded_tex.contains_key(&tk) && seen_tex.insert(tk.clone()) {
                    missing_tex.push((tk, l.tex_slice));
                }
                if let (Some(ps), Some(pp)) = (l.puppet_slice, l.puppet_mdl_path.as_deref()) {
                    let pk = pp.to_ascii_lowercase();
                    if !guard.puppet_meshes.contains_key(&pk) && seen_pup.insert(pk.clone()) {
                        missing_puppets.push((pk, ps));
                    }
                }
            }
        }
        let (decoded_tex_batch, parsed_puppets) =
            if !missing_tex.is_empty() || !missing_puppets.is_empty() {
                let mut f = File::open(&self.scene_package_path)
                    .map_err(|e| format!("无法打开 scene.pkg：{e}"))?;
                decode_assets_parallel(&mut f, missing_tex, missing_puppets)
            } else {
                (Vec::new(), Vec::new())
            };

        let (mut local_tex, mut render_plan) = (HashMap::new(), Vec::new());
        {
            let mut guard = self.cache.lock().map_err(|_| "拆解台渲染锁异常。".to_string())?;
            for (k, tex_arc) in decoded_tex_batch {
                if guard.decoded_tex.contains_key(&k) {
                    continue;
                }
                let len = tex_arc.rgba.len();
                if guard.cached_bytes + len <= 1536 * 1024 * 1024 {
                    guard.cached_bytes += len;
                    guard.decoded_tex.insert(k, tex_arc);
                } else {
                    local_tex.insert(k, tex_arc);
                }
            }
            for (k, p) in parsed_puppets {
                guard.puppet_meshes.entry(k).or_insert(p);
            }
            for (i, l) in self
                .layers
                .iter()
                .enumerate()
                .filter(|(i, _)| visible_layer_indices.contains(i))
            {
                let tk = l.tex_path.to_ascii_lowercase();
                let Some(tex) = guard
                    .decoded_tex
                    .get(&tk)
                    .or_else(|| local_tex.get(&tk))
                    .cloned()
                else {
                    continue;
                };
                let puppet = l
                    .puppet_mdl_path
                    .as_deref()
                    .and_then(|m| guard.puppet_meshes.get(&m.to_ascii_lowercase()))
                    .and_then(|o| o.as_ref())
                    .cloned();
                render_plan.push((i, tex, puppet));
            }
        }

        let mut canvas = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
        let (mut dummy_overlay, mut drawn_count) = (false, 0usize);
        let mut target = CanvasTarget {
            buf: &mut canvas,
            w: out_w,
            h: out_h,
            scale: scale_factor,
        };
        for (i, tex, puppet) in &render_plan {
            if render_single_layer(
                &mut target,
                &self.layers[*i],
                tex,
                puppet.as_deref(),
                &mut dummy_overlay,
                drawn_count,
            ) {
                drawn_count += 1;
            }
        }
        if !preserve_transparency {
            for px in canvas.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        if preserve_transparency && trim_transparent_bounds {
            return Ok(match try_trim_transparent_canvas(&canvas, out_w, out_h, 16) {
                Some((trimmed, tw, th)) => (trimmed, tw, th, true),
                None => (canvas, out_w, out_h, false),
            });
        }
        let has_pixels = drawn_count > 0 && canvas.as_chunks::<4>().0.iter().any(|px| px[3] > 2);
        Ok((canvas, out_w, out_h, has_pixels))
    }
}

fn read_slice(f: &mut File, slice: PkgSlice) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(slice.abs_offset)).ok()?;
    let mut buf = vec![0u8; slice.length];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn try_parse_scene_header(
    pkg_file: &mut File,
    entry_map: &HashMap<String, PkgSlice>,
    include_workshop_models: bool,
) -> Option<ParsedSceneHeader> {
    let scene_slice = *entry_map.get("scene.json")?;
    if scene_slice.length == 0 || scene_slice.length > 16 * 1024 * 1024 {
        return None;
    }
    let root: Value = serde_json::from_slice(&read_slice(pkg_file, scene_slice)?).ok()?;
    let ortho = root.get("general")?.get("orthogonalprojection")?;
    let (canvas_w, canvas_h) = (
        ortho.get("width")?.as_i64()? as i32,
        ortho.get("height")?.as_i64()? as i32,
    );
    if !(256..=8192).contains(&canvas_w) || !(256..=8192).contains(&canvas_h) {
        return None;
    }
    let objects = root.get("objects")?.as_array()?;

    let (mut raw_objects, mut by_id, mut root_names) = (
        Vec::with_capacity(objects.len()),
        HashMap::with_capacity(objects.len()),
        HashMap::new(),
    );
    for obj in objects {
        let id = obj.get("id").and_then(Value::as_i64).unwrap_or(-1) as i32;
        let parent_id = obj.get("parent").and_then(Value::as_i64).map(|p| p as i32);
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let (def_x, def_y) = if parent_id.is_none() {
            (canvas_w as f32 * 0.5, canvas_h as f32 * 0.5)
        } else {
            (0.0, 0.0)
        };
        let ((ox, oy), (sx, sy)) = (
            read_vec2(obj, "origin", def_x, def_y),
            read_vec2(obj, "scale", 1.0, 1.0),
        );
        let node = SceneNode {
            id,
            parent_id,
            attachment: obj
                .get("attachment")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            name: name.clone(),
            visible: read_bool(obj, "visible", true),
            image_model_path: obj
                .get("image")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            instance_tex0: obj
                .pointer("/instance/textures/0")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            has_particle: obj.get("particle").is_some(),
            has_text: obj.get("text").is_some(),
            origin_x: ox,
            origin_y: oy,
            scale_x: sx,
            scale_y: sy,
            angle_z: read_vec3_z(obj, "angles", 0.0),
            size: read_opt_vec2(obj, "size"),
            alpha: read_float(obj, "alpha", 1.0),
            color: read_color3(obj, "color"),
        };
        if id >= 0 {
            if !name.trim().is_empty() {
                root_names.insert(id, name.trim().to_string());
            }
            by_id.insert(id, node.clone());
        }
        raw_objects.push(node);
    }

    let mut json_cache: HashMap<String, Option<Value>> = HashMap::new();
    let mut read_json = |pkg: &mut File, key: &str| -> Option<Value> {
        if let Some(c) = json_cache.get(key) {
            return c.clone();
        }
        let val = entry_map
            .get(key)
            .filter(|s| s.length <= 256 * 1024)
            .and_then(|&s| read_slice(pkg, s))
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        json_cache.insert(key.to_string(), val.clone());
        val
    };

    let mut parent_attachments: HashMap<i32, HashMap<String, [f32; 2]>> = HashMap::new();
    for node in &mut raw_objects {
        let (Some(att_name), Some(pid)) = (node.attachment.as_deref(), node.parent_id) else {
            continue;
        };
        let attachments = parent_attachments.entry(pid).or_insert_with(|| {
            let Some(mp) = by_id.get(&pid).and_then(|p| p.image_model_path.as_deref()) else {
                return HashMap::new();
            };
            let Some(mj) = read_json(pkg_file, &mp.replace('\\', "/").to_ascii_lowercase()) else {
                return HashMap::new();
            };
            let Some(pp) = mj.get("puppet").and_then(Value::as_str) else {
                return HashMap::new();
            };
            let Some(&ps) = entry_map.get(&pp.replace('\\', "/").to_ascii_lowercase()) else {
                return HashMap::new();
            };
            read_slice(pkg_file, ps).map_or_else(HashMap::new, |b| parse_mdl_attachments(&b))
        });
        if let Some(&[dx, dy]) = attachments.get(att_name) {
            node.origin_x += dx;
            node.origin_y += dy;
            if let Some(e) = by_id.get_mut(&node.id) {
                (e.origin_x, e.origin_y) = (node.origin_x, node.origin_y);
            }
        }
    }

    let mut layers = Vec::new();
    let mut tex_valid_cache: HashMap<String, bool> = HashMap::new();
    for node in &raw_objects {
        if node.has_particle || node.has_text {
            continue;
        }
        let Some(model_path) = node.image_model_path.as_deref() else {
            continue;
        };
        let lower_model = model_path.replace('\\', "/").to_ascii_lowercase();
        if lower_model.is_empty()
            || lower_model.starts_with("models/util/")
            || lower_model.starts_with("models/solid_instance_")
        {
            continue;
        }
        let is_workshop_effect = lower_model.starts_with("models/workshop/");
        if is_workshop_effect && !include_workshop_models {
            continue;
        }
        let Some((tex_path, puppet_mdl_path, blend_mode, is_fullscreen)) = resolve_tex_from_model(
            &mut read_json,
            pkg_file,
            entry_map,
            &lower_model,
            node.instance_tex0.as_deref(),
        ) else {
            continue;
        };
        let lower_tex = tex_path.replace('\\', "/").to_ascii_lowercase();
        let Some(&tex_slice) = entry_map.get(&lower_tex) else {
            continue;
        };
        if tex_slice.length < 32 || tex_slice.length > 128 * 1024 * 1024 {
            continue;
        }
        let is_static_tex = *tex_valid_cache.entry(lower_tex).or_insert_with(|| {
            let mut prefix = [0u8; 96];
            let n = tex_slice.length.min(prefix.len());
            pkg_file.seek(SeekFrom::Start(tex_slice.abs_offset)).is_ok()
                && pkg_file.read_exact(&mut prefix[..n]).is_ok()
                && inspect_tex_header(&prefix[..n]).is_some_and(|h| {
                    !h.is_video_mp4 && !h.is_sprite_sheet && h.image_width > 0 && h.image_height > 0
                })
        });
        if !is_static_tex {
            continue;
        }
        let puppet_slice = puppet_mdl_path.as_deref().and_then(|mdl| {
            entry_map
                .get(&mdl.replace('\\', "/").to_ascii_lowercase())
                .copied()
                .filter(|s| s.length > 64 && s.length <= 16 * 1024 * 1024)
        });
        let mut world = compute_world_transform(node, &by_id);
        if world.alpha <= 0.004 {
            continue;
        }
        let explicit_size = if is_fullscreen && puppet_slice.is_none() {
            world.x = canvas_w as f32 * 0.5;
            world.y = canvas_h as f32 * 0.5;
            world.scale_x = 1.0;
            world.scale_y = 1.0;
            world.angle_z = 0.0;
            Some((canvas_w as f32, canvas_h as f32))
        } else {
            node.size
        };
        let display_name = if !node.name.trim().is_empty() {
            node.name.trim().to_string()
        } else {
            Path::new(model_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("layer")
                .to_string()
        };
        layers.push(ResolvedLayer {
            node_id: node.id,
            root_ancestor_id: find_root_ancestor_id(node, &by_id),
            display_name,
            default_visible: is_node_visible(node, &by_id),
            is_workshop_effect,
            tex_path,
            tex_slice,
            puppet_mdl_path,
            puppet_slice,
            blend_mode,
            explicit_size,
            world,
        });
    }
    (layers.len() >= 2).then_some((canvas_w, canvas_h, root_names, layers))
}

fn resolve_tex_from_model<F: FnMut(&mut File, &str) -> Option<Value>>(
    read_json: &mut F,
    pkg_file: &mut File,
    entry_map: &HashMap<String, PkgSlice>,
    model_json_path: &str,
    instance_tex0: Option<&str>,
) -> Option<(String, Option<String>, BlendKind, bool)> {
    let m_root = read_json(pkg_file, model_json_path)?;
    if read_bool(&m_root, "solidlayer", false) {
        return None;
    }
    let is_fullscreen = read_bool(&m_root, "fullscreen", false);
    let puppet_mdl_path = m_root
        .get("puppet")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let mat_root = read_json(
        pkg_file,
        &m_root
            .get("material")
            .and_then(Value::as_str)?
            .replace('\\', "/")
            .to_ascii_lowercase(),
    )?;
    let pass = mat_root.get("passes")?.as_array()?.first()?;
    if !pass
        .get("shader")
        .and_then(Value::as_str)
        .unwrap_or("genericimage")
        .to_ascii_lowercase()
        .starts_with("genericimage")
    {
        return None;
    }
    if let Some(c) = pass.get("combos")
        && (read_int(c, "spritesheet") != 0
            || read_int(c, "SPRITESHEET") != 0
            || read_bool(c, "spritesheet", false)
            || read_bool(c, "SPRITESHEET", false))
    {
        return None;
    }
    let blend_mode = match pass
        .get("blending")
        .and_then(Value::as_str)
        .unwrap_or("translucent")
        .to_ascii_lowercase()
        .as_str()
    {
        "normal" | "opaque" | "disabled" => BlendKind::Opaque,
        "additive" | "add" => BlendKind::Additive,
        _ => BlendKind::Translucent,
    };
    let raw_tex = instance_tex0.or_else(|| {
        pass.get("textures")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
    })?;
    let tex_name = raw_tex.trim().replace('\\', "/");
    if tex_name.is_empty() {
        return None;
    }
    let lower = tex_name.to_ascii_lowercase();
    let with_ext = if lower.ends_with(".tex") {
        tex_name
    } else {
        format!("{tex_name}.tex")
    };
    let primary = if lower.starts_with("materials/") {
        with_ext.clone()
    } else {
        format!("materials/{with_ext}")
    };
    if entry_map.contains_key(&primary.to_ascii_lowercase()) {
        Some((primary, puppet_mdl_path, blend_mode, is_fullscreen))
    } else {
        entry_map
            .contains_key(&with_ext.to_ascii_lowercase())
            .then_some((with_ext, puppet_mdl_path, blend_mode, is_fullscreen))
    }
}

fn build_manifest(
    ortho_w: i32,
    ortho_h: i32,
    canvas_w: i32,
    canvas_h: i32,
    layers: &[ResolvedLayer],
    root_names: &HashMap<i32, String>,
) -> SceneLayerManifest {
    let stems: Vec<Option<String>> = layers
        .iter()
        .map(|l| extract_subject_stem(&l.display_name))
        .collect();
    let mut stem_counts: HashMap<String, usize> = HashMap::new();
    for stem in stems.iter().flatten().filter(|s| !is_background_name(s)) {
        *stem_counts.entry(stem.to_ascii_lowercase()).or_default() += 1;
    }

    let (mut items, mut group_meta, mut group_order) =
        (Vec::with_capacity(layers.len()), HashMap::new(), Vec::new());
    for (i, layer) in layers.iter().enumerate() {
        let is_full_base =
            i == 0 && layer.puppet_slice.is_none() && is_likely_background(layer, ortho_w, ortho_h);
        let stem = stems[i].as_deref();
        let shared_stem = stem
            .is_some_and(|s| stem_counts.get(&s.to_ascii_lowercase()).copied().unwrap_or(0) >= 2);
        let (role, group_key, group_title): (String, String, String) =
            if is_full_base || (!shared_stem && is_background_name(&layer.display_name)) {
                (
                    "background".into(),
                    "background".into(),
                    if layer.display_name.trim().is_empty() {
                        "背景底图".into()
                    } else {
                        layer.display_name.clone()
                    },
                )
            } else if layer.is_workshop_effect
                || (layer.blend_mode == BlendKind::Additive
                    && !shared_stem
                    && layer.root_ancestor_id.is_none())
            {
                ("effect".into(), "effects".into(), "光效与氛围图层".into())
            } else if let Some(s) = stem.filter(|_| shared_stem) {
                ("character".into(), format!("char:{s}"), s.to_string())
            } else if let Some((rid, anc)) = layer
                .root_ancestor_id
                .and_then(|r| root_names.get(&r).map(|a| (r, a)))
                .filter(|(_, s)| !s.trim().is_empty())
            {
                (
                    (if is_effect_name(anc) {
                        "effect"
                    } else {
                        "subject"
                    })
                    .into(),
                    format!("parent:{rid}"),
                    anc.clone(),
                )
            } else if is_effect_name(&layer.display_name)
                || layer.blend_mode == BlendKind::Additive
            {
                ("effect".into(), "effects".into(), "光效与氛围图层".into())
            } else {
                (
                    "subject".into(),
                    format!("single:{i}"),
                    if layer.display_name.trim().is_empty() {
                        format!("图层 {}", i + 1)
                    } else {
                        layer.display_name.clone()
                    },
                )
            };
        let entry = group_meta.entry(group_key.clone()).or_insert_with(|| {
            group_order.push(group_key.clone());
            (group_title.clone(), role.clone(), Vec::new(), false)
        });
        entry.2.push(i);
        entry.3 |= layer.default_visible;
        let blend_name = match layer.blend_mode {
            BlendKind::Opaque => "opaque",
            BlendKind::Additive => "additive",
            BlendKind::Translucent => "translucent",
        };
        items.push(SceneLayerItem {
            index: i,
            node_id: layer.node_id,
            name: layer.display_name.clone(),
            group_key,
            group_title,
            role,
            default_visible: layer.default_visible,
            has_puppet_mesh: layer.puppet_slice.is_some(),
            blend_mode: blend_name.into(),
        });
    }
    let groups = group_order
        .into_iter()
        .filter_map(|key| {
            let (title, role, layer_indices, default_visible) = group_meta.remove(&key)?;
            Some(SceneLayerGroup {
                key,
                title,
                role,
                layer_indices,
                default_visible,
            })
        })
        .collect();
    SceneLayerManifest {
        canvas_width: canvas_w,
        canvas_height: canvas_h,
        layers: items,
        groups,
    }
}

fn is_likely_background(layer: &ResolvedLayer, canvas_w: i32, canvas_h: i32) -> bool {
    if is_background_name(&layer.display_name) {
        return true;
    }
    if let Some((w, h)) = layer.explicit_size {
        return w * layer.world.scale_x.abs() >= canvas_w as f32 * 0.92
            && h * layer.world.scale_y.abs() >= canvas_h as f32 * 0.92;
    }
    (layer.world.x - canvas_w as f32 * 0.5).abs() < 12.0
        && (layer.world.y - canvas_h as f32 * 0.5).abs() < 12.0
        && layer.blend_mode == BlendKind::Opaque
}

fn is_background_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    let clean = strip_trailing_copy_tokens(trimmed).to_lowercase();
    clean.contains("底图")
        || clean.contains("背景")
        || clean.contains("background")
        || clean
            .split(['_', '-', ' ', '.', '/'])
            .any(|t| matches!(t, "bg" | "bac" | "bacbcac" | "sky" | "wall" | "scene_bg"))
}

fn is_effect_name(name: &str) -> bool {
    let l = name.to_lowercase();
    EFFECT_KEYWORDS.iter().any(|kw| l.contains(kw))
}

pub fn extract_subject_stem(raw_name: &str) -> Option<String> {
    let name = strip_trailing_copy_tokens(raw_name.trim()).trim();
    if name.chars().count() < 3 {
        return None;
    }
    if let Some(sep_idx) = name.find(['_', '-', ' ', '.', '/']) {
        let left = name[..sep_idx].trim();
        if left.chars().count() >= 2
            && PART_SUFFIX_TOKENS
                .iter()
                .any(|tok| name[sep_idx + 1..].to_lowercase().contains(tok))
        {
            return Some(left.to_string());
        }
    }
    let char_indices: Vec<(usize, char)> = name.char_indices().collect();
    for pos in 2..char_indices.len() {
        let (byte_idx, prev_char) = (char_indices[pos].0, char_indices[pos - 1].1);
        let tail = name[byte_idx..].to_lowercase();
        for &tok in PART_SUFFIX_TOKENS {
            if tail.starts_with(tok)
                && !(tok.as_bytes()[0] < 128 && prev_char.is_ascii_alphabetic())
            {
                let stem = name[..byte_idx].trim_end_matches(['_', '-', ' ', '.']);
                if stem.chars().count() >= 2 {
                    return Some(stem.to_string());
                }
            }
        }
    }
    None
}

fn render_single_layer(
    target: &mut CanvasTarget<'_>,
    layer: &ResolvedLayer,
    tex: &DecodedTexRgba,
    puppet_mesh: Option<&PuppetMesh>,
    has_true_overlay: &mut bool,
    drawn_count: usize,
) -> bool {
    let (cw, ch, sf) = (target.w, target.h, target.scale);
    if let Some(mesh) = puppet_mesh {
        if drawn_count > 0 {
            *has_true_overlay = true;
        }
        blit_puppet_mesh(target, tex, mesh, layer.world, layer.blend_mode);
        return true;
    }
    let (bw, bh) = layer
        .explicit_size
        .unwrap_or((tex.width as f32, tex.height as f32));
    let (dw, dh) = (
        bw * layer.world.scale_x.abs() * sf,
        bh * layer.world.scale_y.abs() * sf,
    );
    if dw < 1.0 || dh < 1.0 {
        return false;
    }
    if drawn_count > 0
        && !*has_true_overlay
        && (layer.blend_mode == BlendKind::Additive
            || layer.world.alpha < 0.995
            || dw < cw as f32 * 0.98
            || dh < ch as f32 * 0.98
            || (layer.blend_mode != BlendKind::Opaque && !tex.is_fully_opaque))
    {
        *has_true_overlay = true;
    }
    blit_layer(
        target.buf,
        cw,
        ch,
        tex,
        &BlitParams {
            center_x: layer.world.x * sf,
            center_y: ch as f32 - layer.world.y * sf,
            draw_w: dw,
            draw_h: dh,
            flip_x: layer.world.scale_x < 0.0,
            flip_y: layer.world.scale_y < 0.0,
            angle_z_deg: layer.world.angle_z,
            layer_alpha: layer.world.alpha,
            tint: layer.world.color,
            blend: layer.blend_mode,
        },
    );
    true
}

fn try_trim_transparent_canvas(
    canvas: &[u8],
    width: i32,
    height: i32,
    padding: i32,
) -> Option<(Vec<u8>, i32, i32)> {
    let (w, h, row_bytes) = (width as usize, height as usize, (width as usize) * 4);
    let row_has_alpha = |y: usize| {
        canvas[y * row_bytes..(y + 1) * row_bytes]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] >= 4)
    };
    let min_y = (0..h).find(|&y| row_has_alpha(y))?;
    let max_y = (min_y..h).rev().find(|&y| row_has_alpha(y))?;
    let (mut min_x, mut max_x) = (w, 0usize);
    for y in min_y..=max_y {
        let row = &canvas[y * row_bytes..(y + 1) * row_bytes];
        if let Some(first) = row[..min_x.min(w) * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .position(|px| px[3] >= 4)
        {
            min_x = min_x.min(first);
        }
        if let Some(last_rel) = row[max_x * 4..]
            .as_chunks::<4>()
            .0
            .iter()
            .rposition(|px| px[3] >= 4)
        {
            max_x = max_x.max(max_x + last_rel);
        }
        if min_x == 0 && max_x + 1 == w {
            break;
        }
    }
    if min_x > max_x {
        return None;
    }
    let (l, t) = (
        (min_x as i32 - padding).max(0) as usize,
        (min_y as i32 - padding).max(0) as usize,
    );
    let (r, b) = (
        (max_x as i32 + padding).min(width - 1) as usize,
        (max_y as i32 + padding).min(height - 1) as usize,
    );
    let (tw, th) = (r - l + 1, b - t + 1);
    let (mut trimmed, dst_row) = (vec![0u8; tw * th * 4], tw * 4);
    for y in 0..th {
        let src_off = ((t + y) * w + l) * 4;
        trimmed[y * dst_row..(y + 1) * dst_row]
            .copy_from_slice(&canvas[src_off..src_off + dst_row]);
    }
    Some((trimmed, tw as i32, th as i32))
}

struct BlitParams {
    center_x: f32,
    center_y: f32,
    draw_w: f32,
    draw_h: f32,
    flip_x: bool,
    flip_y: bool,
    angle_z_deg: f32,
    layer_alpha: f32,
    tint: (f32, f32, f32),
    blend: BlendKind,
}

#[inline(always)]
fn sample_and_blend(
    dst: &mut [u8],
    off: usize,
    tex: &DecodedTexRgba,
    uv: (f32, f32),
    alpha: f32,
    tint: (f32, f32, f32),
    blend: BlendKind,
) {
    let (sr, sg, sb, sa) = sample_bilinear(
        &tex.rgba,
        tex.stride_width,
        tex.width - 1,
        tex.height - 1,
        uv.0,
        uv.1,
    );
    let eff_a = sa * alpha;
    if eff_a > 0.5 || blend == BlendKind::Opaque {
        composite_pixel(
            dst,
            off,
            sr * tint.0,
            sg * tint.1,
            sb * tint.2,
            eff_a,
            blend,
        );
    }
}

fn blit_layer(
    canvas: &mut [u8],
    canvas_w: i32,
    canvas_h: i32,
    tex: &DecodedTexRgba,
    p: &BlitParams,
) {
    if canvas_w <= 0
        || canvas_h <= 0
        || tex.width <= 0
        || tex.height <= 0
        || p.draw_w <= 0.0
        || p.draw_h <= 0.0
    {
        return;
    }
    if p.blend != BlendKind::Opaque && tex.opaque_bounds.is_none() {
        return;
    }
    let rad = -p.angle_z_deg.to_radians();
    let ((cos, sin), (half_w, half_h)) = ((rad.cos(), rad.sin()), (p.draw_w * 0.5, p.draw_h * 0.5));
    let (inv_sx, inv_sy) = (tex.width as f32 / p.draw_w, tex.height as f32 / p.draw_h);
    let axis_aligned = sin.abs() < 1e-6 && (cos - 1.0).abs() < 1e-6;
    let row_stride = (canvas_w as usize) * 4;
    let (left_f, top_f) = (p.center_x - half_w, p.center_y - half_h);

    if axis_aligned
        && !p.flip_x
        && !p.flip_y
        && (inv_sx - 1.0).abs() < 1e-4
        && (inv_sy - 1.0).abs() < 1e-4
        && p.layer_alpha >= 0.999
        && (p.tint.0 - 1.0).abs() < 1e-4
        && (p.tint.1 - 1.0).abs() < 1e-4
        && (p.tint.2 - 1.0).abs() < 1e-4
        && (left_f - left_f.round()).abs() < 1e-3
        && (top_f - top_f.round()).abs() < 1e-3
    {
        let (dx0, dy0) = (left_f.round() as i32, top_f.round() as i32);
        let (mut x0, mut x1) = (
            dx0.max(0),
            dx0.saturating_add(tex.width - 1).min(canvas_w - 1),
        );
        let (mut y0, mut y1) = (
            dy0.max(0),
            dy0.saturating_add(tex.height - 1).min(canvas_h - 1),
        );
        if p.blend != BlendKind::Opaque
            && let Some((bx0, by0, bx1, by1)) = tex.opaque_bounds
        {
            x0 = x0.max(dx0.saturating_add(bx0));
            x1 = x1.min(dx0.saturating_add(bx1));
            y0 = y0.max(dy0.saturating_add(by0));
            y1 = y1.min(dy0.saturating_add(by1));
        }
        if x0 > x1 || y0 > y1 {
            return;
        }
        let sx0 = (x0 - dx0) as usize;
        let sy0 = (y0 - dy0) as usize;
        let cols = (x1 - x0 + 1) as usize;
        let tex_stride = (tex.stride_width as usize) * 4;
        let blend = p.blend;
        let band = &mut canvas[(y0 as usize) * row_stride..((y1 as usize) + 1) * row_stride];
        let paint_1to1 = |(rel_y, dst_row): (usize, &mut [u8])| {
            let src_off = (sy0 + rel_y) * tex_stride + sx0 * 4;
            let Some(src) = tex.rgba.get(src_off..src_off + cols * 4) else {
                return;
            };
            let dst = &mut dst_row[(x0 as usize) * 4..(x0 as usize + cols) * 4];
            if blend == BlendKind::Opaque {
                dst.copy_from_slice(src);
                for px in dst.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                return;
            }
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0.iter_mut())
            {
                if blend == BlendKind::Translucent {
                    match s[3] {
                        0 => {}
                        255 => *d = *s,
                        sa if d[3] == 255 => {
                            let a = u16::from(sa);
                            let inv = 255 - a;
                            for c in 0..3 {
                                d[c] = ((u16::from(s[c]) * a + u16::from(d[c]) * inv + 127) / 255)
                                    as u8;
                            }
                        }
                        _ if d[3] == 0 => *d = *s,
                        sa => composite_pixel(
                            d,
                            0,
                            s[0] as f32,
                            s[1] as f32,
                            s[2] as f32,
                            sa as f32,
                            blend,
                        ),
                    }
                } else if s[3] > 0 {
                    composite_pixel(
                        d,
                        0,
                        s[0] as f32,
                        s[1] as f32,
                        s[2] as f32,
                        s[3] as f32,
                        blend,
                    );
                }
            }
        };
        if (y1 - y0 + 1) >= 16 && cols >= 64 {
            band.par_chunks_exact_mut(row_stride)
                .enumerate()
                .for_each(paint_1to1);
        } else {
            band.chunks_exact_mut(row_stride)
                .enumerate()
                .for_each(paint_1to1);
        }
        return;
    }

    let (bound_hw, bound_hh) = (
        (half_w * cos).abs() + (half_h * sin).abs(),
        (half_w * sin).abs() + (half_h * cos).abs(),
    );
    let (mut min_x, mut max_x) = (
        ((p.center_x - bound_hw).floor() as i32).max(0),
        ((p.center_x + bound_hw).ceil() as i32).min(canvas_w - 1),
    );
    let (mut min_y, mut max_y) = (
        ((p.center_y - bound_hh).floor() as i32).max(0),
        ((p.center_y + bound_hh).ceil() as i32).min(canvas_h - 1),
    );
    if p.blend != BlendKind::Opaque
        && let Some((bx0, by0, bx1, by1)) = tex.opaque_bounds
        && inv_sx > 1e-6
        && inv_sy > 1e-6
    {
        let (u0, u1) = ((bx0 - 1).max(0) as f32, (bx1 + 2).min(tex.width) as f32);
        let (v0, v1) = ((by0 - 1).max(0) as f32, (by1 + 2).min(tex.height) as f32);
        let (lu0, lu1) = if p.flip_x {
            (
                (tex.width as f32 - u1) / inv_sx - half_w,
                (tex.width as f32 - u0) / inv_sx - half_w,
            )
        } else {
            (u0 / inv_sx - half_w, u1 / inv_sx - half_w)
        };
        let (lv0, lv1) = if p.flip_y {
            (
                (tex.height as f32 - v1) / inv_sy - half_h,
                (tex.height as f32 - v0) / inv_sy - half_h,
            )
        } else {
            (v0 / inv_sy - half_h, v1 / inv_sy - half_h)
        };
        let (mut cx_min, mut cx_max, mut cy_min, mut cy_max) =
            (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        for lx in [lu0, lu1] {
            for ly in [lv0, lv1] {
                let wx = p.center_x + lx * cos - ly * sin;
                let wy = p.center_y + lx * sin + ly * cos;
                cx_min = cx_min.min(wx);
                cx_max = cx_max.max(wx);
                cy_min = cy_min.min(wy);
                cy_max = cy_max.max(wy);
            }
        }
        min_x = min_x.max((cx_min.floor() as i32).saturating_sub(1));
        max_x = max_x.min((cx_max.ceil() as i32).saturating_add(1));
        min_y = min_y.max((cy_min.floor() as i32).saturating_sub(1));
        max_y = max_y.min((cy_max.ceil() as i32).saturating_add(1));
    }
    if min_x > max_x || min_y > max_y {
        return;
    }

    let (src_max_x, src_max_y) = ((tex.width - 1) as f32, (tex.height - 1) as f32);
    let band = &mut canvas[(min_y as usize) * row_stride..((max_y as usize) + 1) * row_stride];

    let paint_row = |(rel_y, row_slice): (usize, &mut [u8])| {
        let dy = ((min_y + rel_y as i32) as f32 + 0.5) - p.center_y;
        let dx0 = (min_x as f32 + 0.5) - p.center_x;
        if axis_aligned {
            let local_y = dy + half_h;
            if local_y < 0.0 || local_y >= p.draw_h {
                return;
            }
            let mut v = local_y * inv_sy - 0.5;
            if p.flip_y {
                v = src_max_y - v;
            }
            let mut local_x = dx0 + half_w;
            for px in min_x..=max_x {
                if local_x >= 0.0 && local_x < p.draw_w {
                    let mut u = local_x * inv_sx - 0.5;
                    if p.flip_x {
                        u = src_max_x - u;
                    }
                    sample_and_blend(
                        row_slice,
                        (px as usize) * 4,
                        tex,
                        (u, v),
                        p.layer_alpha,
                        p.tint,
                        p.blend,
                    );
                }
                local_x += 1.0;
            }
        } else {
            let (mut local_x, mut local_y) = (
                dx0 * cos + dy * sin + half_w,
                -dx0 * sin + dy * cos + half_h,
            );
            for px in min_x..=max_x {
                if local_x >= 0.0 && local_x < p.draw_w && local_y >= 0.0 && local_y < p.draw_h {
                    let (mut u, mut v) = (local_x * inv_sx - 0.5, local_y * inv_sy - 0.5);
                    if p.flip_x {
                        u = src_max_x - u;
                    }
                    if p.flip_y {
                        v = src_max_y - v;
                    }
                    sample_and_blend(
                        row_slice,
                        (px as usize) * 4,
                        tex,
                        (u, v),
                        p.layer_alpha,
                        p.tint,
                        p.blend,
                    );
                }
                local_x += cos;
                local_y -= sin;
            }
        }
    };
    if (max_y - min_y + 1) >= 16 && (max_x - min_x + 1) >= 64 {
        band.par_chunks_exact_mut(row_stride)
            .enumerate()
            .for_each(paint_row);
    } else {
        band.chunks_exact_mut(row_stride)
            .enumerate()
            .for_each(paint_row);
    }
}

struct PreparedTri {
    min_px: i32,
    max_px: i32,
    min_py: i32,
    max_py: i32,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    x2: i64,
    y2: i64,
    dx01: i64,
    dy01: i64,
    dx12: i64,
    dy12: i64,
    dx20: i64,
    dy20: i64,
    bias0: i64,
    bias1: i64,
    bias2: i64,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    u2: f32,
    v2: f32,
    inv_area: f32,
}

/// 32-row strip-binned parallel puppet mesh rasterizer with incremental Pineda edge stepping.
fn blit_puppet_mesh(
    target: &mut CanvasTarget<'_>,
    tex: &DecodedTexRgba,
    mesh: &PuppetMesh,
    world: WorldTransform,
    blend: BlendKind,
) {
    let (canvas_w, canvas_h, scale_factor, canvas) =
        (target.w, target.h, target.scale, &mut *target.buf);
    if canvas_w <= 0 || canvas_h <= 0 || tex.width <= 0 || tex.height <= 0 {
        return;
    }
    let (cos, sin) = (
        world.angle_z.to_radians().cos(),
        world.angle_z.to_radians().sin(),
    );
    let verts = &mesh.vertices;
    let mut screen_fp = Vec::with_capacity(verts.len());
    for v in verts {
        if !v.x.is_finite() || !v.y.is_finite() || !v.u.is_finite() || !v.v.is_finite() {
            return;
        }
        let (sx, sy) = (v.x * world.scale_x, v.y * world.scale_y);
        let (wx, py) = (
            (world.x + sx * cos - sy * sin) * scale_factor,
            canvas_h as f32 - (world.y + sx * sin + sy * cos) * scale_factor,
        );
        if !wx.is_finite() || !py.is_finite() {
            return;
        }
        screen_fp.push((
            (wx * 16.0).round().clamp(-1e6, 1e6) as i64,
            (py * 16.0).round().clamp(-1e6, 1e6) as i64,
        ));
    }

    let edge_bias = |dx: i64, dy: i64| {
        if dy < 0 || (dy == 0 && dx > 0) {
            0i64
        } else {
            -1i64
        }
    };
    let mut tris = Vec::with_capacity(mesh.indices.len() / 3);
    let (mut mesh_min_y, mut mesh_max_y) = (canvas_h, -1i32);
    for tri in mesh.indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= verts.len() || i1 >= verts.len() || i2 >= verts.len() {
            continue;
        }
        let ((x0, y0), (mut x1, mut y1), (mut x2, mut y2)) =
            (screen_fp[i0], screen_fp[i1], screen_fp[i2]);
        let mut area = (x1 - x0)
            .saturating_mul(y2 - y0)
            .saturating_sub((y1 - y0).saturating_mul(x2 - x0));
        if area == 0 {
            continue;
        }
        let ((u0, v0), (mut u1, mut v1), (mut u2, mut v2)) = (
            (verts[i0].u, verts[i0].v),
            (verts[i1].u, verts[i1].v),
            (verts[i2].u, verts[i2].v),
        );
        if area < 0 {
            std::mem::swap(&mut x1, &mut x2);
            std::mem::swap(&mut y1, &mut y2);
            std::mem::swap(&mut u1, &mut u2);
            std::mem::swap(&mut v1, &mut v2);
            area = area.saturating_neg();
        }
        let min_px = (((x0.min(x1).min(x2) - 8) >> 4).max(0) as i32).min(canvas_w);
        let max_px = (((x0.max(x1).max(x2) + 8) >> 4).min((canvas_w - 1) as i64)) as i32;
        let min_py = (((y0.min(y1).min(y2) - 8) >> 4).max(0) as i32).min(canvas_h);
        let max_py = (((y0.max(y1).max(y2) + 8) >> 4).min((canvas_h - 1) as i64)) as i32;
        if min_px > max_px || min_py > max_py {
            continue;
        }
        mesh_min_y = mesh_min_y.min(min_py);
        mesh_max_y = mesh_max_y.max(max_py);
        let (dx01, dy01, dx12, dy12, dx20, dy20) =
            (x1 - x0, y1 - y0, x2 - x1, y2 - y1, x0 - x2, y0 - y2);
        tris.push(PreparedTri {
            min_px,
            max_px,
            min_py,
            max_py,
            x0,
            y0,
            x1,
            y1,
            x2,
            y2,
            dx01,
            dy01,
            dx12,
            dy12,
            dx20,
            dy20,
            bias0: edge_bias(dx01, dy01),
            bias1: edge_bias(dx12, dy12),
            bias2: edge_bias(dx20, dy20),
            u0,
            v0,
            u1,
            v1,
            u2,
            v2,
            inv_area: 1.0 / area as f32,
        });
    }
    if tris.is_empty() || mesh_min_y > mesh_max_y {
        return;
    }

    let (tex_w, tex_h, row_stride, strip_h) =
        (tex.width as f32, tex.height as f32, (canvas_w as usize) * 4, 32usize);
    let num_strips = ((mesh_max_y - mesh_min_y) as usize) / strip_h + 1;
    let mut strip_bins: Vec<Vec<usize>> = vec![Vec::new(); num_strips];
    for (ti, t) in tris.iter().enumerate() {
        let s0 = ((t.min_py - mesh_min_y) as usize) / strip_h;
        let s1 = (((t.max_py - mesh_min_y) as usize) / strip_h).min(num_strips - 1);
        for bin in &mut strip_bins[s0..=s1] {
            bin.push(ti);
        }
    }
    let band =
        &mut canvas[(mesh_min_y as usize) * row_stride..((mesh_max_y as usize) + 1) * row_stride];
    let paint_strip = |(strip_idx, strip_buf): (usize, &mut [u8])| {
        let strip_y0 = mesh_min_y + (strip_idx * strip_h) as i32;
        let strip_y1 = strip_y0 + (strip_buf.len() / row_stride) as i32 - 1;
        for &ti in &strip_bins[strip_idx] {
            let t = &tris[ti];
            let (y_start, y_end) = (t.min_py.max(strip_y0), t.max_py.min(strip_y1));
            let (sx0, sy0) = (((t.min_px as i64) << 4) + 8, ((y_start as i64) << 4) + 8);
            let mut row_e0 = t
                .dx01
                .saturating_mul(sy0 - t.y0)
                .saturating_sub(t.dy01.saturating_mul(sx0 - t.x0));
            let mut row_e1 = t
                .dx12
                .saturating_mul(sy0 - t.y1)
                .saturating_sub(t.dy12.saturating_mul(sx0 - t.x1));
            let mut row_e2 = t
                .dx20
                .saturating_mul(sy0 - t.y2)
                .saturating_sub(t.dy20.saturating_mul(sx0 - t.x2));
            let (sx_step0, sx_step1, sx_step2) = (-(t.dy01 << 4), -(t.dy12 << 4), -(t.dy20 << 4));
            let (sy_step0, sy_step1, sy_step2) = (t.dx01 << 4, t.dx12 << 4, t.dx20 << 4);
            for py in y_start..=y_end {
                let row_off = ((py - strip_y0) as usize) * row_stride;
                let (mut e0, mut e1, mut e2) = (row_e0, row_e1, row_e2);
                for px in t.min_px..=t.max_px {
                    if e0.saturating_add(t.bias0) >= 0
                        && e1.saturating_add(t.bias1) >= 0
                        && e2.saturating_add(t.bias2) >= 0
                    {
                        let (w0, w1) = ((e1 as f32) * t.inv_area, (e2 as f32) * t.inv_area);
                        let w2 = 1.0 - w0 - w1;
                        let u = (w0 * t.u0 + w1 * t.u1 + w2 * t.u2) * tex_w - 0.5;
                        let v = (w0 * t.v0 + w1 * t.v1 + w2 * t.v2) * tex_h - 0.5;
                        sample_and_blend(
                            strip_buf,
                            row_off + (px as usize) * 4,
                            tex,
                            (u, v),
                            world.alpha,
                            world.color,
                            blend,
                        );
                    }
                    e0 = e0.saturating_add(sx_step0);
                    e1 = e1.saturating_add(sx_step1);
                    e2 = e2.saturating_add(sx_step2);
                }
                row_e0 = row_e0.saturating_add(sy_step0);
                row_e1 = row_e1.saturating_add(sy_step1);
                row_e2 = row_e2.saturating_add(sy_step2);
            }
        }
    };
    if (mesh_max_y - mesh_min_y + 1) >= 64 {
        band.par_chunks_mut(strip_h * row_stride)
            .enumerate()
            .for_each(paint_strip);
    } else {
        band.chunks_mut(strip_h * row_stride)
            .enumerate()
            .for_each(paint_strip);
    }
}

#[inline]
fn clamp_byte(v: f32) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        (v + 0.5) as u8
    }
}

#[inline]
fn composite_pixel(
    canvas: &mut [u8],
    i: usize,
    sr: f32,
    sg: f32,
    sb: f32,
    eff_a: f32,
    blend: BlendKind,
) {
    match blend {
        BlendKind::Opaque => {
            canvas[i] = clamp_byte(sr);
            canvas[i + 1] = clamp_byte(sg);
            canvas[i + 2] = clamp_byte(sb);
            canvas[i + 3] = 255;
        }
        BlendKind::Additive => {
            let factor = eff_a * (1.0 / 255.0);
            let dst_a = canvas[i + 3];
            if dst_a == 255 {
                canvas[i] = clamp_byte(canvas[i] as f32 + sr * factor);
                canvas[i + 1] = clamp_byte(canvas[i + 1] as f32 + sg * factor);
                canvas[i + 2] = clamp_byte(canvas[i + 2] as f32 + sb * factor);
                return;
            }
            let da = dst_a as f32 * (1.0 / 255.0);
            let out_a = (da + factor * (sr.max(sg).max(sb) * (1.0 / 255.0)) * (1.0 - da))
                .clamp(0.0, 1.0);
            if out_a <= 0.002 {
                return;
            }
            let inv = 1.0 / out_a;
            canvas[i] = clamp_byte((canvas[i] as f32 * da + sr * factor) * inv);
            canvas[i + 1] = clamp_byte((canvas[i + 1] as f32 * da + sg * factor) * inv);
            canvas[i + 2] = clamp_byte((canvas[i + 2] as f32 * da + sb * factor) * inv);
            canvas[i + 3] = clamp_byte(out_a * 255.0);
        }
        BlendKind::Translucent => {
            if eff_a >= 254.5 {
                canvas[i] = clamp_byte(sr);
                canvas[i + 1] = clamp_byte(sg);
                canvas[i + 2] = clamp_byte(sb);
                canvas[i + 3] = 255;
                return;
            }
            let sa = eff_a * (1.0 / 255.0);
            if sa <= 0.001 {
                return;
            }
            let dst_a = canvas[i + 3];
            if dst_a == 255 {
                let inv = 1.0 - sa;
                canvas[i] = clamp_byte(sr * sa + canvas[i] as f32 * inv);
                canvas[i + 1] = clamp_byte(sg * sa + canvas[i + 1] as f32 * inv);
                canvas[i + 2] = clamp_byte(sb * sa + canvas[i + 2] as f32 * inv);
            } else if dst_a == 0 {
                canvas[i] = clamp_byte(sr);
                canvas[i + 1] = clamp_byte(sg);
                canvas[i + 2] = clamp_byte(sb);
                canvas[i + 3] = clamp_byte(eff_a);
            } else {
                let da = dst_a as f32 * (1.0 / 255.0);
                let out_a = sa + da * (1.0 - sa);
                let inv = 1.0 / out_a;
                let (ws, wd) = (sa * inv, da * (1.0 - sa) * inv);
                canvas[i] = clamp_byte(sr * ws + canvas[i] as f32 * wd);
                canvas[i + 1] = clamp_byte(sg * ws + canvas[i + 1] as f32 * wd);
                canvas[i + 2] = clamp_byte(sb * ws + canvas[i + 2] as f32 * wd);
                canvas[i + 3] = clamp_byte(out_a * 255.0);
            }
        }
    }
}

#[inline]
fn sample_bilinear(
    rgba: &[u8],
    stride_width: i32,
    max_x: i32,
    max_y: i32,
    u: f32,
    v: f32,
) -> (f32, f32, f32, f32) {
    let (x0, y0) = (
        (u.floor() as i32).clamp(0, max_x) as usize,
        (v.floor() as i32).clamp(0, max_y) as usize,
    );
    let (x1, y1, sw) = (
        (x0 + 1).min(max_x as usize),
        (y0 + 1).min(max_y as usize),
        stride_width as usize,
    );
    let (fx, fy) = ((u - x0 as f32).clamp(0.0, 1.0), (v - y0 as f32).clamp(0.0, 1.0));
    let (i00, i10, i01, i11) = (
        (y0 * sw + x0) * 4,
        (y0 * sw + x1) * 4,
        (y1 * sw + x0) * 4,
        (y1 * sw + x1) * 4,
    );
    if i11 + 3 >= rgba.len() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let (w00, w10, w01, w11) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy);
    let (a00, a10, a01, a11) = (
        rgba[i00 + 3],
        rgba[i10 + 3],
        rgba[i01 + 3],
        rgba[i11 + 3],
    );
    if (a00 & a10 & a01 & a11) == 255 {
        return (
            rgba[i00] as f32 * w00
                + rgba[i10] as f32 * w10
                + rgba[i01] as f32 * w01
                + rgba[i11] as f32 * w11,
            rgba[i00 + 1] as f32 * w00
                + rgba[i10 + 1] as f32 * w10
                + rgba[i01 + 1] as f32 * w01
                + rgba[i11 + 1] as f32 * w11,
            rgba[i00 + 2] as f32 * w00
                + rgba[i10 + 2] as f32 * w10
                + rgba[i01 + 2] as f32 * w01
                + rgba[i11 + 2] as f32 * w11,
            255.0,
        );
    }
    let (wa00, wa10, wa01, wa11) = (
        a00 as f32 * w00,
        a10 as f32 * w10,
        a01 as f32 * w01,
        a11 as f32 * w11,
    );
    let a = wa00 + wa10 + wa01 + wa11;
    if a <= 0.01 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let inv = 1.0 / a;
    (
        (rgba[i00] as f32 * wa00
            + rgba[i10] as f32 * wa10
            + rgba[i01] as f32 * wa01
            + rgba[i11] as f32 * wa11)
            * inv,
        (rgba[i00 + 1] as f32 * wa00
            + rgba[i10 + 1] as f32 * wa10
            + rgba[i01 + 1] as f32 * wa01
            + rgba[i11 + 1] as f32 * wa11)
            * inv,
        (rgba[i00 + 2] as f32 * wa00
            + rgba[i10 + 2] as f32 * wa10
            + rgba[i01 + 2] as f32 * wa01
            + rgba[i11 + 2] as f32 * wa11)
            * inv,
        a,
    )
}

struct MdlReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> MdlReader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        if end > self.bytes.len() {
            return None;
        }
        let s = &self.bytes[self.at..end];
        self.at = end;
        Some(s)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        let v = f32::from_le_bytes(self.take(4)?.try_into().ok()?);
        v.is_finite().then_some(v)
    }
    fn text(&mut self) -> Option<String> {
        let rest = self.bytes.get(self.at..)?;
        let nul = rest.iter().position(|&b| b == 0)?;
        let s = String::from_utf8_lossy(&rest[..nul]).into_owned();
        self.at += nul + 1;
        Some(s)
    }
    fn version(&mut self, prefix: &[u8; 4]) -> Option<u32> {
        let tag = self.text()?;
        let rest = tag.as_bytes().strip_prefix(prefix)?;
        std::str::from_utf8(rest).ok()?.parse::<u32>().ok()
    }
}

/// Self-contained MDLV v13..=v23 puppet mesh parser.
fn try_parse_puppet_mesh(mdl: &[u8]) -> Option<PuppetMesh> {
    const POSITION: u32 = 1;
    const NORMAL: u32 = 2;
    const TANGENT: u32 = 4;
    const TEXCOORD: u32 = 8;
    const SKIN: u32 = 0x0180_0000;

    let mut r = MdlReader { bytes: mdl, at: 0 };
    let version = r.version(b"MDLV")?;
    r.take(8)?;
    let mat_count = r.u32()?;
    if mat_count == 0 || mat_count > 32 {
        return None;
    }
    for _ in 0..mat_count {
        let _ = r.text()?;
    }
    let flags = match version {
        13 => {
            r.take(4)?;
            POSITION | TEXCOORD | SKIN
        }
        14..=18 => {
            r.take(4)?;
            r.u32()?
        }
        19..=23 => {
            r.take(28)?;
            r.u32()?
        }
        _ => return None,
    };
    if flags & (POSITION | TEXCOORD) != POSITION | TEXCOORD
        || flags & !(POSITION | NORMAL | TANGENT | TEXCOORD | SKIN) != 0
    {
        return None;
    }
    let skinned = flags & SKIN == SKIN;
    let stride = 12
        + if flags & NORMAL != 0 { 12 } else { 0 }
        + if flags & TANGENT != 0 { 16 } else { 0 }
        + if skinned { 32 } else { 0 }
        + 8;
    let v_byte_len = r.u32()? as usize;
    if v_byte_len == 0 || !v_byte_len.is_multiple_of(stride) {
        return None;
    }
    let vert_count = v_byte_len / stride;
    if !(3..=65_535).contains(&vert_count) {
        return None;
    }
    let mid_skip = stride - 12 - 8;
    let mut vertices = Vec::with_capacity(vert_count);
    for _ in 0..vert_count {
        let x = r.f32()?;
        let y = r.f32()?;
        let _z = r.f32()?;
        r.take(mid_skip)?;
        let u = r.f32()?;
        let v = r.f32()?;
        vertices.push(PuppetVertex { x, y, u, v });
    }
    let idx_byte_len = r.u32()? as usize;
    if idx_byte_len < 6 || !idx_byte_len.is_multiple_of(6) {
        return None;
    }
    let index_count = idx_byte_len / 2;
    if index_count > 3 * 65_535 * 4 {
        return None;
    }
    let mut indices = Vec::with_capacity(index_count);
    for _ in 0..index_count {
        let idx = r.u16()?;
        if (idx as usize) >= vert_count {
            return None;
        }
        indices.push(idx);
    }
    Some(PuppetMesh { vertices, indices })
}

#[derive(Clone, Copy)]
struct Affine2d([f32; 6]);

impl Affine2d {
    fn from_mat4(m: &[f32; 16]) -> Self {
        Self([m[0], m[1], m[4], m[5], m[12], m[13]])
    }
    fn then(self, parent: Self) -> Self {
        let [a, b, c, d, x, y] = self.0;
        let [pa, pb, pc, pd, px, py] = parent.0;
        Self([
            a * pa + b * pc,
            a * pb + b * pd,
            c * pa + d * pc,
            c * pb + d * pd,
            x * pa + y * pc + px,
            x * pb + y * pd + py,
        ])
    }
}

/// Self-contained lenient `MDLS` + `MDAT` attachment rest offset parser.
fn parse_mdl_attachments(bytes: &[u8]) -> HashMap<String, [f32; 2]> {
    let Some(mdls_pos) = bytes.windows(4).position(|w| w == b"MDLS") else {
        return HashMap::new();
    };
    let mut r = MdlReader {
        bytes,
        at: mdls_pos,
    };
    let Some(ver) = r.version(b"MDLS") else {
        return HashMap::new();
    };
    if !(1..=4).contains(&ver) {
        return HashMap::new();
    }
    let Some(skel_end) = r.u32().map(|v| v as usize) else {
        return HashMap::new();
    };
    let Some(bone_count) = r.u32().map(|v| v as usize) else {
        return HashMap::new();
    };
    if bone_count == 0 || bone_count > 256 {
        return HashMap::new();
    }
    let mut world_bones: Vec<Affine2d> = Vec::with_capacity(bone_count);
    for at in 0..bone_count {
        if r.text().is_none() || r.u32().is_none() {
            return HashMap::new();
        }
        let Some(parent_raw) = r.u32() else {
            return HashMap::new();
        };
        let parent = match parent_raw {
            u32::MAX => None,
            p if (p as usize) < at => Some(p as usize),
            _ => return HashMap::new(),
        };
        if r.u32() != Some(64) {
            return HashMap::new();
        }
        let mut mat = [0.0f32; 16];
        for v in &mut mat {
            let Some(f) = r.f32() else {
                return HashMap::new();
            };
            *v = f;
        }
        if r.text().is_none() {
            return HashMap::new();
        }
        let local = Affine2d::from_mat4(&mat);
        let combined = match parent {
            Some(p) => local.then(world_bones[p]),
            None => local,
        };
        world_bones.push(combined);
    }
    if skel_end < r.at || skel_end > bytes.len() {
        return HashMap::new();
    }
    r.at = skel_end;
    if !bytes.get(r.at..).is_some_and(|s| s.starts_with(b"MDAT")) {
        return HashMap::new();
    }
    if r.version(b"MDAT") != Some(1) {
        return HashMap::new();
    }
    let Some(att_end) = r.u32().map(|v| v as usize) else {
        return HashMap::new();
    };
    if att_end < r.at || att_end > bytes.len() {
        return HashMap::new();
    }
    let Some(count) = r.u16().map(|v| v as usize) else {
        return HashMap::new();
    };
    let mut out = HashMap::with_capacity(count.min(256));
    for _ in 0..count {
        let Some(bone_idx) = r.u16().map(|v| v as usize) else {
            break;
        };
        let Some(name) = r.text() else {
            break;
        };
        let mut mat = [0.0f32; 16];
        let mut ok = true;
        for v in &mut mat {
            if let Some(f) = r.f32() {
                *v = f;
            } else {
                ok = false;
                break;
            }
        }
        if !ok {
            break;
        }
        if let Some(&bw) = world_bones.get(bone_idx) {
            let combined = Affine2d::from_mat4(&mat).then(bw);
            out.insert(name, [combined.0[4], combined.0[5]]);
        }
    }
    out
}

fn find_root_ancestor_id(node: &SceneNode, by_id: &HashMap<i32, SceneNode>) -> Option<i32> {
    let (mut root_id, mut cur) = (None, node);
    for _ in 0..64 {
        let p = by_id.get(&cur.parent_id?)?;
        root_id = Some(p.id);
        cur = p;
    }
    root_id
}

fn is_node_visible(node: &SceneNode, by_id: &HashMap<i32, SceneNode>) -> bool {
    let mut cur = Some(node);
    for _ in 0..64 {
        let Some(n) = cur else { break };
        if !n.visible {
            return false;
        }
        cur = n.parent_id.and_then(|pid| by_id.get(&pid));
    }
    true
}

fn compute_world_transform(node: &SceneNode, by_id: &HashMap<i32, SceneNode>) -> WorldTransform {
    let (mut chain, mut cur) = (vec![node], node);
    for _ in 0..64 {
        let Some(p) = cur.parent_id.and_then(|pid| by_id.get(&pid)) else {
            break;
        };
        chain.push(p);
        cur = p;
    }
    let (mut wx, mut wy, mut sx, mut sy, mut az, mut alpha, mut color) =
        (0.0f32, 0.0f32, 1.0f32, 1.0f32, 0.0f32, 1.0f32, (1.0f32, 1.0, 1.0));
    for (i, n) in chain.into_iter().rev().enumerate() {
        if i == 0 {
            (wx, wy) = (n.origin_x, n.origin_y);
        } else {
            let ((cos, sin), (lx, ly)) = (
                (az.to_radians().cos(), az.to_radians().sin()),
                (n.origin_x * sx, n.origin_y * sy),
            );
            wx += lx * cos - ly * sin;
            wy += lx * sin + ly * cos;
        }
        sx *= n.scale_x;
        sy *= n.scale_y;
        az += n.angle_z;
        alpha *= n.alpha;
        color = (
            color.0 * n.color.0,
            color.1 * n.color.1,
            color.2 * n.color.2,
        );
    }
    WorldTransform {
        x: wx,
        y: wy,
        scale_x: sx,
        scale_y: sy,
        angle_z: az,
        alpha: alpha.clamp(0.0, 1.0),
        color,
    }
}

fn prop_val<'a>(obj: &'a Value, prop: &str) -> Option<&'a Value> {
    let p = obj.get(prop)?;
    Some(p.get("value").unwrap_or(p))
}
fn read_int(obj: &Value, prop: &str) -> i32 {
    obj.get(prop).and_then(Value::as_i64).unwrap_or(0) as i32
}
fn read_bool(obj: &Value, prop: &str, fallback: bool) -> bool {
    prop_val(obj, prop)
        .and_then(Value::as_bool)
        .unwrap_or(fallback)
}
fn read_float(obj: &Value, prop: &str, fallback: f32) -> f32 {
    prop_val(obj, prop)
        .and_then(Value::as_f64)
        .map(|f| f as f32)
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}
fn parse_finite_f32(s: Option<&str>, fallback: f32) -> f32 {
    s.and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}
fn read_vec2(obj: &Value, prop: &str, dx: f32, dy: f32) -> (f32, f32) {
    let Some(raw) = prop_val(obj, prop).and_then(Value::as_str) else {
        return (dx, dy);
    };
    let mut p = raw.split_whitespace();
    (
        parse_finite_f32(p.next(), dx),
        parse_finite_f32(p.next(), dy),
    )
}
fn read_opt_vec2(obj: &Value, prop: &str) -> Option<(f32, f32)> {
    let mut p = prop_val(obj, prop)?.as_str()?.split_whitespace();
    Some((
        p.next()?.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)?,
        p.next()?.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)?,
    ))
}
fn read_vec3_z(obj: &Value, prop: &str, def_z: f32) -> f32 {
    prop_val(obj, prop)
        .and_then(Value::as_str)
        .and_then(|r| r.split_whitespace().nth(2))
        .map_or(def_z, |s| parse_finite_f32(Some(s), def_z))
}
fn read_color3(obj: &Value, prop: &str) -> (f32, f32, f32) {
    let Some(raw) = prop_val(obj, prop).and_then(Value::as_str) else {
        return (1.0, 1.0, 1.0);
    };
    let mut p = raw.split_whitespace();
    (
        parse_finite_f32(p.next(), 1.0).clamp(0.0, 1.0),
        parse_finite_f32(p.next(), 1.0).clamp(0.0, 1.0),
        parse_finite_f32(p.next(), 1.0).clamp(0.0, 1.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_stem_groups_chinese_and_english_character_parts() {
        assert_eq!(extract_subject_stem("芙宁娜头发").as_deref(), Some("芙宁娜"));
        assert_eq!(extract_subject_stem("芙宁娜身体 2").as_deref(), Some("芙宁娜"));
        assert_eq!(extract_subject_stem("Jinx_hair_L").as_deref(), Some("Jinx"));
        assert_eq!(extract_subject_stem("背景底图"), None);
        assert_eq!(extract_subject_stem("KKKa"), None);
        assert_eq!(extract_subject_stem("İİ_hair").as_deref(), Some("İİ"));
    }

    #[test]
    fn transparent_trim_tightly_crops_alpha_bounds() {
        let mut rgba = vec![0u8; 64 * 64 * 4];
        for y in 20..30 {
            for x in 24..34 {
                let off = (y * 64 + x) * 4;
                rgba[off] = 255;
                rgba[off + 3] = 255;
            }
        }
        let (_, tw, th) = try_trim_transparent_canvas(&rgba, 64, 64, 4).expect("non-empty crop");
        assert_eq!((tw, th), (18, 18));
    }

    #[test]
    fn try_parse_puppet_mesh_rejects_negative_lengths_without_panicking() {
        let mdl = [
            b"MDLV0016\0".as_slice(),
            &[0; 8],
            &1i32.to_le_bytes(),
            b"m\0",
            &[0; 28],
            &0u32.to_le_bytes(),
            &60i32.to_le_bytes(),
            &[0; 60],
            &(-6i32).to_le_bytes(),
            &[0; 16],
        ]
        .concat();
        assert!(try_parse_puppet_mesh(&mdl).is_none());
    }

    #[test]
    fn parallel_puppet_rasterizer_renders_expected_pixels() {
        let tex = DecodedTexRgba {
            rgba: [200, 100, 50, 255].repeat(16),
            stride_width: 4,
            width: 4,
            height: 4,
            opaque_bounds: Some((0, 0, 3, 3)),
            is_fully_opaque: true,
        };
        let mesh = PuppetMesh {
            vertices: vec![
                PuppetVertex { x: -20.0, y: -20.0, u: 0.0, v: 1.0 },
                PuppetVertex { x: 20.0, y: -20.0, u: 1.0, v: 1.0 },
                PuppetVertex { x: 20.0, y: 20.0, u: 1.0, v: 0.0 },
                PuppetVertex { x: -20.0, y: 20.0, u: 0.0, v: 0.0 },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
        };
        let mut canvas = vec![0u8; 64 * 64 * 4];
        let world = WorldTransform {
            x: 32.0,
            y: 32.0,
            scale_x: 1.0,
            scale_y: 1.0,
            angle_z: 0.0,
            alpha: 1.0,
            color: (1.0, 1.0, 1.0),
        };
        let mut target = CanvasTarget {
            buf: &mut canvas,
            w: 64,
            h: 64,
            scale: 1.0,
        };
        blit_puppet_mesh(&mut target, &tex, &mesh, world, BlendKind::Opaque);
        let center = (32 * 64 + 32) * 4;
        assert_eq!((&canvas[center..center + 4], canvas[3]), (&[200, 100, 50, 255][..], 0));
    }

    #[test]
    fn studio_pool_is_isolated_from_blocked_global_rayon_pool() {
        use std::sync::{
            Barrier,
            atomic::{AtomicBool, Ordering},
        };
        use std::time::{Duration, Instant};

        let n = rayon::current_num_threads().max(1);
        let entered = Arc::new(Barrier::new(n + 1));
        let release = Arc::new(AtomicBool::new(false));
        for _ in 0..n {
            let (b, r) = (entered.clone(), release.clone());
            rayon::spawn(move || {
                b.wait();
                while !r.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
        }
        entered.wait();
        let t0 = Instant::now();
        let sum: usize = studio_pool()
            .expect("studio pool")
            .install(|| (0usize..1024).into_par_iter().map(|i| i * 2).sum());
        let elapsed = t0.elapsed();
        release.store(true, Ordering::Release);
        assert_eq!(sum, 1023 * 1024);
        assert!(
            elapsed < Duration::from_millis(500),
            "studio_pool stalled behind global rayon: {elapsed:?}"
        );
    }

    #[test]
    fn upgraded_scene_pkg_boosts_composite_and_studio_to_hero_tex_resolution() {
        use std::io::Write;
        let tmp_dir = std::env::temp_dir().join(format!("wallpull_boost_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let pkg_path = tmp_dir.join("scene.pkg");
        let out_png = tmp_dir.join("composite.png");

        let bg_rgb = vec![40u8; 1024 * 576 * 3];
        let bg_tex = crate::tex::encode_rgb_to_tex(&bg_rgb, 1024, 576, 0, 0).unwrap();
        let mut fg_rgba = vec![0u8; 256 * 256 * 4];
        for px in fg_rgba.as_chunks_mut::<4>().0 {
            *px = [220, 80, 120, 200];
        }
        let fg_tex = crate::tex::encode_rgba_to_tex(&fg_rgba, 256, 256, 0, 0).unwrap();

        let scene_json = r#"{
            "general": { "orthogonalprojection": { "width": 512, "height": 288 } },
            "objects": [
                { "id": 1, "name": "底图", "image": "models/bg.json", "origin": "256 144 0", "scale": "1 1 1", "size": { "value": "512 288" } },
                { "id": 2, "name": "角色", "image": "models/fg.json", "origin": "256 144 0", "scale": "1 1 1", "size": "128 128" }
            ]
        }"#
        .as_bytes()
        .to_vec();
        let bg_model = br#"{"material":"materials/bg.json"}"#.to_vec();
        let fg_model = br#"{"material":"materials/fg.json"}"#.to_vec();
        let bg_mat = br#"{"passes":[{"blending":"normal","textures":["bg"]}]}"#.to_vec();
        let fg_mat = br#"{"passes":[{"blending":"translucent","textures":["fg"]}]}"#.to_vec();

        let entries: Vec<(&str, &[u8])> = vec![
            ("scene.json", &scene_json),
            ("models/bg.json", &bg_model),
            ("models/fg.json", &fg_model),
            ("materials/bg.json", &bg_mat),
            ("materials/fg.json", &fg_mat),
            ("materials/bg.tex", &bg_tex),
            ("materials/fg.tex", &fg_tex),
        ];
        {
            let mut f = File::create(&pkg_path).unwrap();
            let ver = b"PKGV0001";
            f.write_all(&(ver.len() as u32).to_le_bytes()).unwrap();
            f.write_all(ver).unwrap();
            f.write_all(&(entries.len() as u32).to_le_bytes()).unwrap();
            let mut rel_off = 0u32;
            for (name, data) in &entries {
                f.write_all(&(name.len() as u32).to_le_bytes()).unwrap();
                f.write_all(name.as_bytes()).unwrap();
                f.write_all(&rel_off.to_le_bytes()).unwrap();
                f.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
                rel_off += data.len() as u32;
            }
            for (_, data) in &entries {
                f.write_all(data).unwrap();
            }
        }

        let mut pf = File::open(&pkg_path).unwrap();
        let emap = try_read_pkg_header(&mut pf).unwrap();
        assert!(try_composite_2d_scene(&mut pf, &emap, &out_png));
        assert_eq!(image::image_dimensions(&out_png).unwrap(), (1024, 576));

        let session = open_studio_session(&pkg_path).expect("studio session");
        assert_eq!((session.manifest.canvas_width, session.manifest.canvas_height), (1024, 576));
        let vis: HashSet<usize> = [0usize, 1usize].into_iter().collect();
        let (_, res) = session
            .render_subset_to_png_bytes(&vis, 0, false, false)
            .expect("full export");
        assert_eq!((res.width, res.height, res.has_pixels), (1024, 576, true));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn fullscreen_models_zero_size_fallback_and_video_tex_exclusion() {
        use std::io::Write;
        assert_eq!(read_opt_vec2(&serde_json::json!({"size": "0 0"}), "size"), None);
        assert_eq!(
            read_opt_vec2(&serde_json::json!({"size": {"value": "0.00000 0.00000"}}), "size"),
            None
        );
        assert_eq!(read_opt_vec2(&serde_json::json!({"size": "1920 0"}), "size"), None);
        assert_eq!(
            read_opt_vec2(&serde_json::json!({"size": "512 288"}), "size"),
            Some((512.0, 288.0))
        );

        let tmp_dir = std::env::temp_dir().join(format!("wallpull_fs_vid_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let pkg_path = tmp_dir.join("scene.pkg");

        let bg_rgb = [30u8, 60, 90].repeat(1024 * 576);
        let bg_tex = crate::tex::encode_rgb_to_tex(&bg_rgb, 1024, 576, 0, 0).unwrap();
        let fg_rgba = [240u8, 120, 60, 255].repeat(128 * 128);
        let fg_tex = crate::tex::encode_rgba_to_tex(&fg_rgba, 128, 128, 0, 0).unwrap();
        let vid_tex = crate::tex::encode_rgb_to_tex(
            &[0u8; 16 * 16 * 3],
            16,
            16,
            crate::tex::FLAG_VIDEO_MP4 as u32,
            0,
        )
        .unwrap();

        let scene_json = r#"{
            "general": { "orthogonalprojection": { "width": 512, "height": 288 } },
            "objects": [
                { "id": 1, "name": "全屏底图", "image": "models/bg.json", "origin": "0 0 0", "scale": "2 2 1" },
                { "id": 2, "name": "立绘", "image": "models/fg.json", "origin": "256 144 0", "scale": "1 1 1", "size": "0.00000 0.00000" },
                { "id": 3, "name": "视频纹理层", "image": "models/vid.json", "origin": "256 144 0", "scale": "1 1 1" }
            ]
        }"#
        .as_bytes()
        .to_vec();
        let bg_model = br#"{"fullscreen":true,"material":"materials/bg.json"}"#.to_vec();
        let fg_model = br#"{"material":"materials/fg.json"}"#.to_vec();
        let vid_model = br#"{"material":"materials/vid.json"}"#.to_vec();
        let bg_mat = br#"{"passes":[{"blending":"normal","textures":["bg"]}]}"#.to_vec();
        let fg_mat = br#"{"passes":[{"blending":"translucent","textures":["fg"]}]}"#.to_vec();
        let vid_mat = br#"{"passes":[{"blending":"normal","textures":["vid"]}]}"#.to_vec();

        let entries: Vec<(&str, &[u8])> = vec![
            ("scene.json", &scene_json),
            ("models/bg.json", &bg_model),
            ("models/fg.json", &fg_model),
            ("models/vid.json", &vid_model),
            ("materials/bg.json", &bg_mat),
            ("materials/fg.json", &fg_mat),
            ("materials/vid.json", &vid_mat),
            ("materials/bg.tex", &bg_tex),
            ("materials/fg.tex", &fg_tex),
            ("materials/vid.tex", &vid_tex),
        ];
        {
            let mut f = File::create(&pkg_path).unwrap();
            let ver = b"PKGV0023";
            f.write_all(&(ver.len() as u32).to_le_bytes()).unwrap();
            f.write_all(ver).unwrap();
            f.write_all(&(entries.len() as u32).to_le_bytes()).unwrap();
            let mut rel_off = 0u32;
            for (name, data) in &entries {
                f.write_all(&(name.len() as u32).to_le_bytes()).unwrap();
                f.write_all(name.as_bytes()).unwrap();
                f.write_all(&rel_off.to_le_bytes()).unwrap();
                f.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
                rel_off += data.len() as u32;
            }
            for (_, data) in &entries {
                f.write_all(data).unwrap();
            }
        }

        let session = open_studio_session(&pkg_path).expect("studio session");
        assert_eq!(session.manifest.layers.len(), 2, "video .tex layer must be excluded");
        assert_eq!((session.manifest.canvas_width, session.manifest.canvas_height), (1024, 576));

        let fg_only: HashSet<usize> = [1usize].into_iter().collect();
        let (_, cutout_res) = session
            .render_subset_to_png_bytes(&fg_only, 0, true, true)
            .expect("fg cutout");
        assert!(
            cutout_res.has_pixels && cutout_res.width >= 256,
            "0 0 size must fall back to texture dims"
        );

        let all_vis: HashSet<usize> = [0usize, 1usize].into_iter().collect();
        let (png_bytes, full_res) = session
            .render_subset_to_png_bytes(&all_vis, 0, false, false)
            .expect("full composite");
        assert_eq!((full_res.width, full_res.height, full_res.has_pixels), (1024, 576, true));
        let decoded = image::load_from_memory(&png_bytes).unwrap().to_rgba8();
        assert_eq!(
            decoded.get_pixel(1020, 570).0,
            [30, 60, 90, 255],
            "fullscreen bg must cover bottom-right corner"
        );
        assert_eq!(
            decoded.get_pixel(512, 288).0,
            [240, 120, 60, 255],
            "fg must render at center"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn strip_trailing_copy_tokens_handles_mixed_cn_en_and_digits() {
        assert_eq!(strip_trailing_copy_tokens("角色 Copy 2 副本. "), "角色");
        assert_eq!(strip_trailing_copy_tokens("Hero_bg 拷贝 03"), "Hero_bg");
        assert_eq!(strip_trailing_copy_tokens("KeepName"), "KeepName");
    }
}
