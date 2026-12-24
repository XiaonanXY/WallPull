use apolline_scene::{Prepared, PreparedAssets, Project, Renderer, render::{Fit, Limits}};
use glow::HasContext;
use glutin::config::{ConfigSurfaceTypes, ConfigTemplateBuilder, GlConfig};
use glutin::context::{ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext, PossiblyCurrentGlContext, Version};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::surface::{Surface, SurfaceAttributesBuilder, WindowSurface};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, BufWriter, Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;
use windows::Win32::System::SystemInformation::GetLocalTime;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

pub(crate) mod pool_proto {
    use std::io::{self, Read, Write};

    pub(crate) const OP_OPEN: u8 = 1;
    pub(crate) const OP_RENDER: u8 = 2;
    pub(crate) const OP_CLOSE: u8 = 3;
    pub(crate) const OP_SHUTDOWN: u8 = 4;

    pub(crate) const RES_OPENED: u8 = 1;
    pub(crate) const RES_FRAME: u8 = 2;
    pub(crate) const RES_UNCHANGED: u8 = 3;
    pub(crate) const RES_CLOSED: u8 = 4;

    pub(crate) const OPEN_LIVE: u8 = 0;
    pub(crate) const OPEN_STATIC: u8 = 1;
    pub(crate) const OPEN_ERROR: u8 = 2;

    pub(crate) fn write_str(w: &mut (impl Write + ?Sized), s: &str) -> io::Result<()> {
        let bytes = s.as_bytes();
        w.write_all(&(bytes.len() as u32).to_le_bytes())?;
        w.write_all(bytes)
    }

    pub(crate) fn read_u32(r: &mut impl Read) -> io::Result<u32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    pub(crate) fn read_u64(r: &mut impl Read) -> io::Result<u64> {
        let mut b = [0u8; 8];
        r.read_exact(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    pub(crate) fn read_str(r: &mut impl Read, max_len: usize) -> io::Result<String> {
        let len = read_u32(r)? as usize;
        if len > max_len {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "pool string exceeds limit"));
        }
        let mut buf = vec![0u8; len];
        r.read_exact(&mut buf)?;
        String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

pub fn render_live_pool(input: impl Read + Send + 'static, output: impl Write) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("无法初始化共享场景池：{e}"))?;
    let mut app = LivePoolApp {
        input: Some(input),
        output: BufWriter::with_capacity(256 * 1024, output),
        result: None,
    };
    event_loop.run_app(&mut app).map_err(|e| format!("无法运行共享场景池：{e}"))?;
    app.result.unwrap_or(Ok(()))
}

pub fn render_live_frames(
    project_dir: &Path,
    assets: Option<&Path>,
    props_file: Option<&Path>,
    max_edge: u32,
    input: impl Read,
    output: impl Write,
) -> Result<(), String> {
    let (_, prepared) = prepare_scene(project_dir, assets, props_file)?;
    let event_loop = EventLoop::new().map_err(|e| format!("无法初始化场景预览：{e}"))?;
    let limits = live_renderer_limit_tiers(max_edge);
    let mut live = LiveFrames {
        prepared: Some(prepared),
        limits,
        input,
        output: BufWriter::with_capacity(256 * 1024, output),
        result: None,
    };
    event_loop.run_app(&mut live).map_err(|e| format!("无法运行场景预览：{e}"))?;
    live.result.unwrap_or_else(|| Err("场景预览未能开始渲染。".into()))
}

fn live_renderer_limit_tiers(max_edge: u32) -> [Limits; 3] {
    if max_edge > 0 && max_edge <= 1024 {
        [
            Limits { max_texture_side: 2048, max_effect_side: 1920, vram_budget_bytes: 512 * 1024 * 1024 },
            Limits { max_texture_side: 1536, max_effect_side: 1280, vram_budget_bytes: 640 * 1024 * 1024 },
            Limits { max_texture_side: 1024, max_effect_side: 896, vram_budget_bytes: 768 * 1024 * 1024 },
        ]
    } else {
        [
            Limits { max_texture_side: 0, max_effect_side: 4096, vram_budget_bytes: 2 * 1024 * 1024 * 1024 },
            Limits { max_texture_side: 2560, max_effect_side: 2560, vram_budget_bytes: 2560 * 1024 * 1024 },
            Limits { max_texture_side: 2048, max_effect_side: 1920, vram_budget_bytes: 3 * 1024 * 1024 * 1024 },
        ]
    }
}

fn record_renderer_limit_tiers(spec: RecordSceneSpec) -> [Limits; 2] {
    let target = spec.max_width.max(spec.max_height).clamp(1920, 4096);
    [
        Limits { max_texture_side: 0, max_effect_side: target.max(2560), vram_budget_bytes: 2 * 1024 * 1024 * 1024 },
        Limits { max_texture_side: target.min(2560), max_effect_side: 1920, vram_budget_bytes: 2560 * 1024 * 1024 },
    ]
}

#[derive(Debug, Clone, Copy)]
pub struct RecordSceneSpec {
    pub max_width: u32,
    pub max_height: u32,
    pub fps: u32,
    pub total_frames: u32,
    pub warmup_frames: u32,
    pub flip_vertical: bool,
}

pub fn record_scene_frames(
    project_dir: &Path,
    assets: Option<&Path>,
    props_file: Option<&Path>,
    spec: RecordSceneSpec,
    output: impl Write,
) -> Result<(), String> {
    let (_, prepared) = prepare_scene(project_dir, assets, props_file)?;
    let event_loop = EventLoop::new().map_err(|e| format!("无法初始化场景录制：{e}"))?;
    let mut rec = RecordFrames {
        prepared: Some(prepared),
        spec,
        output: BufWriter::with_capacity(1024 * 1024, output),
        result: None,
    };
    event_loop.run_app(&mut rec).map_err(|e| format!("无法运行场景录制：{e}"))?;
    rec.result.unwrap_or_else(|| Err("场景录制未能开始渲染。".into()))
}

struct LivePoolApp<Input: Read + Send + 'static, Output: Write> {
    input: Option<Input>,
    output: BufWriter<Output>,
    result: Option<Result<(), String>>,
}

impl<Input: Read + Send + 'static, Output: Write> ApplicationHandler for LivePoolApp<Input, Output> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(input) = self.input.take() else { return };
        self.result = Some(GlHost::new(event_loop, "WallPullPool")
            .and_then(|host| run_pool_event_loop(&host, input, &mut self.output)));
        event_loop.exit();
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

struct LiveFrames<Input, Output: Write> { prepared: Option<Prepared>, limits: [Limits; 3], input: Input, output: BufWriter<Output>, result: Option<Result<(), String>> }

struct RecordFrames<Output: Write> {
    prepared: Option<Prepared>,
    spec: RecordSceneSpec,
    output: BufWriter<Output>,
    result: Option<Result<(), String>>,
}

impl<Output: Write> ApplicationHandler for RecordFrames<Output> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(prepared) = self.prepared.take() else { return };
        let canvas = effective_canvas_size(&prepared);
        let limits = record_renderer_limit_tiers(self.spec);
        self.result = Some(PreviewWindow::new(event_loop, "WallPullRecorder", prepared, &limits)
            .and_then(|mut win| win.record_frames(canvas, self.spec, &mut self.output)));
        event_loop.exit();
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

impl<Input: Read, Output: Write> ApplicationHandler for LiveFrames<Input, Output> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(prepared) = self.prepared.take() else { return };
        let (canvas, clock_only) = (effective_canvas_size(&prepared), minute_clock_only(&prepared.scene));
        self.result = Some(PreviewWindow::new(event_loop, "WallPull", prepared, &self.limits)
            .and_then(|mut win| win.stream_frames(canvas, clock_only, &mut self.input, &mut self.output)));
        event_loop.exit();
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

/// Computes the effective render canvas size, preserving `1.0x` on stock scenes while unlocking
/// higher native framebuffer sharpness on AI-upscaled 2D scenes whose layer textures exceed `image.size`.
fn effective_canvas_size(prepared: &Prepared) -> (f32, f32) {
    let base = prepared.scene.size;
    if !base.0.is_finite() || !base.1.is_finite() || base.0 <= 0.0 || base.1 <= 0.0 {
        return base;
    }
    let mut boost = 1.0f32;
    for layer in &prepared.layers {
        if layer.sprite || layer.compose || layer.particles.is_some() { continue; }
        let (sw, sh) = if layer.fullscreen {
            base
        } else if let Some(s) = layer.image.size {
            s
        } else {
            continue;
        };
        if sw < 64.0 || sh < 64.0 || (!layer.fullscreen && (sw < base.0 * 0.5 || sh < base.1 * 0.5)) {
            continue;
        }
        let rx = layer.texture.image_width as f32 / sw;
        let ry = layer.texture.image_height as f32 / sh;
        let layer_boost = rx.min(ry);
        if layer_boost.is_finite() && layer_boost > boost {
            boost = layer_boost;
        }
    }
    let boost = boost.clamp(1.0, 4.0);
    (base.0 * boost, base.1 * boost)
}

fn minute_clock_only(scene: &apolline_scene::Scene) -> bool {
    const STOCK_CLOCKS: [&str; 2] = [
        "0bd7996106b7426571a50421d644e493d66ee9ef51cfc5586abff5319aa65b4e",
        "512c4f8866c4485bb4b6c42a0260144656e28734fb8929f2c4b9ca436dad5b61",
    ];
    scene.animations.is_empty() && !scene.scripts.is_empty() && scene.scripts.iter().all(|s| {
        s.target == apolline_scene::scene::Target::Object("text")
            && s.properties.get("showSeconds").and_then(serde_json::Value::as_bool) == Some(false)
            && STOCK_CLOCKS.contains(&hex::encode(Sha256::digest(s.source.trim().replace("\r\n", "\n"))).as_str())
    })
}

fn live_dimensions(canvas: (f32, f32), target: (u32, u32)) -> (u32, u32) {
    if !canvas.0.is_finite() || !canvas.1.is_finite() || canvas.0 <= 0.0 || canvas.1 <= 0.0 { return (target.0.max(1), target.1.max(1)); }
    let scale = (target.0 as f32 / canvas.0).min(target.1 as f32 / canvas.1).min(1.0);
    ((canvas.0 * scale).round().max(1.0) as u32, (canvas.1 * scale).round().max(1.0) as u32)
}

fn record_dimensions(canvas: (f32, f32), target: (u32, u32)) -> (u32, u32) {
    let oriented_target = if canvas.1 > canvas.0 && target.0 > target.1 {
        (target.1, target.0)
    } else {
        target
    };
    let (w, h) = live_dimensions(canvas, oriented_target);
    ((w & !1).max(2), (h & !1).max(2))
}

fn apply_saved_property_overrides(project: &mut Project, props_file: &Path) {
    let Ok(serde_json::Value::Object(raw_map)) = std::fs::read(props_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or(()) else { return };
    let mut coerced = apolline_scene::properties::Values::new();
    for prop in &project.properties().properties {
        let Some(raw) = raw_map.get(&prop.key) else { continue };
        let value = match &prop.kind {
            apolline_scene::properties::Kind::Bool => raw.as_bool().map(serde_json::Value::Bool),
            apolline_scene::properties::Kind::Slider { min, max, fractional } => raw.as_f64()
                .or_else(|| raw.as_str().and_then(|s| s.trim().parse().ok())).filter(|n| n.is_finite())
                .map(|n| { let c = n.clamp(*min, *max); if *fractional { serde_json::json!(c) } else { serde_json::json!(c.round() as i64) } }),
            apolline_scene::properties::Kind::Combo(choices) => {
                let txt = raw.as_str().map(str::to_owned).unwrap_or_else(|| raw.to_string());
                choices.iter().find(|c| c.value == *raw || c.value.as_str().map(str::to_owned).unwrap_or_else(|| c.value.to_string()) == txt).map(|c| c.value.clone())
            }
            apolline_scene::properties::Kind::Color | apolline_scene::properties::Kind::Text => raw.as_str().map(|s| serde_json::Value::String(s.to_owned())),
            apolline_scene::properties::Kind::Unsupported(_) => None,
        };
        if let Some(val) = value { coerced.insert(prop.key.clone(), val); }
    }
    if !coerced.is_empty() { let _ = project.set_properties(&coerced); }
}

fn prepare_scene_assets(project_dir: &Path, assets: Option<&Path>, props_file: Option<&Path>) -> Result<PreparedAssets, String> {
    let mut project = Project::open(project_dir, assets).map_err(|e| format!("无法读取原始场景项目：{e}"))?;
    if let Some(path) = props_file { apply_saved_property_overrides(&mut project, path); }
    let prepared = project.prepare_pointed_assets_best_effort().map_err(|e| format!("暂不支持完整预览此场景：{e}"))?;
    if prepared.layers.is_empty() { return Err("此场景没有可绘制的 2D 图层。".into()); }
    Ok(prepared)
}

fn prepare_scene(project_dir: &Path, assets: Option<&Path>, props_file: Option<&Path>) -> Result<(String, Prepared), String> {
    let mut project = Project::open(project_dir, assets).map_err(|e| format!("无法读取原始场景项目：{e}"))?;
    if let Some(path) = props_file { apply_saved_property_overrides(&mut project, path); }
    let prepared = project.prepare_pointed_best_effort().map_err(|e| format!("暂不支持完整预览此场景：{e}"))?;
    if prepared.layers.is_empty() { return Err("此场景没有可绘制的 2D 图层。".into()); }
    Ok((project.title, prepared))
}

struct GlHost {
    gl: glow::Context,
    context: PossiblyCurrentContext,
    _surface: Surface<WindowSurface>,
    _window: Window,
}

impl GlHost {
    fn new(event_loop: &ActiveEventLoop, title: &str) -> Result<Self, String> {
        let window = event_loop.create_window(
            Window::default_attributes().with_title(title).with_inner_size(LogicalSize::new(16.0, 16.0)).with_visible(false),
        ).map_err(|e| format!("无法创建场景预览窗口：{e}"))?;
        let wh = window.window_handle().map_err(|e| format!("无法取得预览窗口句柄：{e}"))?.as_raw();
        let dh = window.display_handle().map_err(|e| format!("无法取得预览显示句柄：{e}"))?.as_raw();
        // SAFETY: `window` owns both handles and outlives `display`, `context`, and `surface`.
        let display = unsafe { Display::new(dh, DisplayApiPreference::Wgl(Some(wh))) }.map_err(|e| format!("无法初始化 Windows OpenGL：{e}"))?;
        let template = ConfigTemplateBuilder::new().with_surface_type(ConfigSurfaceTypes::WINDOW).compatible_with_native_window(wh).build();
        let config = unsafe { display.find_configs(template) }.map_err(|e| format!("无法查询 OpenGL 配置：{e}"))?
            .max_by_key(GlConfig::hardware_accelerated).ok_or_else(|| "没有兼容的 OpenGL 窗口配置。".to_string())?;
        let ctx_attr = ContextAttributesBuilder::new().with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3)))).with_profile(GlProfile::Core).build(Some(wh));
        let context = unsafe { display.create_context(&config, &ctx_attr) }.map_err(|e| format!("场景预览需要 OpenGL 3.3：{e}"))?;
        let sz = window.inner_size();
        let surf_attr = SurfaceAttributesBuilder::<WindowSurface>::new().build(wh, NonZeroU32::new(sz.width).unwrap_or(NonZeroU32::MIN), NonZeroU32::new(sz.height).unwrap_or(NonZeroU32::MIN));
        let surface = unsafe { display.create_window_surface(&config, &surf_attr) }.map_err(|e| format!("无法创建场景预览绘图表面：{e}"))?;
        let context = context.make_current(&surface).map_err(|e| format!("无法启用 OpenGL 上下文：{e}"))?;
        let gl = unsafe { glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name)) };
        Ok(Self { gl, context, _surface: surface, _window: window })
    }
}

impl Drop for GlHost {
    fn drop(&mut self) {
        let _ = self.context.make_not_current_in_place();
    }
}

fn build_scene_renderer(gl: &glow::Context, prepared: &mut Prepared, limit_tiers: &[Limits]) -> Result<Renderer, String> {
    let stage = prepared.stage_best_effort().map_err(|e| format!("无法初始化场景脚本：{e}"))?;
    let mut last_err = None;
    let mut built = None;
    for &limits in limit_tiers {
        match unsafe { Renderer::new_with_limits(gl, &prepared.scene, &prepared.layers, limits) } {
            Ok(r) => { built = Some(r); break; }
            Err(e) => {
                let msg = e.to_string();
                let retryable = msg.contains("allocations exceed");
                last_err = Some(msg);
                if !retryable { break; }
            }
        }
    }
    let mut renderer = built.ok_or_else(|| format!("无法初始化场景渲染：{}", last_err.unwrap_or_else(|| "未知错误".into())))?;
    if let Some(s) = stage { renderer.script(s); }
    renderer.set_spectrum(&[0.0; 64], &[0.0; 64]);
    Ok(renderer)
}

struct PoolSlot {
    renderer: Renderer,
    canvas: (f32, f32),
    content_animated: bool,
    needs_audio: bool,
    update_daytime: bool,
    started: Instant,
    last_frame: Instant,
    last_rendered_size: Option<(u32, u32)>,
    last_daytime_sec: Option<u32>,
    rendered_frames: u32,
    last_sim_time: f32,
    fb: Option<LiveFramebuffer>,
}

impl PoolSlot {
    unsafe fn delete(self, gl: &glow::Context) {
        unsafe {
            if let Some(fb) = self.fb { fb.delete(gl); }
            self.renderer.delete(gl);
        }
    }
}

struct OpenPrepJob {
    slot_id: u64,
    max_edge: u32,
    dir: PathBuf,
    assets: Option<PathBuf>,
    props: Option<PathBuf>,
}

enum PoolEvent {
    BeginOpen(u64),
    Prepared { slot_id: u64, max_edge: u32, res: Box<Result<PreparedAssets, String>> },
    Render { slot_id: u64, raw_size: (u32, u32), pointer: [f32; 2] },
    Close(u64),
    Shutdown,
}

fn run_pool_event_loop(host: &GlHost, input: impl Read + Send + 'static, output: &mut impl Write) -> Result<(), String> {
    use pool_proto::*;
    let (ev_tx, ev_rx) = mpsc::channel::<PoolEvent>();
    let (prep_tx, prep_rx) = mpsc::channel::<OpenPrepJob>();
    let prep_rx = Arc::new(Mutex::new(prep_rx));
    let mut prep_workers = Vec::with_capacity(2);
    for idx in 0..2 {
        let rx = prep_rx.clone();
        let tx = ev_tx.clone();
        if let Ok(h) = std::thread::Builder::new().name(format!("wallpull-pool-prep-{idx}")).spawn(move || {
            loop {
                let job = {
                    let Ok(guard) = rx.lock() else { break };
                    guard.recv().ok()
                };
                let Some(job) = job else { break };
                let res = Box::new(prepare_scene_assets(&job.dir, job.assets.as_deref(), job.props.as_deref()));
                if tx.send(PoolEvent::Prepared { slot_id: job.slot_id, max_edge: job.max_edge, res }).is_err() { break; }
            }
        }) {
            prep_workers.push(h);
        }
    }

    let reader_tx = ev_tx.clone();
    let _reader = std::thread::Builder::new().name("wallpull-pool-stdin".into()).spawn(move || {
        let mut r = BufReader::with_capacity(64 * 1024, input);
        let mut op = [0u8; 1];
        loop {
            if r.read_exact(&mut op).is_err() { break; }
            match op[0] {
                OP_OPEN => {
                    let Ok(slot_id) = read_u64(&mut r) else { break };
                    let Ok(max_edge) = read_u32(&mut r) else { break };
                    let Ok(dir) = read_str(&mut r, 16 * 1024) else { break };
                    let Ok(assets) = read_str(&mut r, 16 * 1024) else { break };
                    let Ok(props) = read_str(&mut r, 16 * 1024) else { break };
                    if reader_tx.send(PoolEvent::BeginOpen(slot_id)).is_err() { break; }
                    let job = OpenPrepJob {
                        slot_id,
                        max_edge,
                        dir: PathBuf::from(dir),
                        assets: (!assets.is_empty()).then(|| PathBuf::from(assets)),
                        props: (!props.is_empty()).then(|| PathBuf::from(props)),
                    };
                    if prep_tx.send(job).is_err() { break; }
                }
                OP_RENDER => {
                    let Ok(slot_id) = read_u64(&mut r) else { break };
                    let mut cmd = [0u8; crate::live_scene::COMMAND_BYTES];
                    if r.read_exact(&mut cmd).is_err() { break; }
                    if let Ok((raw_size, pointer)) = crate::live_scene::RenderTarget::decode(cmd)
                        && reader_tx.send(PoolEvent::Render { slot_id, raw_size, pointer }).is_err()
                    {
                        break;
                    }
                }
                OP_CLOSE => {
                    let Ok(slot_id) = read_u64(&mut r) else { break };
                    if reader_tx.send(PoolEvent::Close(slot_id)).is_err() { break; }
                }
                OP_SHUTDOWN => {
                    let _ = reader_tx.send(PoolEvent::Shutdown);
                    break;
                }
                _ => break,
            }
        }
        let _ = reader_tx.send(PoolEvent::Shutdown);
    });
    drop(ev_tx);

    let gl = &host.gl;
    let mut slots: HashMap<u64, PoolSlot> = HashMap::new();
    let mut pending_opens: HashSet<u64> = HashSet::new();
    let mut pixels: Vec<u8> = Vec::new();

    let send_opened = |out: &mut dyn Write, slot_id: u64, status: u8, msg: &str| -> Result<(), String> {
        out.write_all(&[RES_OPENED])
            .and_then(|()| out.write_all(&slot_id.to_le_bytes()))
            .and_then(|()| out.write_all(&[status]))
            .and_then(|()| write_str(out, msg))
            .and_then(|()| out.flush())
            .map_err(|e| format!("写入共享场景打开响应失败：{e}"))
    };
    let send_closed = |out: &mut dyn Write, slot_id: u64| -> Result<(), String> {
        out.write_all(&[RES_CLOSED])
            .and_then(|()| out.write_all(&slot_id.to_le_bytes()))
            .and_then(|()| out.flush())
            .map_err(|e| format!("写入共享场景关闭响应失败：{e}"))
    };

    let run_res: Result<(), String> = (|| {
        while let Ok(ev) = ev_rx.recv() {
            match ev {
                PoolEvent::BeginOpen(slot_id) => {
                    pending_opens.insert(slot_id);
                }
                PoolEvent::Prepared { slot_id, max_edge, res } => {
                    if !pending_opens.remove(&slot_id) {
                        send_closed(output, slot_id)?;
                        continue;
                    }
                    let mut prepared = match *res {
                        Ok(assets) => assets.into_prepared(),
                        Err(err) => { send_opened(output, slot_id, OPEN_ERROR, &err)?; continue; }
                    };
                    let canvas = effective_canvas_size(&prepared);
                    let clock_only = minute_clock_only(&prepared.scene);
                    let limits = live_renderer_limit_tiers(max_edge);
                    let renderer = match build_scene_renderer(gl, &mut prepared, &limits) {
                        Ok(r) => r,
                        Err(err) => { send_opened(output, slot_id, OPEN_ERROR, &err)?; continue; }
                    };
                    let needs = renderer.needs();
                    let content_animated = if clock_only { renderer.animated_content() } else { renderer.animated() };
                    let still = !needs.pointer && !needs.daytime && !needs.audio && !content_animated;
                    if still {
                        unsafe { renderer.delete(gl) };
                        send_opened(output, slot_id, OPEN_STATIC, "")?;
                        continue;
                    }
                    if let Some(old) = slots.remove(&slot_id) {
                        unsafe { old.delete(gl) };
                    }
                    let now = Instant::now();
                    slots.insert(slot_id, PoolSlot {
                        update_daytime: needs.daytime,
                        needs_audio: needs.audio,
                        renderer,
                        canvas,
                        content_animated,
                        started: now,
                        last_frame: now,
                        last_rendered_size: None,
                        last_daytime_sec: None,
                        rendered_frames: 0,
                        last_sim_time: 0.0,
                        fb: None,
                    });
                    send_opened(output, slot_id, OPEN_LIVE, "")?;
                }
                PoolEvent::Render { slot_id, raw_size, pointer } => {
                    let Some(slot) = slots.get_mut(&slot_id) else {
                        output.write_all(&[RES_UNCHANGED])
                            .and_then(|()| output.write_all(&slot_id.to_le_bytes()))
                            .and_then(|()| output.flush())
                            .map_err(|e| format!("写入共享场景未变帧失败：{e}"))?;
                        continue;
                    };
                    let mut size = live_dimensions(slot.canvas, raw_size);
                    // Avoid per-pixel FBO+PBO reallocation thrash on small resize jitter.
                    if let Some(prev) = slot.fb.as_ref().map(|b| b.size)
                        && prev.0.abs_diff(size.0) <= 16
                        && prev.1.abs_diff(size.1) <= 16
                    {
                        size = prev;
                    }
                    if slot.fb.as_ref().is_none_or(|b| b.size != size) {
                        if let Some(old_fb) = slot.fb.take() {
                            unsafe { old_fb.delete(gl) };
                        }
                        slot.fb = Some(LiveFramebuffer::new(gl, size)?);
                        slot.last_rendered_size = None;
                    }
                    let need_bytes = size.0 as usize * size.1 as usize * 4;
                    if pixels.len() != need_bytes { pixels.resize(need_bytes, 0); }

                    let now = Instant::now();
                    let raw_gap = now.saturating_duration_since(slot.last_frame);
                    let (time, delta) = (now.duration_since(slot.started).as_secs_f32(), raw_gap.as_secs_f32().min(0.25));
                    slot.last_frame = now;
                    let moved = slot.renderer.follow(pointer, delta);
                    let daytime_changed = if slot.update_daytime {
                        let sec = set_local_daytime(&mut slot.renderer);
                        let chg = slot.last_daytime_sec != Some(sec);
                        slot.last_daytime_sec = Some(sec);
                        chg
                    } else {
                        false
                    };
                    if !slot.content_animated && !slot.needs_audio && slot.last_rendered_size == Some(size) && !moved && !daytime_changed {
                        output.write_all(&[RES_UNCHANGED])
                            .and_then(|()| output.write_all(&slot_id.to_le_bytes()))
                            .and_then(|()| output.flush())
                            .map_err(|e| format!("写入共享场景未变帧失败：{e}"))?;
                        continue;
                    }
                    slot.last_rendered_size = Some(size);
                    let fb = slot.fb.as_mut().ok_or("无法分配共享场景缓冲区。")?;
                    if raw_gap > std::time::Duration::from_millis(160) {
                        fb.has_inflight = false;
                    }
                    if slot.content_animated {
                        let target_dt = 1.0 / 45.0;
                        if fb.has_inflight {
                            let ready = fb.active_pbo;
                            let next = 1 - ready;
                            let step_dt = delta.clamp(0.004, 0.1);
                            let next_t = (time + target_dt).max(slot.last_sim_time);
                            slot.last_sim_time = next_t;
                            fb.kick_into(gl, next, &mut slot.renderer, next_t, step_dt, true)?;
                            fb.active_pbo = next;
                            fb.harvest_from(gl, ready, &mut pixels)?;
                        } else {
                            let cur_t = time.max(slot.last_sim_time);
                            slot.last_sim_time = cur_t;
                            fb.kick_into(gl, 0, &mut slot.renderer, cur_t, delta, true)?;
                            fb.harvest_from(gl, 0, &mut pixels)?;
                            if slot.rendered_frames >= 1 {
                                let next_t = (cur_t + target_dt).max(slot.last_sim_time);
                                slot.last_sim_time = next_t;
                                fb.kick_into(gl, 1, &mut slot.renderer, next_t, target_dt, true)?;
                                fb.active_pbo = 1;
                                fb.has_inflight = true;
                            }
                        }
                    } else {
                        fb.has_inflight = false;
                        let cur_t = time.max(slot.last_sim_time);
                        slot.last_sim_time = cur_t;
                        fb.kick_into(gl, 0, &mut slot.renderer, cur_t, delta, true)?;
                        fb.harvest_from(gl, 0, &mut pixels)?;
                    }
                    output.write_all(&[RES_FRAME])
                        .and_then(|()| output.write_all(&slot_id.to_le_bytes()))
                        .and_then(|()| output.write_all(&size.0.to_le_bytes()))
                        .and_then(|()| output.write_all(&size.1.to_le_bytes()))
                        .and_then(|()| output.write_all(&pixels))
                        .and_then(|()| output.flush())
                        .map_err(|e| format!("写入共享场景帧失败：{e}"))?;
                    slot.rendered_frames = slot.rendered_frames.saturating_add(1);
                }
                PoolEvent::Close(slot_id) => {
                    pending_opens.remove(&slot_id);
                    if let Some(slot) = slots.remove(&slot_id) {
                        unsafe { slot.delete(gl) };
                    }
                    send_closed(output, slot_id)?;
                }
                PoolEvent::Shutdown => break,
            }
        }
        Ok(())
    })();

    for (_, slot) in slots.drain() {
        unsafe { slot.delete(gl) };
    }
    for h in prep_workers { let _ = h.join(); }
    run_res
}

struct PreviewWindow {
    renderer: Option<Renderer>, host: GlHost, started: Instant, last_frame: Instant, update_daytime: bool,
}

impl PreviewWindow {
    fn new(event_loop: &ActiveEventLoop, title: &str, mut prepared: Prepared, limit_tiers: &[Limits]) -> Result<Self, String> {
        let host = GlHost::new(event_loop, title)?;
        let renderer = build_scene_renderer(&host.gl, &mut prepared, limit_tiers)?;
        let update_daytime = renderer.needs().daytime;
        let now = Instant::now();
        Ok(Self { renderer: Some(renderer), host, started: now, last_frame: now, update_daytime })
    }

    fn stream_frames(&mut self, canvas: (f32, f32), clock_only: bool, input: &mut impl Read, output: &mut impl Write) -> Result<(), String> {
        let renderer = self.renderer.as_mut().ok_or_else(|| "场景渲染已结束。".to_string())?;
        let needs = renderer.needs();
        let content_animated = if clock_only { renderer.animated_content() } else { renderer.animated() };
        let still = !needs.pointer && !needs.daytime && !needs.audio && !content_animated;
        let (gl, mut buffer, mut pixels, mut command) = (&self.host.gl, None::<LiveFramebuffer>, Vec::new(), [0; crate::live_scene::COMMAND_BYTES]);
        let (mut last_rendered_size, mut last_daytime_sec, mut rendered_frames, mut last_sim_time) =
            (None::<(u32, u32)>, None::<u32>, 0u32, 0.0f32);
        let res = (|| {
            loop {
                if let Err(e) = input.read_exact(&mut command) {
                    return if e.kind() == std::io::ErrorKind::UnexpectedEof { Ok(()) } else { Err(format!("无法读取场景预览尺寸：{e}")) };
                }
                if still { return output.write_all(&[0; 8]).and_then(|()| output.flush()).map_err(|e| format!("无法返回静态场景状态：{e}")); }
                let (raw_size, pointer) = crate::live_scene::RenderTarget::decode(command)?;
                let mut size = live_dimensions(canvas, raw_size);
                if let Some(prev) = buffer.as_ref().map(|b| b.size)
                    && prev.0.abs_diff(size.0) <= 16
                    && prev.1.abs_diff(size.1) <= 16
                {
                    size = prev;
                }
                if buffer.as_ref().is_none_or(|b| b.size != size) {
                    if let Some(old) = buffer.take() { unsafe { old.delete(gl) }; }
                    buffer = Some(LiveFramebuffer::new(gl, size)?);
                    pixels.resize(size.0 as usize * size.1 as usize * 4, 0);
                    last_rendered_size = None;
                }
                let now = Instant::now();
                let raw_gap = now.saturating_duration_since(self.last_frame);
                let (time, delta) = (now.duration_since(self.started).as_secs_f32(), raw_gap.as_secs_f32().min(0.25));
                self.last_frame = now;
                let moved = renderer.follow(pointer, delta);
                let daytime_changed = if self.update_daytime {
                    let sec = set_local_daytime(renderer);
                    let chg = last_daytime_sec != Some(sec);
                    last_daytime_sec = Some(sec);
                    chg
                } else {
                    false
                };
                if !content_animated && !needs.audio && last_rendered_size == Some(size) && !moved && !daytime_changed {
                    output.write_all(&[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0]).and_then(|()| output.flush())
                        .map_err(|e| format!("无法返回未变帧状态：{e}"))?;
                    continue;
                }
                last_rendered_size = Some(size);
                let fb = buffer.as_mut().ok_or("无法分配场景预览帧。")?;
                if raw_gap > std::time::Duration::from_millis(120) {
                    fb.has_inflight = false;
                }
                if content_animated {
                    let target_dt = if size.0.max(size.1) <= 1000 { 1.0 / 45.0 } else { 1.0 / 60.0 };
                    if fb.has_inflight {
                        let ready = fb.active_pbo;
                        let next = 1 - ready;
                        let step_dt = delta.clamp(0.004, 0.1);
                        let next_t = (time + target_dt).max(last_sim_time);
                        last_sim_time = next_t;
                        fb.kick_into(gl, next, renderer, next_t, step_dt, true)?;
                        fb.active_pbo = next;
                        fb.harvest_from(gl, ready, &mut pixels)?;
                    } else {
                        let cur_t = time.max(last_sim_time);
                        last_sim_time = cur_t;
                        fb.kick_into(gl, 0, renderer, cur_t, delta, true)?;
                        fb.harvest_from(gl, 0, &mut pixels)?;
                        if rendered_frames >= 1 {
                            let next_t = (cur_t + target_dt).max(last_sim_time);
                            last_sim_time = next_t;
                            fb.kick_into(gl, 1, renderer, next_t, target_dt, true)?;
                            fb.active_pbo = 1;
                            fb.has_inflight = true;
                        }
                    }
                } else {
                    fb.has_inflight = false;
                    let cur_t = time.max(last_sim_time);
                    last_sim_time = cur_t;
                    fb.kick_into(gl, 0, renderer, cur_t, delta, true)?;
                    fb.harvest_from(gl, 0, &mut pixels)?;
                }
                output.write_all(&size.0.to_le_bytes()).and_then(|()| output.write_all(&size.1.to_le_bytes()))
                    .and_then(|()| output.write_all(&pixels)).and_then(|()| output.flush())
                    .map_err(|e| format!("无法发送场景预览帧：{e}"))?;
                rendered_frames = rendered_frames.saturating_add(1);
            }
        })();
        if let Some(fb) = buffer.take() { unsafe { fb.delete(gl) }; }
        res
    }

    fn record_frames(&mut self, canvas: (f32, f32), spec: RecordSceneSpec, output: &mut impl Write) -> Result<(), String> {
        let renderer = self.renderer.as_mut().ok_or_else(|| "场景渲染器未就绪。".to_string())?;
        let gl = &self.host.gl;
        let fps = spec.fps.clamp(15, 60);
        let size = record_dimensions(canvas, (spec.max_width.max(320), spec.max_height.max(180)));
        let mut fb = LiveFramebuffer::new(gl, size)?;
        let (w, h) = size;
        let mut pixels = vec![0u8; w as usize * 4 * h as usize];

        let res = (|| {
            output.write_all(&w.to_le_bytes())
                .and_then(|()| output.write_all(&h.to_le_bytes()))
                .and_then(|()| output.flush())
                .map_err(|e| format!("写入场景录制头失败：{e}"))?;

            let dt = 1.0f32 / fps as f32;
            let idle_ptr = crate::live_scene::OFFSCREEN_POINTER;
            if self.update_daytime { let _ = set_local_daytime(renderer); }

            for i in 0..spec.warmup_frames {
                let t = i as f32 * dt;
                renderer.follow(idle_ptr, dt);
                fb.step_only(gl, renderer, t, dt);
            }

            if spec.total_frames > 0 {
                let t0 = spec.warmup_frames as f32 * dt;
                renderer.follow(idle_ptr, dt);
                if self.update_daytime { let _ = set_local_daytime(renderer); }
                fb.kick_into(gl, 0, renderer, t0, dt, spec.flip_vertical)?;
            }

            for i in 0..spec.total_frames {
                let cur_slot = (i as usize) & 1;
                if i + 1 < spec.total_frames {
                    let next_i = i + 1;
                    let t = (spec.warmup_frames + next_i) as f32 * dt;
                    renderer.follow(idle_ptr, dt);
                    if self.update_daytime && next_i % fps == 0 { let _ = set_local_daytime(renderer); }
                    fb.kick_into(gl, 1 - cur_slot, renderer, t, dt, spec.flip_vertical)?;
                }
                fb.harvest_from(gl, cur_slot, &mut pixels)?;
                if let Err(e) = output.write_all(&pixels) {
                    if e.kind() == std::io::ErrorKind::BrokenPipe { return Ok(()); }
                    return Err(format!("输出场景录制帧失败：{e}"));
                }
            }
            let _ = output.flush();
            Ok(())
        })();
        unsafe { fb.delete(gl) };
        res
    }
}

struct LiveFramebuffer {
    framebuffer: glow::Framebuffer,
    color: glow::Renderbuffer,
    flip_fb: glow::Framebuffer,
    flip_color: glow::Renderbuffer,
    pbos: [glow::Buffer; 2],
    active_pbo: usize,
    has_inflight: bool,
    byte_len: i32,
    size: (u32, u32),
}

impl LiveFramebuffer {
    fn new(gl: &glow::Context, size: (u32, u32)) -> Result<Self, String> {
        let byte_len = i32::try_from((size.0 as usize).saturating_mul(size.1 as usize).saturating_mul(4))
            .map_err(|_| "场景预览帧尺寸超出限制。".to_string())?;
        // SAFETY: hidden preview owns the current GL context on this thread.
        unsafe {
            let make_rt = || -> Result<(glow::Framebuffer, glow::Renderbuffer), String> {
                let fb = gl.create_framebuffer()?;
                let color = match gl.create_renderbuffer() { Ok(c) => c, Err(e) => { gl.delete_framebuffer(fb); return Err(e); } };
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
                gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, size.0 as i32, size.1 as i32);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
                gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    gl.delete_framebuffer(fb);
                    gl.delete_renderbuffer(color);
                    return Err("无法创建场景预览绘图缓冲区。".into());
                }
                Ok((fb, color))
            };
            let (framebuffer, color) = make_rt()?;
            let (flip_fb, flip_color) = match make_rt() {
                Ok(pair) => pair,
                Err(e) => { gl.delete_framebuffer(framebuffer); gl.delete_renderbuffer(color); return Err(e); }
            };
            let make_pbo = || -> Result<glow::Buffer, String> {
                let b = gl.create_buffer()?;
                gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(b));
                gl.buffer_data_size(glow::PIXEL_PACK_BUFFER, byte_len, glow::STREAM_READ);
                Ok(b)
            };
            let pbo0 = match make_pbo() {
                Ok(b) => b,
                Err(e) => {
                    gl.delete_framebuffer(framebuffer); gl.delete_renderbuffer(color);
                    gl.delete_framebuffer(flip_fb); gl.delete_renderbuffer(flip_color);
                    return Err(e);
                }
            };
            let pbo1 = match make_pbo() {
                Ok(b) => b,
                Err(e) => {
                    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
                    gl.delete_buffer(pbo0);
                    gl.delete_framebuffer(framebuffer); gl.delete_renderbuffer(color);
                    gl.delete_framebuffer(flip_fb); gl.delete_renderbuffer(flip_color);
                    return Err(e);
                }
            };
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            Ok(Self { framebuffer, color, flip_fb, flip_color, pbos: [pbo0, pbo1], active_pbo: 0, has_inflight: false, byte_len, size })
        }
    }

    fn step_only(&mut self, gl: &glow::Context, renderer: &mut Renderer, time: f32, delta: f32) {
        self.has_inflight = false;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            renderer.animate(gl, time, delta);
            renderer.draw_timed(gl, self.size, Fit::Contain, time, delta);
        }
    }

    fn kick_into(&mut self, gl: &glow::Context, slot: usize, renderer: &mut Renderer, time: f32, delta: f32, flip_vertical: bool) -> Result<(), String> {
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        unsafe {
            #[cfg(debug_assertions)]
            for _ in 0..16 { if gl.get_error() == glow::NO_ERROR { break; } }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            renderer.animate(gl, time, delta);
            renderer.draw_timed(gl, self.size, Fit::Contain, time, delta);
            if flip_vertical {
                gl.disable(glow::SCISSOR_TEST);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.flip_fb));
                gl.blit_framebuffer(0, h, w, 0, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.flip_fb));
            } else {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            }
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(self.pbos[slot & 1]));
            for p in [glow::PACK_ROW_LENGTH, glow::PACK_SKIP_ROWS, glow::PACK_SKIP_PIXELS] { gl.pixel_store_i32(p, 0); }
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(0, 0, w, h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::BufferOffset(0));
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            gl.flush();
            #[cfg(debug_assertions)]
            {
                let err = gl.get_error();
                if err != glow::NO_ERROR { return Err(format!("场景预览帧绘制失败（OpenGL {err:#06x}）。")); }
            }
        }
        Ok(())
    }

    fn harvest_from(&mut self, gl: &glow::Context, slot: usize, pixels: &mut [u8]) -> Result<(), String> {
        if pixels.len() != self.byte_len as usize {
            return Err("场景预览帧输出缓冲区大小不匹配。".into());
        }
        unsafe {
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(self.pbos[slot & 1]));
            let ptr = gl.map_buffer_range(glow::PIXEL_PACK_BUFFER, 0, self.byte_len, glow::MAP_READ_BIT);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(ptr, pixels.as_mut_ptr(), pixels.len());
                gl.unmap_buffer(glow::PIXEL_PACK_BUFFER);
            } else {
                gl.get_buffer_sub_data(glow::PIXEL_PACK_BUFFER, 0, pixels);
            }
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
        }
        Ok(())
    }

    unsafe fn delete(self, gl: &glow::Context) {
        unsafe {
            for b in self.pbos { gl.delete_buffer(b); }
            gl.delete_framebuffer(self.flip_fb);
            gl.delete_renderbuffer(self.flip_color);
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_renderbuffer(self.color);
        }
    }
}

fn set_local_daytime(renderer: &mut Renderer) -> u32 {
    let t = unsafe { GetLocalTime() };
    let sec = u32::from(t.wHour) * 3600 + u32::from(t.wMinute) * 60 + u32::from(t.wSecond);
    renderer.set_daytime(sec as f32 / 86_400.0);
    sec
}

impl Drop for PreviewWindow {
    fn drop(&mut self) {
        if let Some(r) = self.renderer.take() { unsafe { r.delete(&self.host.gl) }; }
    }
}

#[cfg(test)]
mod tests {
    use super::{live_dimensions, record_dimensions};

    #[test]
    fn live_dimensions_fit_the_display_and_preserve_the_scene_canvas() {
        assert_eq!(live_dimensions((3840.0, 2160.0), (1920, 1080)), (1920, 1080));
        assert_eq!(live_dimensions((2160.0, 3840.0), (1100, 900)), (506, 900));
        assert_eq!(live_dimensions((3440.0, 1440.0), (1650, 710)), (1650, 691));
        assert_eq!(live_dimensions((320.0, 241.0), (1000, 1000)), (320, 241));
        assert_eq!(live_dimensions((0.0, 0.0), (1280, 720)), (1280, 720));
    }

    #[test]
    fn record_dimensions_guarantees_even_h264_dims_and_portrait() {
        assert_eq!(record_dimensions((3440.0, 1440.0), (1650, 710)), (1650, 690));
        assert_eq!(record_dimensions((320.0, 241.0), (1920, 1080)), (320, 240));
        assert_eq!(record_dimensions((1080.0, 1920.0), (1920, 1080)), (1080, 1920));
        assert_eq!(record_dimensions((2160.0, 3840.0), (3840, 2160)), (2160, 3840));
    }

    #[test]
    fn puppet_shortest_arc_rotation_wraps_cleanly_across_pi() {
        use apolline_scene::puppet::{Animation, Bone, Corner, Mode, Pose, Posed, Puppet};
        use std::collections::HashMap;
        let rest_angle = 175.0_f32.to_radians();
        let crossed_angle = -175.0_f32.to_radians();
        let base_pose = |x: f32, angle: f32| Pose { position: [x, 0.0], angle, scale: [1.0, 1.0] };
        let mut bytes = b"MDLV0016\0".to_vec();
        for w in [0x0180_0009_u32, 1, 1] { bytes.extend_from_slice(&w.to_le_bytes()); }
        bytes.extend_from_slice(b"materials/arm.json\0");
        for w in [0_u32, 0x0180_0009, 3 * 52] { bytes.extend_from_slice(&w.to_le_bytes()); }
        for (x, bone) in [(0.0_f32, 0_u32), (100.0, 1), (200.0, 1)] {
            for f in [x, 0.0, 0.0] { bytes.extend_from_slice(&f.to_le_bytes()); }
            for w in [bone, 0, 0, 0] { bytes.extend_from_slice(&w.to_le_bytes()); }
            for f in [1.0_f32, 0.0, 0.0, 0.0, 0.0, 0.0] { bytes.extend_from_slice(&f.to_le_bytes()); }
        }
        bytes.extend_from_slice(&6_u32.to_le_bytes());
        for idx in [0_u16, 1, 2] { bytes.extend_from_slice(&idx.to_le_bytes()); }
        let skel = bytes.len();
        bytes.extend_from_slice(b"MDLS0002\0");
        for w in [0_u32, 2] { bytes.extend_from_slice(&w.to_le_bytes()); }
        for (parent, x) in [(u32::MAX, 0.0_f32), (0, 100.0)] {
            bytes.push(0);
            for w in [1_u32, parent, 64] { bytes.extend_from_slice(&w.to_le_bytes()); }
            for f in [1.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, 0.0, 0.0, 1.0] {
                bytes.extend_from_slice(&f.to_le_bytes());
            }
            bytes.extend_from_slice(b"{\"tp\":null}\0");
        }
        bytes.extend_from_slice(&[0; 13]);
        let skel_end = bytes.len() as u32;
        bytes[skel + 9..skel + 13].copy_from_slice(&skel_end.to_le_bytes());
        bytes.extend_from_slice(b"MDLA0003\0");
        for w in [0_u32, 1, 7, 0] { bytes.extend_from_slice(&w.to_le_bytes()); }
        bytes.extend_from_slice(b"Animation 1\0loop\0");
        bytes.extend_from_slice(&2.0_f32.to_le_bytes());
        for w in [2_u32, 0, 2] { bytes.extend_from_slice(&w.to_le_bytes()); }
        for x in [0.0_f32, 100.0] {
            for w in [0_u32, 3 * 36] { bytes.extend_from_slice(&w.to_le_bytes()); }
            for _ in 0..3 {
                for f in [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0] { bytes.extend_from_slice(&f.to_le_bytes()); }
            }
        }
        bytes.extend_from_slice(&[0; 9]);

        let mut puppet = Puppet::parse(&bytes).expect("parse minimal puppet");
        let _ = (&Corner { position: [0.0, 0.0], uv: [0.0, 0.0], bones: [0; 4], weights: [0.0; 4] }, &Bone { parent: None, rest: base_pose(0.0, 0.0) }, HashMap::<String, [f32; 2]>::new());
        puppet.bones[1].rest.angle = rest_angle;
        puppet.animations = vec![Animation {
            id: 7, fps: 2.0, frames: 2, mode: Mode::Loop,
            tracks: vec![
                vec![base_pose(0.0, 0.0); 3],
                vec![base_pose(100.0, rest_angle), base_pose(100.0, crossed_angle), base_pose(100.0, rest_angle)],
            ],
        }];

        let half_step = 5.0_f32.to_radians();
        let expected = [100.0 + 100.0 * half_step.cos(), 100.0 * half_step.sin()];
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-2 && (a[1] - b[1]).abs() < 1e-2;
        let mixed = puppet.corners_at(&[Posed { animation: 7, rate: 1.0, blend: 1.0, additive: false }], 0.25);
        let added = puppet.corners_at(&[Posed { animation: 7, rate: 1.0, blend: 0.5, additive: true }], 0.5);
        assert!(near(mixed[2], expected), "mixed={:?} expected={:?}", mixed[2], expected);
        assert!(near(added[2], expected), "added={:?} expected={:?}", added[2], expected);
    }

    #[test]
    fn scene_parse_negative_animation_and_null_light_regressions() {
        use apolline_scene::scene::{Missing, Object, Scene};
        let scene = Scene::parse(
            r#"{"general": {"orthogonalprojection": {"width": 1920, "height": 1080}}, "objects": [
                {"id": 1, "name": "grp", "light": null, "sound": null},
                {"id": 2, "parent": 1, "name": "hero", "image": "models/hero.json",
                 "animationlayers": [{"animation": -1, "visible": true}, {"animation": 3, "visible": true, "rate": 1.0, "blend": 1.0}]}
            ]}"#,
        ).expect("parse scene");
        assert!(!scene.missing().contains(&Missing::Lights));
        assert!(matches!(scene.objects[0], Object::Group));
        let Object::Image(hero) = &scene.objects[1] else { panic!("expected hero image") };
        assert_eq!(hero.animations.len(), 1);
        assert_eq!(hero.animations[0].animation, 3);
    }
}
