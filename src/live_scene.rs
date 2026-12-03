use crate::media::sanitize_cache_key;
use crate::models::{WallpaperItem, clean_path_str};
use crate::process_runner::assign_child_to_job;
use crate::settings::cache_root;
use crate::we_bridge::try_find_install_directory;
use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;
use std::fs;
use std::io::BufWriter;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

pub fn is_runnable_scene_project(item: &WallpaperItem) -> bool {
    if !item.original_type.eq_ignore_ascii_case("scene") || item.item_type == "video" {
        return false;
    }
    if item.workshop_directory.trim().is_empty() {
        return false;
    }
    let dir = Path::new(&item.workshop_directory);
    dir.join("project.json").is_file()
        && (dir.join("scene.pkg").is_file() || dir.join("scene.json").is_file())
}

pub fn scene_properties_path(workshop_id: &str) -> Option<PathBuf> {
    if workshop_id.trim().is_empty() {
        return None;
    }
    let safe_id = sanitize_cache_key(workshop_id);
    Some(cache_root().join("scene-properties").join(format!("{safe_id}.json")))
}

pub fn load_scene_properties(workshop_id: &str) -> Option<serde_json::Map<String, Value>> {
    let path = scene_properties_path(workshop_id)?;
    let bytes = fs::read(path).ok()?;
    match serde_json::from_slice::<Value>(&bytes).ok()? {
        Value::Object(map) if !map.is_empty() => Some(map),
        _ => None,
    }
}

pub fn save_scene_properties(workshop_id: &str, props: &Value) -> Result<PathBuf, String> {
    if !props.is_object() {
        return Err("壁纸属性格式无效。".into());
    }
    let path = scene_properties_path(workshop_id)
        .ok_or_else(|| "无法定位壁纸属性缓存路径。".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建属性缓存目录：{e}"))?;
    }
    let serialized =
        serde_json::to_vec_pretty(props).map_err(|e| format!("无法序列化壁纸属性：{e}"))?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp, serialized).map_err(|e| format!("无法写入壁纸属性：{e}"))?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("无法保存壁纸属性：{e}")
        })?;
    }
    Ok(path)
}

pub fn scene_live_poster_path(workshop_id: &str, workshop_dir: &Path) -> Option<PathBuf> {
    if workshop_id.trim().is_empty() {
        return None;
    }
    let manifest = if workshop_dir.join("scene.pkg").is_file() {
        workshop_dir.join("scene.pkg")
    } else if workshop_dir.join("scene.json").is_file() {
        workshop_dir.join("scene.json")
    } else {
        return None;
    };
    let meta = fs::metadata(&manifest).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let props_sig = scene_properties_path(workshop_id)
        .and_then(|p| fs::metadata(p).ok())
        .map(|pm| {
            let pmtime = pm
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            format!("-p{}-{pmtime}", pm.len())
        })
        .unwrap_or_default();
    let safe_id = sanitize_cache_key(workshop_id);
    Some(
        cache_root()
            .join("scene-live-posters")
            .join(format!("{safe_id}-{}-{mtime}{props_sig}-v1.jpg", meta.len())),
    )
}

pub fn existing_scene_live_poster(workshop_id: &str, workshop_dir: &Path) -> Option<String> {
    let path = scene_live_poster_path(workshop_id, workshop_dir)?;
    let meta = fs::metadata(&path).ok()?;
    if meta.is_file() && meta.len() >= 1024 {
        Some(clean_path_str(&path))
    } else {
        None
    }
}

fn save_scene_live_poster_if_needed(item: &WallpaperItem, state: &SessionState) -> Option<String> {
    let dest = scene_live_poster_path(&item.workshop_id, Path::new(&item.workshop_directory))?;
    if fs::metadata(&dest).map(|m| m.is_file() && m.len() >= 1024).unwrap_or(false) {
        return None;
    }
    let snapshot = {
        let Ok(guard) = state.0.lock() else {
            return None;
        };
        if guard.pixels.len() <= FRAME_HEADER {
            return None;
        }
        let w = read_u32(&guard.pixels, 4);
        let h = read_u32(&guard.pixels, 8);
        if w < 240 || h < 135 {
            return None;
        }
        let need = FRAME_HEADER + (w as usize) * (h as usize) * 4;
        if guard.pixels.len() < need {
            return None;
        }
        (w, h, guard.pixels[FRAME_HEADER..need].to_vec())
    };
    let (w, h, rgba) = snapshot;
    let parent = dest.parent()?;
    if fs::create_dir_all(parent).is_err() {
        return None;
    }
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&px[..3]);
    }
    let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
    let encoded = fs::File::create(&tmp).ok().and_then(|file| {
        let mut encoder = JpegEncoder::new_with_quality(BufWriter::new(file), 92);
        encoder.encode(&rgb, w, h, ExtendedColorType::Rgb8).ok()
    });
    if encoded.is_some() {
        if fs::rename(&tmp, &dest).is_ok() {
            return Some(clean_path_str(&dest));
        }
        let _ = fs::remove_file(&tmp);
    } else {
        let _ = fs::remove_file(&tmp);
    }
    None
}
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Environment, ICoreWebView2WebResourceRequestedEventArgs,
};
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::w;

const FRAME_URL: &str = "https://live-scene.wallpapervault/";
const MAX_SESSIONS: usize = 24;
const MAX_LEASES_PER_SESSION: usize = 4;
const MAX_DIMENSION: u32 = 4096;
const MAX_PIXELS: u32 = 3840 * 2160;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(25);
const FRAME_INTERVAL: Duration = Duration::from_nanos(33_333_333);
const EXPIRE_AFTER: Duration = Duration::from_secs(90);
const IDLE_KEEPALIVE: Duration = Duration::from_secs(15);
const FRAME_HEADER: usize = 12;
pub(crate) const COMMAND_BYTES: usize = 16;
pub(crate) const OFFSCREEN_POINTER: [f32; 2] = [-10.0, -10.0];

#[derive(Clone, Copy)]
pub(crate) struct RenderTarget {
    size: (u32, u32),
    pointer: [f32; 2],
}

impl RenderTarget {
    fn from_payload(payload: &Value) -> Result<Self, String> {
        let dimension = |key: &str| payload[key].as_u64().and_then(|n| u32::try_from(n).ok());
        let size = dimension("width")
            .zip(dimension("height"))
            .ok_or("场景预览尺寸无效。")?;
        let mut target = Self {
            size: fit_pixels(size)?,
            pointer: OFFSCREEN_POINTER,
        };
        target.set_pointer(payload);
        Ok(target)
    }

    fn set_pointer(&mut self, payload: &Value) {
        if let (Some(x), Some(y)) = (payload["x"].as_f64(), payload["y"].as_f64()) {
            if (-2.0..=2.0).contains(&x) && (-2.0..=2.0).contains(&y) {
                self.pointer = [x.clamp(-1.0, 1.0) as f32, y.clamp(-1.0, 1.0) as f32];
            } else {
                self.pointer = OFFSCREEN_POINTER;
            }
        }
    }

    fn encode(self) -> [u8; COMMAND_BYTES] {
        let mut bytes = [0; COMMAND_BYTES];
        for (part, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip([
            self.size.0,
            self.size.1,
            self.pointer[0].to_bits(),
            self.pointer[1].to_bits(),
        ]) {
            part.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    pub(crate) fn decode(bytes: [u8; COMMAND_BYTES]) -> Result<((u32, u32), [f32; 2]), String> {
        let size = (read_u32(&bytes, 0), read_u32(&bytes, 4));
        if !valid_dimensions(size) {
            return Err("场景预览尺寸超出支持范围。".into());
        }
        let pointer = [
            f32::from_bits(read_u32(&bytes, 8)),
            f32::from_bits(read_u32(&bytes, 12)),
        ];
        if pointer
            .iter()
            .any(|coordinate| !(-10.0..=10.0).contains(coordinate))
        {
            return Err("场景预览指针位置无效。".into());
        }
        Ok((size, pointer))
    }
}

fn fit_pixels((width, height): (u32, u32)) -> Result<(u32, u32), String> {
    if width == 0 || height == 0 {
        return Err("场景预览尺寸无效。".into());
    }
    let scale = f64::from(MAX_DIMENSION) / f64::from(width.max(height));
    let area_scale = (f64::from(MAX_PIXELS) / (f64::from(width) * f64::from(height))).sqrt();
    let scale = scale.min(area_scale).min(1.0);
    Ok((
        (f64::from(width) * scale).floor().max(1.0) as u32,
        (f64::from(height) * scale).floor().max(1.0) as u32,
    ))
}

fn valid_dimensions((width, height): (u32, u32)) -> bool {
    (1..=MAX_DIMENSION).contains(&width)
        && (1..=MAX_DIMENSION).contains(&height)
        && width * height <= MAX_PIXELS
}

fn read_u32(bytes: &[u8], start: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&bytes[start..start + 4]);
    u32::from_le_bytes(word)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Starting,
    Live,
    Static,
    Failed,
    Gone,
}

struct State {
    target: RenderTarget,
    phase: Phase,
    error: Option<String>,
    last_poll: Instant,
    serial: u32,
    pixels: Vec<u8>,
    saved_poster: Option<String>,
}

type SessionState = Arc<(Mutex<State>, Condvar)>;

struct Lease {
    target: RenderTarget,
    request_id: Option<String>,
    reported: Phase,
}

struct Session {
    id: String,
    leases: HashMap<String, Lease>,
    state: SessionState,
    idle_since: Option<Instant>,
}

impl Session {
    fn update_target(&self) {
        if let Some(target) = self
            .leases
            .values()
            .max_by_key(|lease| lease.target.size.0 * lease.target.size.1)
            && let Ok(mut state) = self.state.0.lock()
        {
            state.target = target.target;
            self.state.1.notify_one();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        set_phase(&self.state, Phase::Gone, None);
    }
}

pub(crate) struct SceneReply {
    pub(crate) payload: Value,
    pub(crate) request_id: Option<String>,
}

#[derive(Clone, Default)]
pub(crate) struct FrameRouter(Arc<Mutex<HashMap<u64, SessionState>>>);

#[derive(Default)]
pub(crate) struct LiveScenes {
    pub(crate) frames: FrameRouter,
    next_key: u64,
    sessions: HashMap<u64, Session>,
}

impl LiveScenes {
    pub(crate) fn invalidate(&mut self, id: &str) {
        if let Some(key) = self
            .sessions
            .iter()
            .find_map(|(key, session)| (session.id == id).then_some(*key))
        {
            self.remove(key);
        }
    }

    pub(crate) fn open(
        &mut self,
        item: WallpaperItem,
        payload: &Value,
        request_id: Option<String>,
        changed: impl Fn(u64) + Send + 'static,
    ) -> Result<u64, String> {
        let lease_id = read_lease(payload)?;
        let target = RenderTarget::from_payload(payload)?;
        if !is_runnable_scene_project(&item) {
            return Err("此壁纸没有可打开的预览。".into());
        }
        self.reap();
        let existing_key = self
            .sessions
            .iter()
            .find(|(_, session)| session.id == item.id)
            .map(|(key, _)| *key);
        if self.sessions.iter().any(|(key, session)| {
            Some(*key) != existing_key && session.leases.contains_key(lease_id)
        }) {
            return Err("场景预览标识已在使用。".into());
        }
        let lease = Lease {
            target,
            request_id,
            reported: Phase::Starting,
        };
        if let Some(key) = existing_key
            && let Some(session) = self.sessions.get_mut(&key)
        {
            if !session.leases.contains_key(lease_id)
                && session.leases.len() >= MAX_LEASES_PER_SESSION
            {
                return Err("当前场景已打开多个预览。".into());
            }
            session.leases.insert(lease_id.into(), lease);
            session.idle_since = None;
            session.update_target();
            return Ok(key);
        }
        while self.sessions.len() >= MAX_SESSIONS {
            let Some(evict_key) = self
                .sessions
                .iter()
                .filter_map(|(k, s)| s.idle_since.map(|since| (*k, since)))
                .min_by_key(|(_, since)| *since)
                .map(|(k, _)| k)
            else {
                break;
            };
            self.remove(evict_key);
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return Err("同时播放的场景已达到上限。".into());
        }
        self.next_key += 1;
        let key = self.next_key;
        let state = Arc::new((
            Mutex::new(State {
                target,
                phase: Phase::Starting,
                error: None,
                last_poll: Instant::now(),
                serial: 0,
                pixels: Vec::new(),
                saved_poster: None,
            }),
            Condvar::new(),
        ));
        let worker_state = state.clone();
        let id = item.id.clone();
        std::thread::Builder::new()
            .name("wallpull-live-scene".into())
            .spawn(move || {
                if let Err(error) = run_worker(&item, &worker_state, || changed(key)) {
                    set_phase(&worker_state, Phase::Failed, Some(error));
                    changed(key);
                }
            })
            .map_err(|error| format!("无法创建场景预览任务：{error}"))?;
        self.frames
            .0
            .lock()
            .map_err(|_| "无法登记场景预览画面。")?
            .insert(key, state.clone());
        self.sessions.insert(
            key,
            Session {
                id,
                leases: HashMap::from([(lease_id.into(), lease)]),
                state,
                idle_since: None,
            },
        );
        Ok(key)
    }

    pub(crate) fn resize(&mut self, payload: &Value) -> Result<(), String> {
        let id = read_lease(payload)?;
        let target = RenderTarget::from_payload(payload)?;
        if let Some(session) = self
            .sessions
            .values_mut()
            .find(|session| session.leases.contains_key(id))
        {
            if let Some(lease) = session.leases.get_mut(id) {
                lease.target.size = target.size;
            }
            session.update_target();
        }
        Ok(())
    }

    pub(crate) fn pointer(&mut self, payload: &Value) -> Result<(), String> {
        let id = read_lease(payload)?;
        if let Some(session) = self
            .sessions
            .values_mut()
            .find(|session| session.leases.contains_key(id))
        {
            if let Some(lease) = session.leases.get_mut(id) {
                lease.target.set_pointer(payload);
            }
            session.update_target();
        }
        Ok(())
    }

    pub(crate) fn close(&mut self, payload: &Value) -> Result<(), String> {
        let id = read_lease(payload)?;
        for session in self.sessions.values_mut() {
            if session.leases.remove(id).is_some() {
                session.update_target();
                if session.leases.is_empty() {
                    session.idle_since = Some(Instant::now());
                }
                break;
            }
        }
        self.reap();
        Ok(())
    }

    fn remove(&mut self, key: u64) {
        self.sessions.remove(&key);
        if let Ok(mut frames) = self.frames.0.lock() {
            frames.remove(&key);
        }
    }

    fn reap(&mut self) {
        let stale: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|(key, session)| {
                if session
                    .idle_since
                    .is_some_and(|since| since.elapsed() >= IDLE_KEEPALIVE)
                {
                    return Some(*key);
                }
                session.state.0.lock().ok().and_then(|state| {
                    (state.phase == Phase::Gone || state.last_poll.elapsed() > EXPIRE_AFTER)
                        .then_some(*key)
                })
            })
            .collect();
        for key in stale {
            self.remove(key);
        }
    }

    pub(crate) fn take_saved_poster(&mut self, key: u64) -> Option<(String, String)> {
        let session = self.sessions.get(&key)?;
        let mut state = session.state.0.lock().ok()?;
        let path = state.saved_poster.take()?;
        Some((session.id.clone(), path))
    }

    pub(crate) fn replies(&mut self, key: u64) -> Vec<SceneReply> {
        let Some(session) = self.sessions.get_mut(&key) else {
            return Vec::new();
        };
        let Ok(state) = session.state.0.lock() else {
            return Vec::new();
        };
        let status = match state.phase {
            Phase::Starting | Phase::Gone => return Vec::new(),
            Phase::Live => "live",
            Phase::Static => "static",
            Phase::Failed => "error",
        };
        session.leases.iter_mut().filter_map(|(id, lease)| {
            if lease.reported == state.phase {
                return None;
            }
            lease.reported = state.phase;
            Some(SceneReply {
                payload: json!({
                    "id": session.id, "lease": id, "status": status,
                    "frameUrl": (state.phase == Phase::Live).then(|| format!("{FRAME_URL}{key}")),
                    "message": state.error,
                }),
                request_id: lease.request_id.clone(),
            })
        }).collect()
    }
}

fn read_lease(payload: &Value) -> Result<&str, String> {
    payload["lease"]
        .as_str()
        .filter(|lease| {
            (1..=80).contains(&lease.len())
                && lease
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
        })
        .ok_or_else(|| "场景预览标识无效。".into())
}

impl FrameRouter {
    pub(crate) fn respond(
        &self,
        uri: &str,
        env: &ICoreWebView2Environment,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
    ) -> bool {
        let Some(relative) = uri.strip_prefix(FRAME_URL) else {
            return false;
        };
        let (key, query) = relative.split_once('?').unwrap_or((relative, ""));
        let after = query
            .strip_prefix("after=")
            .and_then(|value| value.parse::<u32>().ok());
        let slot = key
            .parse::<u64>()
            .ok()
            .and_then(|key| self.0.lock().ok()?.get(&key).cloned());
        let mut status = 410;
        let mut stream: Option<IStream> = None;
        if let Some(slot) = slot
            && let Ok(mut state) = slot.0.lock()
            && !matches!(state.phase, Phase::Gone | Phase::Failed)
        {
            state.last_poll = Instant::now();
            slot.1.notify_one();
            status = 204;
            if state.phase == Phase::Live && Some(state.serial) != after && !state.pixels.is_empty()
            {
                // SAFETY: SHCreateMemStream copies the borrowed bytes synchronously.
                stream = unsafe { SHCreateMemStream(Some(&state.pixels)) };
                status = if stream.is_some() { 200 } else { 503 };
            }
        }
        let reason = match status {
            200 => w!("OK"),
            204 => w!("No Content"),
            410 => w!("Gone"),
            _ => w!("Unavailable"),
        };
        // SAFETY: invoked from the owning WebView apartment; COM keeps the response stream alive.
        unsafe {
            if let Ok(response) = env.CreateWebResourceResponse(
                stream.as_ref(), status, reason,
                w!("Content-Type: application/octet-stream\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: https://app.wallpapervault\r\nX-Content-Type-Options: nosniff"),
            ) {
                let _ = args.SetResponse(Some(&response));
            }
        }
        true
    }
}

enum WorkerFrame {
    Drawn,
    Static,
}

fn run_worker(
    item: &WallpaperItem,
    state: &SessionState,
    changed: impl Fn(),
) -> Result<(), String> {
    let executable =
        std::env::current_exe().map_err(|error| format!("无法查找场景渲染器：{error}"))?;
    let directory = Path::new(&item.workshop_directory);
    let assets = try_find_install_directory(directory.to_str())
        .map(|dir| dir.join("assets"))
        .filter(|dir| dir.is_dir());
    let props_file = scene_properties_path(&item.workshop_id).filter(|p| p.is_file());
    let mut cmd = Command::new(executable);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .arg("--render-live-scene")
        .arg(directory)
        .args(assets);
    if let Some(pf) = props_file {
        cmd.arg("--props-file").arg(pf);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动场景渲染器：{error}"))?;
    assign_child_to_job(&child);
    let result = (|| {
        let mut request = child.stdin.take().ok_or("无法连接场景渲染器。")?;
        let stdout = child.stdout.take().ok_or("无法读取场景渲染器输出。")?;
        let (complete, frames) = mpsc::sync_channel(1);
        let frame_state = state.clone();
        std::thread::Builder::new()
            .name("wallpull-scene-frame".into())
            .spawn(move || {
                let mut stdout = io::BufReader::new(stdout);
                let mut staging = Vec::new();
                loop {
                    let outcome = read_frame(&mut stdout, &mut staging, &frame_state);
                    let keeps_running = matches!(&outcome, Ok(WorkerFrame::Drawn));
                    if complete.send(outcome).is_err() || !keeps_running {
                        break;
                    }
                }
            })
            .map_err(|error| format!("无法启动预览读取任务：{error}"))?;

        let mut next_frame = Instant::now();
        let mut rendered_poll = None;
        loop {
            let Some((target, poll)) = wait_for_target(state, next_frame, rendered_poll)? else {
                return Ok(());
            };
            rendered_poll = Some(poll);
            next_frame = Instant::now() + FRAME_INTERVAL;
            request
                .write_all(&target.encode())
                .map_err(|error| format!("无法读取实时场景：{error}"))?;
            let wait_until = Instant::now() + STARTUP_TIMEOUT;
            let outcome = loop {
                match frames.recv_timeout(Duration::from_millis(100)) {
                    Ok(frame) => break frame?,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err("场景渲染器已退出。".into());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if state.0.lock().map_err(|_| "无法读取场景状态。")?.phase == Phase::Gone
                        {
                            return Ok(());
                        }
                        if Instant::now() >= wait_until {
                            return Err("场景渲染等待超时。".into());
                        }
                    }
                }
            };
            match outcome {
                WorkerFrame::Static => {
                    set_phase(state, Phase::Static, None);
                    changed();
                    return Ok(());
                }
                WorkerFrame::Drawn => {
                    let became_live = {
                        let mut current = state.0.lock().map_err(|_| "无法读取场景状态。")?;
                        if current.phase == Phase::Starting {
                            current.phase = Phase::Live;
                            true
                        } else {
                            false
                        }
                    };
                    if became_live {
                        if let Some(poster) = save_scene_live_poster_if_needed(item, state)
                            && let Ok(mut guard) = state.0.lock()
                        {
                            guard.saved_poster = Some(poster);
                        }
                        changed();
                    }
                }
            }
        }
    })();
    // Close resources and wait before consulting stderr, including on startup and frame timeouts.
    let _ = child.kill();
    let _ = child.wait();
    result.map_err(|error| {
        let mut detail = String::new();
        if let Some(stderr) = child.stderr.take() {
            let _ = stderr.take(1024).read_to_string(&mut detail);
        }
        if detail.trim().is_empty() {
            error
        } else {
            detail.trim().to_owned()
        }
    })
}

fn read_frame(
    input: &mut impl Read,
    staging: &mut Vec<u8>,
    slot: &SessionState,
) -> Result<WorkerFrame, String> {
    let fail = |error| format!("场景渲染器未返回完整画面：{error}");
    let mut size = [0; 8];
    input.read_exact(&mut size).map_err(fail)?;
    let dimensions = (read_u32(&size, 0), read_u32(&size, 4));
    if dimensions == (0, 0) {
        return Ok(WorkerFrame::Static);
    }
    if !valid_dimensions(dimensions) {
        return Err("场景渲染器返回的尺寸无效。".into());
    }
    staging.resize(FRAME_HEADER + (dimensions.0 * dimensions.1 * 4) as usize, 0);
    staging[4..FRAME_HEADER].copy_from_slice(&size);
    input
        .read_exact(&mut staging[FRAME_HEADER..])
        .map_err(fail)?;
    let mut state = slot.0.lock().map_err(|_| "无法保存场景画面。")?;
    if state.phase != Phase::Gone && state.pixels.get(4..) != staging.get(4..) {
        state.serial = state.serial.wrapping_add(1).max(1);
        staging[..4].copy_from_slice(&state.serial.to_le_bytes());
        std::mem::swap(staging, &mut state.pixels);
    }
    Ok(WorkerFrame::Drawn)
}

fn wait_for_target(
    state: &SessionState,
    next_frame: Instant,
    rendered_poll: Option<Instant>,
) -> Result<Option<(RenderTarget, Instant)>, String> {
    let lock_error = || "无法读取场景状态。".to_owned();
    let mut current = state.0.lock().map_err(|_| lock_error())?;
    loop {
        let idle = current.last_poll.elapsed();
        if current.phase == Phase::Gone || idle >= EXPIRE_AFTER {
            current.phase = Phase::Gone;
            current.pixels = Vec::new();
            return Ok(None);
        }
        let until_frame = next_frame.saturating_duration_since(Instant::now());
        let wait = if rendered_poll.is_some_and(|poll| poll >= current.last_poll) {
            EXPIRE_AFTER.saturating_sub(idle)
        } else if until_frame.is_zero() {
            return Ok(Some((current.target, current.last_poll)));
        } else {
            until_frame
        };
        current = state
            .1
            .wait_timeout(current, wait)
            .map_err(|_| lock_error())?
            .0;
    }
}

fn set_phase(state: &SessionState, phase: Phase, error: Option<String>) {
    if let Ok(mut data) = state.0.lock()
        && data.phase != Phase::Gone
    {
        data.phase = phase;
        data.error = error;
        data.pixels = Vec::new();
        state.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_targets_keep_retina_resolution_within_pixel_budget() {
        assert_eq!(fit_pixels((3456, 1440)).unwrap(), (3456, 1440));
        assert_eq!(fit_pixels((7680, 4320)).unwrap(), (3840, 2160));
        assert_eq!(fit_pixels((4320, 7680)).unwrap(), (2160, 3840));
        assert!(fit_pixels((0, 1440)).is_err());
    }

    #[test]
    fn only_latest_complete_rgba_frame_is_visible() {
        let mut frame = [2_u32.to_le_bytes(), 1_u32.to_le_bytes()].concat();
        frame.extend_from_slice(&[0, 0, 255, 255, 255, 0, 0, 255]);
        let state = Arc::new((
            Mutex::new(State {
                target: RenderTarget {
                    size: (2, 1),
                    pointer: [0.0; 2],
                },
                phase: Phase::Live,
                error: None,
                last_poll: Instant::now(),
                serial: 9,
                pixels: Vec::new(),
                saved_poster: None,
            }),
            Condvar::new(),
        ));
        let mut staging = Vec::new();
        assert!(matches!(
            read_frame(&mut &frame[..], &mut staging, &state),
            Ok(WorkerFrame::Drawn)
        ));
        assert!(matches!(
            read_frame(&mut &frame[..], &mut staging, &state),
            Ok(WorkerFrame::Drawn)
        ));
        assert!(read_frame(&mut &frame[..frame.len() - 1], &mut staging, &state).is_err());
        let published = state.0.lock().unwrap();
        assert_eq!(read_u32(&published.pixels, 0), 10);
        assert_eq!(&published.pixels[4..], frame);
    }

    #[test]
    fn live_render_waits_for_new_consumer_demand() {
        let first_poll = Instant::now();
        let session = Arc::new((
            Mutex::new(State {
                target: RenderTarget {
                    size: (600, 400),
                    pointer: [0.0; 2],
                },
                phase: Phase::Live,
                error: None,
                last_poll: first_poll,
                serial: 1,
                pixels: Vec::new(),
                saved_poster: None,
            }),
            Condvar::new(),
        ));
        let worker = session.clone();
        let (send, receive) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            send.send(wait_for_target(&worker, first_poll, Some(first_poll)).unwrap())
                .unwrap();
        });
        assert!(matches!(
            receive.recv_timeout(Duration::from_millis(35)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let next_poll = Instant::now();
        session.0.lock().unwrap().last_poll = next_poll;
        session.1.notify_one();
        let (target, poll) = receive
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        assert_eq!(target.size, (600, 400));
        assert_eq!(poll, next_poll);
        thread.join().unwrap();
    }
}
