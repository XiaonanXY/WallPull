use apolline_scene::{Prepared, Project, Renderer, render::Fit};
use glow::HasContext;
use glutin::config::{ConfigSurfaceTypes, ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext,
    PossiblyCurrentGlContext, Version,
};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::surface::{Surface, SurfaceAttributesBuilder, WindowSurface};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Instant;
use windows::Win32::System::SystemInformation::GetLocalTime;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

pub fn render_live_frames(
    project_dir: &Path,
    assets: Option<&Path>,
    props_file: Option<&Path>,
    input: impl Read,
    output: impl Write,
) -> Result<(), String> {
    let (_, prepared) = prepare_scene(project_dir, assets, props_file)?;
    let event_loop = EventLoop::new().map_err(|error| format!("无法初始化场景预览：{error}"))?;
    let mut live = LiveFrames {
        prepared: Some(prepared),
        input,
        output,
        result: None,
    };
    event_loop
        .run_app(&mut live)
        .map_err(|error| format!("无法运行场景预览：{error}"))?;
    live.result
        .unwrap_or_else(|| Err("场景预览未能开始渲染。".into()))
}

struct LiveFrames<Input, Output> {
    prepared: Option<Prepared>,
    input: Input,
    output: Output,
    result: Option<Result<(), String>>,
}

impl<Input: Read, Output: Write> ApplicationHandler for LiveFrames<Input, Output> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(prepared) = self.prepared.take() else {
            return;
        };
        let canvas = prepared.scene.size;
        let clock_only = minute_clock_only(&prepared.scene);
        self.result = Some(
            PreviewWindow::new(event_loop, "WallPull", prepared).and_then(|mut window| {
                window.stream_frames(canvas, clock_only, &mut self.input, &mut self.output)
            }),
        );
        event_loop.exit();
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

fn minute_clock_only(scene: &apolline_scene::Scene) -> bool {
    // Fingerprints of the stock digital clock and its workshop-exported variant.
    // Treat a script as a static overlay only with an exact match and seconds disabled.
    const STOCK_CLOCKS: [&str; 2] = [
        "0bd7996106b7426571a50421d644e493d66ee9ef51cfc5586abff5319aa65b4e",
        "512c4f8866c4485bb4b6c42a0260144656e28734fb8929f2c4b9ca436dad5b61",
    ];
    scene.animations.is_empty()
        && !scene.scripts.is_empty()
        && scene.scripts.iter().all(|script| {
            script.target == apolline_scene::scene::Target::Object("text")
                && script
                    .properties
                    .get("showSeconds")
                    .and_then(serde_json::Value::as_bool)
                    == Some(false)
                && STOCK_CLOCKS.contains(
                    &hex::encode(Sha256::digest(script.source.trim().replace("\r\n", "\n")))
                        .as_str(),
                )
        })
}

fn live_dimensions(canvas: (f32, f32), target: (u32, u32)) -> (u32, u32) {
    let scale = (target.0 as f32 / canvas.0)
        .min(target.1 as f32 / canvas.1)
        .min(1.0);
    (
        (canvas.0 * scale).round().max(1.0) as u32,
        (canvas.1 * scale).round().max(1.0) as u32,
    )
}

fn apply_saved_property_overrides(project: &mut Project, props_file: &Path) {
    let Ok(bytes) = std::fs::read(props_file) else {
        return;
    };
    let Ok(serde_json::Value::Object(raw_map)) = serde_json::from_slice(&bytes) else {
        return;
    };
    let mut coerced = apolline_scene::properties::Values::new();
    for prop in &project.properties().properties {
        let Some(raw) = raw_map.get(&prop.key) else {
            continue;
        };
        let value = match &prop.kind {
            apolline_scene::properties::Kind::Bool => raw.as_bool().map(serde_json::Value::Bool),
            apolline_scene::properties::Kind::Slider {
                min,
                max,
                fractional,
            } => {
                let num = raw
                    .as_f64()
                    .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<f64>().ok()));
                num.filter(|n| n.is_finite()).map(|n| {
                    let clamped = n.clamp(*min, *max);
                    if *fractional {
                        serde_json::json!(clamped)
                    } else {
                        serde_json::json!(clamped.round() as i64)
                    }
                })
            }
            apolline_scene::properties::Kind::Combo(choices) => {
                let raw_text = match raw {
                    serde_json::Value::String(s) => s.as_str().to_owned(),
                    other => other.to_string(),
                };
                choices
                    .iter()
                    .find(|c| {
                        c.value == *raw
                            || match &c.value {
                                serde_json::Value::String(s) => s == &raw_text,
                                other => other.to_string() == raw_text,
                            }
                    })
                    .map(|c| c.value.clone())
            }
            apolline_scene::properties::Kind::Color | apolline_scene::properties::Kind::Text => {
                raw.as_str().map(|s| serde_json::Value::String(s.to_owned()))
            }
            apolline_scene::properties::Kind::Unsupported(_) => None,
        };
        if let Some(val) = value {
            coerced.insert(prop.key.clone(), val);
        }
    }
    if !coerced.is_empty() {
        let _ = project.set_properties(&coerced);
    }
}

fn prepare_scene(
    project_dir: &Path,
    assets: Option<&Path>,
    props_file: Option<&Path>,
) -> Result<(String, Prepared), String> {
    let mut project = Project::open(project_dir, assets)
        .map_err(|error| format!("无法读取原始场景项目：{error}"))?;
    if let Some(path) = props_file {
        apply_saved_property_overrides(&mut project, path);
    }
    let prepared = project
        .prepare_pointed_best_effort()
        .map_err(|error| format!("暂不支持完整预览此场景：{error}"))?;
    if prepared.layers.is_empty() {
        return Err("此场景没有可绘制的 2D 图层。".into());
    }
    Ok((project.title, prepared))
}

struct PreviewWindow {
    renderer: Option<Renderer>,
    gl: glow::Context,
    context: PossiblyCurrentContext,
    _surface: Surface<WindowSurface>,
    _window: Window,
    started: Instant,
    last_frame: Instant,
    update_daytime: bool,
}

impl PreviewWindow {
    fn new(
        event_loop: &ActiveEventLoop,
        title: &str,
        prepared: Prepared,
    ) -> Result<Self, String> {
        let stage = prepared
            .stage_best_effort()
            .map_err(|error| format!("无法初始化场景脚本：{error}"))?;
        let (width, height) = prepared.scene.size;
        let scale = (1280.0 / width).min(720.0 / height).min(1.0);
        let attributes = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(
                (width * scale).max(1.0),
                (height * scale).max(1.0),
            ))
            .with_visible(false);
        let window = event_loop
            .create_window(attributes)
            .map_err(|error| format!("无法创建场景预览窗口：{error}"))?;
        let window_handle = window
            .window_handle()
            .map_err(|error| format!("无法取得预览窗口句柄：{error}"))?
            .as_raw();
        let display_handle = window
            .display_handle()
            .map_err(|error| format!("无法取得预览显示句柄：{error}"))?
            .as_raw();
        // The window owns both handles and outlives the GL display, context and surface.
        let display = unsafe {
            Display::new(
                display_handle,
                DisplayApiPreference::Wgl(Some(window_handle)),
            )
        }
        .map_err(|error| format!("无法初始化 Windows OpenGL：{error}"))?;
        let template = ConfigTemplateBuilder::new()
            .with_surface_type(ConfigSurfaceTypes::WINDOW)
            .compatible_with_native_window(window_handle)
            .build();
        let config = unsafe { display.find_configs(template) }
            .map_err(|error| format!("无法查询 OpenGL 配置：{error}"))?
            .max_by_key(GlConfig::hardware_accelerated)
            .ok_or_else(|| "没有兼容的 OpenGL 窗口配置。".to_string())?;
        let context_attributes = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .with_profile(GlProfile::Core)
            .build(Some(window_handle));
        let context = unsafe { display.create_context(&config, &context_attributes) }
            .map_err(|error| format!("场景预览需要 OpenGL 3.3：{error}"))?;
        let size = window.inner_size();
        let surface_attributes = SurfaceAttributesBuilder::<WindowSurface>::new().build(
            window_handle,
            NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
        );
        let surface = unsafe { display.create_window_surface(&config, &surface_attributes) }
            .map_err(|error| format!("无法创建场景预览绘图表面：{error}"))?;
        let context = context
            .make_current(&surface)
            .map_err(|error| format!("无法启用 OpenGL 上下文：{error}"))?;
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };
        let mut renderer = unsafe { Renderer::new(&gl, &prepared.scene, &prepared.layers) }
            .map_err(|error| format!("无法初始化场景渲染：{error}"))?;
        if let Some(stage) = stage {
            renderer.script(stage);
        }
        let needs = renderer.needs();
        renderer.set_spectrum(&[0.0; 64], &[0.0; 64]);
        let now = Instant::now();
        Ok(Self {
            renderer: Some(renderer),
            gl,
            context,
            _surface: surface,
            _window: window,
            started: now,
            last_frame: now,
            update_daytime: needs.daytime,
        })
    }

    fn stream_frames(
        &mut self,
        canvas: (f32, f32),
        clock_only: bool,
        input: &mut impl Read,
        output: &mut impl Write,
    ) -> Result<(), String> {
        let renderer = self
            .renderer
            .as_mut()
            .ok_or_else(|| "场景渲染已结束。".to_string())?;
        let needs = renderer.needs();
        let still = !needs.pointer
            && !needs.daytime
            && !needs.audio
            && if clock_only {
                !renderer.animated_content()
            } else {
                !renderer.animated()
            };
        let gl = &self.gl;
        let mut buffer = None;
        let mut pixels = Vec::new();
        let mut command = [0; crate::live_scene::COMMAND_BYTES];
        loop {
            if let Err(error) = input.read_exact(&mut command) {
                return if error.kind() == std::io::ErrorKind::UnexpectedEof {
                    Ok(())
                } else {
                    Err(format!("无法读取场景预览尺寸：{error}"))
                };
            }
            if still {
                return output
                    .write_all(&[0; 8])
                    .and_then(|()| output.flush())
                    .map_err(|error| format!("无法返回静态场景状态：{error}"));
            }
            let (size, pointer) = crate::live_scene::RenderTarget::decode(command)?;
            let size = live_dimensions(canvas, size);
            if buffer
                .as_ref()
                .is_none_or(|buffer: &LiveFramebuffer<'_>| buffer.size != size)
            {
                buffer = Some(LiveFramebuffer::new(gl, size)?);
                pixels.resize(size.0 as usize * size.1 as usize * 4, 0);
            }
            let Some(buffer) = buffer.as_ref() else {
                return Err("无法分配场景预览帧。".into());
            };

            let now = Instant::now();
            let time = now.duration_since(self.started).as_secs_f32();
            let delta = now.duration_since(self.last_frame).as_secs_f32().min(0.25);
            self.last_frame = now;
            renderer.follow(pointer, delta);
            if self.update_daytime {
                set_local_daytime(renderer);
            }
            buffer.render(renderer, time, delta, &mut pixels)?;
            let (width, height) = size;
            let stride = width as usize * 4;
            for row in 0..height as usize / 2 {
                let opposite = (height as usize - 1 - row) * stride;
                let (top, bottom) = pixels.split_at_mut(opposite);
                top[row * stride..(row + 1) * stride].swap_with_slice(&mut bottom[..stride]);
            }
            output
                .write_all(&width.to_le_bytes())
                .and_then(|()| output.write_all(&height.to_le_bytes()))
                .and_then(|()| output.write_all(&pixels))
                .and_then(|()| output.flush())
                .map_err(|error| format!("无法发送场景预览帧：{error}"))?;
        }
    }
}

struct LiveFramebuffer<'a> {
    gl: &'a glow::Context,
    framebuffer: glow::Framebuffer,
    color: glow::Renderbuffer,
    size: (u32, u32),
}

impl<'a> LiveFramebuffer<'a> {
    fn new(gl: &'a glow::Context, size: (u32, u32)) -> Result<Self, String> {
        // SAFETY: the hidden preview owns the current GL context for this entire loop.
        let (framebuffer, color) = unsafe {
            let framebuffer = gl.create_framebuffer()?;
            let color = match gl.create_renderbuffer() {
                Ok(color) => color,
                Err(error) => {
                    gl.delete_framebuffer(framebuffer);
                    return Err(error);
                }
            };
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::RGBA8,
                size.0 as i32,
                size.1 as i32,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(color),
            );
            (framebuffer, color)
        };
        let buffer = Self {
            gl,
            framebuffer,
            color,
            size,
        };
        // SAFETY: the framebuffer just created is bound on this thread's current GL context.
        if unsafe { gl.check_framebuffer_status(glow::FRAMEBUFFER) } != glow::FRAMEBUFFER_COMPLETE {
            return Err("无法创建场景预览绘图缓冲区。".into());
        }
        Ok(buffer)
    }

    fn render(
        &self,
        renderer: &mut Renderer,
        time: f32,
        delta: f32,
        pixels: &mut [u8],
    ) -> Result<(), String> {
        let gl = self.gl;
        // SAFETY: this framebuffer belongs to the current GL context. pixels holds exactly
        // four bytes per output pixel and these PACK settings do not add padding or offsets.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            renderer.animate(gl, time, delta);
            renderer.draw_timed(gl, self.size, Fit::Contain, time, delta);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            gl.pixel_store_i32(glow::PACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(glow::PACK_SKIP_ROWS, 0);
            gl.pixel_store_i32(glow::PACK_SKIP_PIXELS, 0);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.read_pixels(
                0,
                0,
                self.size.0 as i32,
                self.size.1 as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(pixels)),
            );
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(format!("场景预览帧绘制失败（OpenGL {error:#06x}）。"));
            }
        }
        Ok(())
    }
}

impl Drop for LiveFramebuffer<'_> {
    fn drop(&mut self) {
        // SAFETY: the framebuffer is dropped before the preview's owning context.
        unsafe {
            self.gl.delete_framebuffer(self.framebuffer);
            self.gl.delete_renderbuffer(self.color);
        }
    }
}

fn set_local_daytime(renderer: &mut Renderer) {
    let time = unsafe { GetLocalTime() };
    let seconds =
        f32::from(time.wHour) * 3600.0 + f32::from(time.wMinute) * 60.0 + f32::from(time.wSecond);
    renderer.set_daytime(seconds / 86_400.0);
}

impl Drop for PreviewWindow {
    fn drop(&mut self) {
        if let Some(renderer) = self.renderer.take() {
            // The event loop has exclusive ownership of this current context.
            unsafe { renderer.delete(&self.gl) };
        }
        let _ = self.context.make_not_current_in_place();
    }
}

#[cfg(test)]
mod tests {
    use super::live_dimensions;

    #[test]
    fn live_dimensions_fit_the_display_and_preserve_the_scene_canvas() {
        assert_eq!(
            live_dimensions((3840.0, 2160.0), (1920, 1080)),
            (1920, 1080)
        );
        assert_eq!(live_dimensions((2160.0, 3840.0), (1100, 900)), (506, 900));
        assert_eq!(live_dimensions((3440.0, 1440.0), (1650, 710)), (1650, 691));
        assert_eq!(live_dimensions((320.0, 241.0), (1000, 1000)), (320, 241));
    }
}
