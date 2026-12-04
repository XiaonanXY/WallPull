use apolline_scene::{Prepared, Project, Renderer, render::Fit};
use glow::HasContext;
use glutin::config::{ConfigSurfaceTypes, ConfigTemplateBuilder, GlConfig};
use glutin::context::{ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext, PossiblyCurrentGlContext, Version};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::surface::{Surface, SurfaceAttributesBuilder, WindowSurface};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use sha2::{Digest, Sha256};
use std::io::{BufWriter, Read, Write};
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Instant;
use windows::Win32::System::SystemInformation::GetLocalTime;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

pub fn render_live_frames(project_dir: &Path, assets: Option<&Path>, props_file: Option<&Path>, input: impl Read, output: impl Write) -> Result<(), String> {
    let (_, prepared) = prepare_scene(project_dir, assets, props_file)?;
    let event_loop = EventLoop::new().map_err(|e| format!("无法初始化场景预览：{e}"))?;
    let mut live = LiveFrames { prepared: Some(prepared), input, output: BufWriter::with_capacity(256 * 1024, output), result: None };
    event_loop.run_app(&mut live).map_err(|e| format!("无法运行场景预览：{e}"))?;
    live.result.unwrap_or_else(|| Err("场景预览未能开始渲染。".into()))
}

#[derive(Debug, Clone, Copy)]
pub struct RecordSceneSpec {
    pub max_width: u32,
    pub max_height: u32,
    pub fps: u32,
    pub total_frames: u32,
    pub warmup_frames: u32,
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

struct LiveFrames<Input, Output: Write> { prepared: Option<Prepared>, input: Input, output: BufWriter<Output>, result: Option<Result<(), String>> }

struct RecordFrames<Output: Write> {
    prepared: Option<Prepared>,
    spec: RecordSceneSpec,
    output: BufWriter<Output>,
    result: Option<Result<(), String>>,
}

impl<Output: Write> ApplicationHandler for RecordFrames<Output> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(prepared) = self.prepared.take() else { return };
        let canvas = prepared.scene.size;
        self.result = Some(PreviewWindow::new(event_loop, "WallPullRecorder", prepared)
            .and_then(|mut win| win.record_frames(canvas, self.spec, &mut self.output)));
        event_loop.exit();
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

impl<Input: Read, Output: Write> ApplicationHandler for LiveFrames<Input, Output> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(prepared) = self.prepared.take() else { return };
        let (canvas, clock_only) = (prepared.scene.size, minute_clock_only(&prepared.scene));
        self.result = Some(PreviewWindow::new(event_loop, "WallPull", prepared)
            .and_then(|mut win| win.stream_frames(canvas, clock_only, &mut self.input, &mut self.output)));
        event_loop.exit();
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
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
    let (w, h) = live_dimensions(canvas, target);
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

fn prepare_scene(project_dir: &Path, assets: Option<&Path>, props_file: Option<&Path>) -> Result<(String, Prepared), String> {
    let mut project = Project::open(project_dir, assets).map_err(|e| format!("无法读取原始场景项目：{e}"))?;
    if let Some(path) = props_file { apply_saved_property_overrides(&mut project, path); }
    let prepared = project.prepare_pointed_best_effort().map_err(|e| format!("暂不支持完整预览此场景：{e}"))?;
    if prepared.layers.is_empty() { return Err("此场景没有可绘制的 2D 图层。".into()); }
    Ok((project.title, prepared))
}

struct PreviewWindow {
    renderer: Option<Renderer>, gl: glow::Context, context: PossiblyCurrentContext,
    _surface: Surface<WindowSurface>, _window: Window, started: Instant, last_frame: Instant, update_daytime: bool,
}

impl PreviewWindow {
    fn new(event_loop: &ActiveEventLoop, title: &str, prepared: Prepared) -> Result<Self, String> {
        let stage = prepared.stage_best_effort().map_err(|e| format!("无法初始化场景脚本：{e}"))?;
        let (w, h) = prepared.scene.size;
        let scale = if w > 0.0 && h > 0.0 { (1280.0 / w).min(720.0 / h).min(1.0) } else { 1.0 };
        let window = event_loop.create_window(
            Window::default_attributes().with_title(title).with_inner_size(LogicalSize::new((w * scale).max(1.0), (h * scale).max(1.0))).with_visible(false),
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
        let mut renderer = match unsafe { Renderer::new(&gl, &prepared.scene, &prepared.layers) } {
            Ok(r) => r,
            Err(e) => { let _ = context.make_not_current_in_place(); return Err(format!("无法初始化场景渲染：{e}")); }
        };
        if let Some(s) = stage { renderer.script(s); }
        let update_daytime = renderer.needs().daytime;
        renderer.set_spectrum(&[0.0; 64], &[0.0; 64]);
        let now = Instant::now();
        Ok(Self { renderer: Some(renderer), gl, context, _surface: surface, _window: window, started: now, last_frame: now, update_daytime })
    }

    fn stream_frames(&mut self, canvas: (f32, f32), clock_only: bool, input: &mut impl Read, output: &mut impl Write) -> Result<(), String> {
        let renderer = self.renderer.as_mut().ok_or_else(|| "场景渲染已结束。".to_string())?;
        let needs = renderer.needs();
        let still = !needs.pointer && !needs.daytime && !needs.audio && if clock_only { !renderer.animated_content() } else { !renderer.animated() };
        let (gl, mut buffer, mut pixels, mut command) = (&self.gl, None::<LiveFramebuffer<'_>>, Vec::new(), [0; crate::live_scene::COMMAND_BYTES]);
        loop {
            if let Err(e) = input.read_exact(&mut command) {
                return if e.kind() == std::io::ErrorKind::UnexpectedEof { Ok(()) } else { Err(format!("无法读取场景预览尺寸：{e}")) };
            }
            if still { return output.write_all(&[0; 8]).and_then(|()| output.flush()).map_err(|e| format!("无法返回静态场景状态：{e}")); }
            let (raw_size, pointer) = crate::live_scene::RenderTarget::decode(command)?;
            let size = live_dimensions(canvas, raw_size);
            if buffer.as_ref().is_none_or(|b| b.size != size) {
                drop(buffer.take());
                buffer = Some(LiveFramebuffer::new(gl, size)?);
                pixels.resize(size.0 as usize * size.1 as usize * 4, 0);
            }
            let Some(fb) = buffer.as_ref() else { return Err("无法分配场景预览帧。".into()) };
            let now = Instant::now();
            let (time, delta) = (now.duration_since(self.started).as_secs_f32(), now.duration_since(self.last_frame).as_secs_f32().min(0.25));
            self.last_frame = now;
            renderer.follow(pointer, delta);
            if self.update_daytime { set_local_daytime(renderer); }
            fb.render(renderer, time, delta, &mut pixels)?;
            let ((w, h), stride) = (size, size.0 as usize * 4);
            for row in 0..h as usize / 2 {
                let (top, bottom) = pixels.split_at_mut((h as usize - 1 - row) * stride);
                top[row * stride..(row + 1) * stride].swap_with_slice(&mut bottom[..stride]);
            }
            output.write_all(&w.to_le_bytes()).and_then(|()| output.write_all(&h.to_le_bytes()))
                .and_then(|()| output.write_all(&pixels)).and_then(|()| output.flush())
                .map_err(|e| format!("无法发送场景预览帧：{e}"))?;
        }
    }

    fn record_frames(&mut self, canvas: (f32, f32), spec: RecordSceneSpec, output: &mut impl Write) -> Result<(), String> {
        let renderer = self.renderer.as_mut().ok_or_else(|| "场景渲染器未就绪。".to_string())?;
        let fps = spec.fps.clamp(15, 60);
        let size = record_dimensions(canvas, (spec.max_width.max(320), spec.max_height.max(180)));
        let fb = LiveFramebuffer::new(&self.gl, size)?;
        let (w, h) = size;
        let stride = w as usize * 4;
        let mut pixels = vec![0u8; stride * h as usize];

        output.write_all(&w.to_le_bytes())
            .and_then(|()| output.write_all(&h.to_le_bytes()))
            .and_then(|()| output.flush())
            .map_err(|e| format!("写入场景录制头失败：{e}"))?;

        let dt = 1.0f32 / fps as f32;
        let center_ptr = [0.0f32, 0.0f32];
        if self.update_daytime { set_local_daytime(renderer); }

        for i in 0..spec.warmup_frames {
            let t = i as f32 * dt;
            renderer.follow(center_ptr, dt);
            fb.render(renderer, t, dt, &mut pixels)?;
        }

        for i in 0..spec.total_frames {
            let t = (spec.warmup_frames + i) as f32 * dt;
            renderer.follow(center_ptr, dt);
            if self.update_daytime && i % fps == 0 { set_local_daytime(renderer); }
            fb.render(renderer, t, dt, &mut pixels)?;
            for row in 0..h as usize / 2 {
                let (top, bottom) = pixels.split_at_mut((h as usize - 1 - row) * stride);
                top[row * stride..(row + 1) * stride].swap_with_slice(&mut bottom[..stride]);
            }
            if let Err(e) = output.write_all(&pixels) {
                if e.kind() == std::io::ErrorKind::BrokenPipe { return Ok(()); }
                return Err(format!("输出场景录制帧失败：{e}"));
            }
        }
        let _ = output.flush();
        Ok(())
    }
}

struct LiveFramebuffer<'a> { gl: &'a glow::Context, framebuffer: glow::Framebuffer, color: glow::Renderbuffer, size: (u32, u32) }
impl<'a> LiveFramebuffer<'a> {
    fn new(gl: &'a glow::Context, size: (u32, u32)) -> Result<Self, String> {
        // SAFETY: hidden preview owns the current GL context on this thread.
        let (framebuffer, color) = unsafe {
            let fb = gl.create_framebuffer()?;
            let color = match gl.create_renderbuffer() { Ok(c) => c, Err(e) => { gl.delete_framebuffer(fb); return Err(e); } };
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, size.0 as i32, size.1 as i32);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
            (fb, color)
        };
        let buffer = Self { gl, framebuffer, color, size };
        if unsafe { gl.check_framebuffer_status(glow::FRAMEBUFFER) } != glow::FRAMEBUFFER_COMPLETE {
            return Err("无法创建场景预览绘图缓冲区。".into());
        }
        Ok(buffer)
    }

    fn render(&self, renderer: &mut Renderer, time: f32, delta: f32, pixels: &mut [u8]) -> Result<(), String> {
        let gl = self.gl;
        // SAFETY: framebuffer belongs to this thread's GL context; `pixels` holds exact RGBA8 bytes.
        unsafe {
            for _ in 0..16 { if gl.get_error() == glow::NO_ERROR { break; } }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            renderer.animate(gl, time, delta);
            renderer.draw_timed(gl, self.size, Fit::Contain, time, delta);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            for p in [glow::PACK_ROW_LENGTH, glow::PACK_SKIP_ROWS, glow::PACK_SKIP_PIXELS] { gl.pixel_store_i32(p, 0); }
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.read_pixels(0, 0, self.size.0 as i32, self.size.1 as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(pixels)));
            let err = gl.get_error();
            if err != glow::NO_ERROR { return Err(format!("场景预览帧绘制失败（OpenGL {err:#06x}）。")); }
        }
        Ok(())
    }
}

impl Drop for LiveFramebuffer<'_> {
    fn drop(&mut self) {
        // SAFETY: dropped while GL context is still current.
        unsafe { self.gl.delete_framebuffer(self.framebuffer); self.gl.delete_renderbuffer(self.color); }
    }
}

fn set_local_daytime(renderer: &mut Renderer) {
    // SAFETY: GetLocalTime writes to a valid stack struct.
    let t = unsafe { GetLocalTime() };
    renderer.set_daytime((f32::from(t.wHour) * 3600.0 + f32::from(t.wMinute) * 60.0 + f32::from(t.wSecond)) / 86_400.0);
}

impl Drop for PreviewWindow {
    fn drop(&mut self) {
        // SAFETY: event loop holds exclusive ownership of the current GL context.
        if let Some(r) = self.renderer.take() { unsafe { r.delete(&self.gl) }; }
        let _ = self.context.make_not_current_in_place();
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
    fn record_dimensions_guarantees_even_h264_dims() {
        assert_eq!(record_dimensions((3440.0, 1440.0), (1650, 710)), (1650, 690));
        assert_eq!(record_dimensions((320.0, 241.0), (1920, 1080)), (320, 240));
        assert_eq!(record_dimensions((3840.0, 2160.0), (1920, 1080)), (1920, 1080));
    }
}
