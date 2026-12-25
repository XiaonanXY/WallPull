use crate::media::sanitize_cache_key;
use crate::models::{WallpaperItem, clean_path_str};
use crate::process_runner::assign_child_to_job;
use crate::scene_preview::pool_proto;
use crate::settings::{atomic_write_file, cache_root};
use crate::we_bridge::try_find_install_directory;
use image::{DynamicImage, ExtendedColorType, codecs::jpeg::JpegEncoder, imageops::FilterType};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, IoSlice, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpListener, TcpStream};
use std::ops::Deref;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant, UNIX_EPOCH};
use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Environment, ICoreWebView2WebResourceRequestedEventArgs};
use windows::Win32::System::Com::IStream;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::w;

const FRAME_URL: &str = "https://live-scene.wallpapervault/";
const MAX_SESSIONS: usize = 16;
const WARM_IDLE_SESSIONS: usize = 4;
const MAX_LEASES_PER_SESSION: usize = 4;
const MAX_DIMENSION: u32 = 4096;
const MAX_PIXELS: u32 = 3840 * 2160;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(25);
const FRAME_INTERVAL: Duration = Duration::from_millis(15);
const CARD_FRAME_INTERVAL: Duration = Duration::from_millis(22);
const CARD_MAX_DIM_THRESHOLD: u32 = 1000;
const POOL_MAX_PKG_BYTES: u64 = 20 * 1024 * 1024;
const WE_ASSETS_CACHE_TTL: Duration = Duration::from_secs(30);
const EXPIRE_AFTER: Duration = Duration::from_secs(90);
const IDLE_KEEPALIVE: Duration = Duration::from_secs(10);
const FRAME_HEADER: usize = 12;
const MAX_CONCURRENT_POSTER_SAVES: usize = 2;
static POSTER_SAVES_ACTIVE: AtomicUsize = AtomicUsize::new(0);
pub(crate) const COMMAND_BYTES: usize = 16;
pub(crate) const OFFSCREEN_POINTER: [f32; 2] = [-10.0, -10.0];

type FramePool = Arc<Mutex<Vec<Vec<u8>>>>;

struct PooledFrame {
    buf: Vec<u8>,
    pool: Option<FramePool>,
}

impl PooledFrame {
    fn empty() -> Self { Self { buf: Vec::new(), pool: None } }
    fn with_pool(buf: Vec<u8>, pool: FramePool) -> Self { Self { buf, pool: Some(pool) } }
    fn take_inner(mut self) -> Vec<u8> { self.pool = None; std::mem::take(&mut self.buf) }
}

impl Deref for PooledFrame {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.buf }
}

impl Drop for PooledFrame {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take()
            && self.buf.capacity() >= 4096
            && let Ok(mut g) = pool.lock()
            && g.len() < 2
        {
            g.push(std::mem::take(&mut self.buf));
        }
    }
}

pub fn is_runnable_scene_project(item: &WallpaperItem) -> bool {
    if !item.original_type.eq_ignore_ascii_case("scene") || item.item_type == "video" || item.workshop_directory.trim().is_empty() {
        return false;
    }
    let dir = Path::new(&item.workshop_directory);
    dir.join("project.json").is_file() && (dir.join("scene.pkg").is_file() || dir.join("scene.json").is_file())
}

fn is_pool_eligible_scene(item: &WallpaperItem) -> bool {
    let pkg = Path::new(&item.workshop_directory).join("scene.pkg");
    fs::metadata(pkg).map_or(true, |m| m.len() <= POOL_MAX_PKG_BYTES)
}

pub fn scene_properties_path(workshop_id: &str) -> Option<PathBuf> {
    (!workshop_id.trim().is_empty()).then(|| cache_root().join("scene-properties").join(format!("{}.json", sanitize_cache_key(workshop_id))))
}

pub fn load_scene_properties(workshop_id: &str) -> Option<serde_json::Map<String, Value>> {
    match serde_json::from_slice::<Value>(&fs::read(scene_properties_path(workshop_id)?).ok()?).ok()? {
        Value::Object(map) if !map.is_empty() => Some(map),
        _ => None,
    }
}

pub fn save_scene_properties(workshop_id: &str, props: &Value) -> Result<PathBuf, String> {
    if !props.is_object() { return Err("壁纸属性格式无效。".into()); }
    let path = scene_properties_path(workshop_id).ok_or_else(|| "无法定位壁纸属性缓存路径。".to_string())?;
    let serialized = serde_json::to_vec_pretty(props).map_err(|e| format!("无法序列化壁纸属性：{e}"))?;
    atomic_write_file(&path, &serialized).map_err(|e| format!("无法保存壁纸属性：{e}"))?;
    Ok(path)
}

fn scene_live_poster_path_ver(workshop_id: &str, workshop_dir: &Path, version: u8) -> Option<PathBuf> {
    if workshop_id.trim().is_empty() { return None; }
    let manifest = [workshop_dir.join("scene.pkg"), workshop_dir.join("scene.json")].into_iter().find(|p| p.is_file())?;
    let meta = fs::metadata(&manifest).ok()?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let props_sig = scene_properties_path(workshop_id).and_then(|p| fs::metadata(p).ok()).map(|pm| {
        let pmtime = pm.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
        format!("-p{}-{pmtime}", pm.len())
    }).unwrap_or_default();
    Some(cache_root().join("scene-live-posters").join(format!("{}-{}-{mtime}{props_sig}-v{version}.jpg", sanitize_cache_key(workshop_id), meta.len())))
}

pub fn scene_live_poster_path(workshop_id: &str, workshop_dir: &Path) -> Option<PathBuf> {
    scene_live_poster_path_ver(workshop_id, workshop_dir, 4)
}

fn scene_live_card_poster_path(workshop_id: &str, workshop_dir: &Path) -> Option<PathBuf> {
    let base = scene_live_poster_path_ver(workshop_id, workshop_dir, 4)?;
    let stem = base.file_stem()?.to_str()?;
    Some(base.with_file_name(format!("{stem}-card.jpg")))
}

pub fn existing_scene_live_poster(workshop_id: &str, workshop_dir: &Path) -> Option<String> {
    // Prefer high-res v4, fall back to earlier complete v3/v2 renders (never override normal scenes with cropped Workshop squares).
    for ver in [4u8, 3u8, 2u8] {
        if let Some(path) = scene_live_poster_path_ver(workshop_id, workshop_dir, ver)
            && let Ok(meta) = fs::metadata(&path)
            && meta.is_file()
            && meta.len() >= 1024
        {
            return Some(clean_path_str(&path));
        }
    }
    None
}

/// Returns a gallery-sized (~640px, non-ringing Triangle filter) scene poster so cards avoid 9x downscale aliasing.
pub fn existing_scene_card_poster(workshop_id: &str, workshop_dir: &Path) -> Option<String> {
    if let Some(card) = scene_live_card_poster_path(workshop_id, workshop_dir)
        && fs::metadata(&card).is_ok_and(|m| m.is_file() && m.len() >= 512)
    {
        return Some(clean_path_str(&card));
    }
    for ver in [3u8, 2u8] {
        if let Some(path) = scene_live_poster_path_ver(workshop_id, workshop_dir, ver)
            && fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() >= 1024)
        {
            return Some(clean_path_str(&path));
        }
    }
    None
}

fn spawn_poster_save_if_needed(
    item: &WallpaperItem,
    state: &SessionState,
    overwrite: bool,
    notify: impl Fn() + Send + 'static,
) {
    let Some(dest) = scene_live_poster_path(&item.workshop_id, Path::new(&item.workshop_directory)) else { return };
    if POSTER_SAVES_ACTIVE.fetch_add(1, Ordering::AcqRel) >= MAX_CONCURRENT_POSTER_SAVES {
        POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    struct PosterSaveGuard;
    impl Drop for PosterSaveGuard {
        fn drop(&mut self) { POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel); }
    }
    let Some(frame) = state.0.lock().ok().map(|g| g.pixels.clone()) else {
        POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        return;
    };
    if frame.len() <= FRAME_HEADER {
        POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    let (w, h) = (read_u32(&frame, 4), read_u32(&frame, 8));
    let Some(need) = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).and_then(|n| n.checked_add(FRAME_HEADER)) else {
        POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        return;
    };
    if w < 240 || h < 135 || frame.len() < need {
        POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    if !overwrite && fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() >= 1024) {
        let cur_max = image::image_dimensions(&dest).map(|(ew, eh)| ew.max(eh)).unwrap_or(0);
        if w.max(h) < 720 || w.max(h) <= cur_max.saturating_add(64) {
            POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
            return;
        }
    }
    let state_clone = state.clone();
    if std::thread::Builder::new().name("wallpull-poster-save".into()).spawn(move || {
        let _guard = PosterSaveGuard;
        let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
        for px in frame[FRAME_HEADER..need].as_chunks::<4>().0 { rgb.extend_from_slice(&px[..3]); }
        let mut jpg = Vec::with_capacity(rgb.len() / 6);
        if JpegEncoder::new_with_quality(&mut jpg, 95).encode(&rgb, w, h, ExtendedColorType::Rgb8).is_ok()
            && atomic_write_file(&dest, &jpg).is_ok()
        {
            if let Some(stem) = dest.file_stem().and_then(|s| s.to_str())
                && let Some(raw_img) = image::RgbImage::from_raw(w, h, rgb)
            {
                let card_dest = dest.with_file_name(format!("{stem}-card.jpg"));
                let dyn_img = DynamicImage::ImageRgb8(raw_img);
                let scaled = if w.max(h) > 640 {
                    dyn_img.resize(640, 640, FilterType::Triangle)
                } else {
                    dyn_img
                };
                let (cw, ch) = (scaled.width(), scaled.height());
                if let Some(rgb8) = scaled.as_rgb8() {
                    let mut cjpg = Vec::with_capacity(rgb8.len() / 8);
                    if JpegEncoder::new_with_quality(&mut cjpg, 86).encode(rgb8.as_raw(), cw, ch, ExtendedColorType::Rgb8).is_ok() {
                        let _ = atomic_write_file(&card_dest, &cjpg);
                    }
                }
            }
            if let Ok(mut guard) = state_clone.0.lock() {
                guard.saved_poster = Some(clean_path_str(&dest));
                drop(guard);
                notify();
            }
        }
    }).is_err() {
        POSTER_SAVES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct RenderTarget { size: (u32, u32), pointer: [f32; 2] }

impl RenderTarget {
    fn from_payload(payload: &Value) -> Result<Self, String> {
        let dim = |k: &str| payload[k].as_u64().and_then(|n| u32::try_from(n).ok());
        let mut target = Self { size: fit_pixels(dim("width").zip(dim("height")).ok_or("场景预览尺寸无效。")?)?, pointer: OFFSCREEN_POINTER };
        target.set_pointer(payload);
        Ok(target)
    }
    fn set_pointer(&mut self, payload: &Value) {
        if let (Some(x), Some(y)) = (payload["x"].as_f64(), payload["y"].as_f64()) {
            self.pointer = if (-2.0..=2.0).contains(&x) && (-2.0..=2.0).contains(&y) {
                [x.clamp(-1.0, 1.0) as f32, y.clamp(-1.0, 1.0) as f32]
            } else { OFFSCREEN_POINTER };
        }
    }
    fn encode(self) -> [u8; COMMAND_BYTES] {
        let mut bytes = [0; COMMAND_BYTES];
        for (part, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip([self.size.0, self.size.1, self.pointer[0].to_bits(), self.pointer[1].to_bits()]) {
            part.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }
    pub(crate) fn decode(bytes: [u8; COMMAND_BYTES]) -> Result<((u32, u32), [f32; 2]), String> {
        let size = (read_u32(&bytes, 0), read_u32(&bytes, 4));
        if !valid_dimensions(size) { return Err("场景预览尺寸超出支持范围。".into()); }
        let pointer = [f32::from_bits(read_u32(&bytes, 8)), f32::from_bits(read_u32(&bytes, 12))];
        if pointer.iter().any(|c| !(-10.0..=10.0).contains(c)) { return Err("场景预览指针位置无效。".into()); }
        Ok((size, pointer))
    }
}

fn fit_pixels((w, h): (u32, u32)) -> Result<(u32, u32), String> {
    if w == 0 || h == 0 { return Err("场景预览尺寸无效。".into()); }
    let scale = (f64::from(MAX_DIMENSION) / f64::from(w.max(h))).min((f64::from(MAX_PIXELS) / (f64::from(w) * f64::from(h))).sqrt()).min(1.0);
    Ok(((f64::from(w) * scale).floor().max(1.0) as u32, (f64::from(h) * scale).floor().max(1.0) as u32))
}

fn valid_dimensions((w, h): (u32, u32)) -> bool { (1..=MAX_DIMENSION).contains(&w) && (1..=MAX_DIMENSION).contains(&h) && w.saturating_mul(h) <= MAX_PIXELS }

#[inline]
fn read_u32(b: &[u8], i: usize) -> u32 { u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) }

#[derive(Default)]
struct PoolSignal {
    dirty: Mutex<bool>,
    cvar: Condvar,
}

impl PoolSignal {
    fn notify(&self) {
        if let Ok(mut d) = self.dirty.lock() { *d = true; }
        self.cvar.notify_one();
    }

    fn wait_timeout(&self, timeout: Duration) {
        if let Ok(mut d) = self.dirty.lock() {
            if *d { *d = false; return; }
            if let Ok((mut guard, _)) = self.cvar.wait_timeout(d, timeout) {
                *guard = false;
            }
        }
    }
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(u_period: u32) -> u32;
    fn timeEndPeriod(u_period: u32) -> u32;
}

struct HighResTimerGuard;

impl HighResTimerGuard {
    fn acquire() -> Self {
        unsafe { timeBeginPeriod(1); }
        Self
    }
}

impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(1); }
    }
}

#[derive(Default)]
struct FrameBroadcast {
    seq: Mutex<u64>,
    cvar: Condvar,
}

impl FrameBroadcast {
    fn notify_all(&self) {
        if let Ok(mut s) = self.seq.lock() {
            *s = s.wrapping_add(1);
            self.cvar.notify_all();
        }
    }
    fn snapshot(&self) -> u64 { self.seq.lock().map_or(0, |s| *s) }
    fn wait_changed_timeout(&self, seen: u64, timeout: Duration) {
        if let Ok(guard) = self.seq.lock() && *guard == seen {
            let _ = self.cvar.wait_timeout(guard, timeout);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Starting, Live, Static, Failed, Gone }

struct State {
    target: RenderTarget, phase: Phase, error: Option<String>, last_poll: Instant,
    serial: u32, pixels: Arc<PooledFrame>, pool: FramePool, saved_poster: Option<String>,
    pool_wake: Option<Arc<PoolSignal>>,
    frame_ready: Option<Arc<FrameBroadcast>>,
}
type SessionState = Arc<(Mutex<State>, Condvar)>;
struct Lease { target: RenderTarget, request_id: Option<String>, reported: Phase }
struct Session { id: String, max_edge: u32, leases: HashMap<String, Lease>, active_pointer_lease: Option<String>, state: SessionState, idle_since: Option<Instant> }

impl Session {
    fn update_target(&self) {
        let Some(largest) = self.leases.values().max_by_key(|l| l.target.size.0.saturating_mul(l.target.size.1)) else { return };
        let pointer = self.active_pointer_lease.as_deref().and_then(|id| self.leases.get(id)).map_or(largest.target.pointer, |l| l.target.pointer);
        let wake = if let Ok(mut s) = self.state.0.lock() {
            let next_target = RenderTarget { size: largest.target.size, pointer };
            if s.target.size != next_target.size || s.target.pointer != next_target.pointer {
                s.last_poll = Instant::now();
            }
            s.target = next_target;
            self.state.1.notify_one();
            s.pool_wake.clone()
        } else {
            None
        };
        if let Some(w) = wake { w.notify(); }
    }
}
impl Drop for Session { fn drop(&mut self) { set_phase(&self.state, Phase::Gone, None); } }

pub(crate) struct SceneReply { pub(crate) payload: Value, pub(crate) request_id: Option<String> }

#[derive(Clone, Default)]
pub(crate) struct FrameRouter(Arc<Mutex<HashMap<u64, SessionState>>>, Arc<FrameBroadcast>);

struct LoopbackFrameServer {
    port: u16,
    token: String,
    stop: Arc<AtomicBool>,
}

impl LoopbackFrameServer {
    fn start(frames: FrameRouter) -> Option<Self> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).ok()?;
        let port = listener.local_addr().ok()?.port();
        let token = hex::encode(&crate::settings::next_entropy_bytes()[..16]);
        let stop = Arc::new(AtomicBool::new(false));
        let active_conns = Arc::new(AtomicUsize::new(0));
        let (stop_bg, tok_bg) = (stop.clone(), token.clone());
        std::thread::Builder::new().name("wallpull-live-http".into()).spawn(move || {
            for conn in listener.incoming() {
                if stop_bg.load(Ordering::Acquire) { break; }
                let Ok(stream) = conn else { continue };
                if active_conns.fetch_add(1, Ordering::AcqRel) >= 48 {
                    active_conns.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                struct ConnCountGuard(Arc<AtomicUsize>);
                impl Drop for ConnCountGuard {
                    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
                }
                let guard = ConnCountGuard(active_conns.clone());
                let (fr, tk, st) = (frames.clone(), tok_bg.clone(), stop_bg.clone());
                let _ = std::thread::Builder::new().name("wallpull-live-conn".into()).spawn(move || {
                    let _guard = guard;
                    serve_loopback_conn(stream, &fr, &tk, &st);
                });
            }
        }).ok()?;
        Some(Self { port, token, stop })
    }

    fn frame_url(&self, key: u64) -> String {
        format!("http://127.0.0.1:{}/ls/{}/{key}", self.port, self.token)
    }
}

impl Drop for LoopbackFrameServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect_timeout(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_millis(50));
    }
}

fn serve_loopback_conn(mut stream: TcpStream, frames: &FrameRouter, token: &str, stop: &AtomicBool) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let prefix = format!("/ls/{token}/");
    const CORS_HDR: &str = "Access-Control-Allow-Origin: https://app.wallpapervault\r\nAccess-Control-Allow-Private-Network: true\r\n";

    while !stop.load(Ordering::Acquire) {
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break pos + 4; }
            if buf.len() >= 8192 { return; }
            match stream.read(&mut tmp) {
                Ok(0) => return,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => return,
            }
        };
        let (is_options, get_rest, bad_origin, close, ws_key) = {
            let req_text = String::from_utf8_lossy(&buf[..header_end]);
            let mut lines = req_text.lines();
            let Some(first) = lines.next() else { return };
            let mut parts = first.split_whitespace();
            let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let (mut bad_origin, mut close, mut upgrade_ws) = (false, false, false);
            let mut ws_key = None;
            for l in lines {
                if let Some((k, v)) = l.split_once(':') {
                    let (k, v) = (k.trim(), v.trim());
                    if k.eq_ignore_ascii_case("connection") && v.to_ascii_lowercase().contains("close") { close = true; }
                    else if k.eq_ignore_ascii_case("origin") && !v.eq_ignore_ascii_case("https://app.wallpapervault") { bad_origin = true; }
                    else if k.eq_ignore_ascii_case("upgrade") && v.eq_ignore_ascii_case("websocket") { upgrade_ws = true; }
                    else if k.eq_ignore_ascii_case("sec-websocket-key") && !v.is_empty() && v.len() <= 128 { ws_key = Some(v.to_owned()); }
                }
            }
            (
                method == "OPTIONS",
                (method == "GET").then(|| target.strip_prefix(&prefix).map(str::to_owned)).flatten(),
                bad_origin,
                close,
                if upgrade_ws { ws_key } else { None },
            )
        };
        buf.drain(..header_end);
        let conn_hdr = if close { "Connection: close\r\n" } else { "Connection: keep-alive\r\n" };

        let mut hdr_buf = [0u8; 384];
        let write_hdr = |buf: &mut [u8; 384], args: std::fmt::Arguments<'_>| -> usize {
            let mut cur = io::Cursor::new(&mut buf[..]);
            let _ = io::Write::write_fmt(&mut cur, args);
            cur.position() as usize
        };

        if !bad_origin && get_rest.as_deref() == Some("ws") && let Some(ref key_hdr) = ws_key {
            let accept = ws_accept_key(key_hdr);
            let n = write_hdr(&mut hdr_buf, format_args!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ));
            if stream.write_all(&hdr_buf[..n]).is_ok() {
                serve_ws_stream(stream, buf, frames, stop);
            }
            return;
        }

        let write_res = if bad_origin {
            let n = write_hdr(&mut hdr_buf, format_args!("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n{CORS_HDR}{conn_hdr}\r\n"));
            stream.write_all(&hdr_buf[..n])
        } else if is_options {
            let n = write_hdr(&mut hdr_buf, format_args!(
                "HTTP/1.1 204 No Content\r\n{CORS_HDR}Access-Control-Allow-Methods: GET, OPTIONS\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Max-Age: 86400\r\n{conn_hdr}\r\n"
            ));
            stream.write_all(&hdr_buf[..n])
        } else if let Some(rest) = get_rest {
            let (key, query) = rest.split_once('?').unwrap_or((&rest, ""));
            let (status, frame) = frames.fetch_frame(key, query);
            match (status, frame) {
                (200, Some(px)) => {
                    let n = write_hdr(&mut hdr_buf, format_args!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{CORS_HDR}{conn_hdr}\r\n",
                        px.len()
                    ));
                    write_all_pair(&mut stream, &hdr_buf[..n], &px)
                }
                (204, _) => {
                    let n = write_hdr(&mut hdr_buf, format_args!("HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\n{CORS_HDR}{conn_hdr}\r\n"));
                    stream.write_all(&hdr_buf[..n])
                }
                _ => {
                    let n = write_hdr(&mut hdr_buf, format_args!("HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nCache-Control: no-store\r\n{CORS_HDR}{conn_hdr}\r\n"));
                    stream.write_all(&hdr_buf[..n])
                }
            }
        } else {
            let n = write_hdr(&mut hdr_buf, format_args!("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n{CORS_HDR}{conn_hdr}\r\n"));
            stream.write_all(&hdr_buf[..n])
        };
        if write_res.is_err() || close { return; }
    }
}

fn write_all_pair(stream: &mut TcpStream, mut a: &[u8], mut b: &[u8]) -> io::Result<()> {
    while !a.is_empty() || !b.is_empty() {
        let bufs = [IoSlice::new(a), IoSlice::new(b)];
        let n = stream.write_vectored(&bufs)?;
        if n == 0 { return Err(io::Error::new(io::ErrorKind::WriteZero, "socket write returned 0")); }
        if n < a.len() { a = &a[n..]; } else { b = &b[n - a.len()..]; a = &[]; }
    }
    Ok(())
}

const WS_CMD_SUB: u8 = 1;
const WS_CMD_UNSUB: u8 = 2;
const WS_CMD_ACK: u8 = 3;
const WS_MSG_FRAME: u8 = 1;
const WS_MSG_EXPIRED: u8 = 2;

fn sha1_digest(input: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(input.len() + 72);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while (msg.len() % 64) != 56 { msg.push(0); }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d; d = c; c = b.rotate_left(30); b = a; a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() { out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes()); }
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3F) as usize] as char } else { '=' });
    }
    out
}

fn ws_accept_key(client_key: &str) -> String {
    let mut src = Vec::with_capacity(client_key.len() + 36);
    src.extend_from_slice(client_key.trim().as_bytes());
    src.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64_encode(&sha1_digest(&src))
}

fn write_ws_frame_pair(stream: &mut TcpStream, opcode: u8, prefix: &[u8], payload: &[u8]) -> io::Result<()> {
    let total = prefix.len() + payload.len();
    let mut hdr = [0u8; 32];
    hdr[0] = 0x80 | (opcode & 0x0F);
    let mut off = 2usize;
    if total < 126 {
        hdr[1] = total as u8;
    } else if total <= u16::MAX as usize {
        hdr[1] = 126;
        hdr[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        off = 4;
    } else {
        hdr[1] = 127;
        hdr[2..10].copy_from_slice(&(total as u64).to_be_bytes());
        off = 10;
    }
    hdr[off..off + prefix.len()].copy_from_slice(prefix);
    write_all_pair(stream, &hdr[..off + prefix.len()], payload)
}

fn read_ws_client_frame(reader: &mut impl Read, carry: &mut Vec<u8>) -> io::Result<(u8, Vec<u8>)> {
    let mut read_exact_carry = |dst: &mut [u8]| -> io::Result<()> {
        let mut filled = 0;
        if !carry.is_empty() {
            let take = carry.len().min(dst.len());
            dst[..take].copy_from_slice(&carry[..take]);
            carry.drain(..take);
            filled = take;
        }
        if filled < dst.len() { reader.read_exact(&mut dst[filled..])?; }
        Ok(())
    };
    let mut head = [0u8; 2];
    read_exact_carry(&mut head)?;
    let opcode = head[0] & 0x0F;
    let masked = (head[1] & 0x80) != 0;
    let len = match head[1] & 0x7F {
        n @ 0..=125 => n as usize,
        126 => { let mut b = [0u8; 2]; read_exact_carry(&mut b)?; u16::from_be_bytes(b) as usize }
        _ => {
            let mut b = [0u8; 8];
            read_exact_carry(&mut b)?;
            usize::try_from(u64::from_be_bytes(b)).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "ws len"))?
        }
    };
    if len > 4096 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "ws control frame too large"));
    }
    let mut mask = [0u8; 4];
    if masked { read_exact_carry(&mut mask)?; }
    let mut payload = vec![0u8; len];
    if len > 0 { read_exact_carry(&mut payload)?; }
    if masked {
        for (i, b) in payload.iter_mut().enumerate() { *b ^= mask[i & 3]; }
    }
    Ok((opcode, payload))
}

#[derive(Clone, Copy)]
struct WsSub { after_serial: u32, ready: bool }

fn serve_ws_stream(mut write_stream: TcpStream, mut carry: Vec<u8>, frames: &FrameRouter, stop: &AtomicBool) {
    let Ok(mut read_stream) = write_stream.try_clone() else { return };
    let _ = read_stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = write_stream.set_write_timeout(Some(Duration::from_secs(5)));

    let subs: Arc<Mutex<HashMap<u64, WsSub>>> = Arc::new(Mutex::new(HashMap::new()));
    let pongs: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let closed = Arc::new(AtomicBool::new(false));

    let (rx_subs, rx_pongs, rx_closed, rx_frames) = (subs.clone(), pongs.clone(), closed.clone(), frames.clone());
    let rx_handle = std::thread::Builder::new().name("wallpull-live-ws-rx".into()).spawn(move || {
        while !rx_closed.load(Ordering::Acquire) {
            match read_ws_client_frame(&mut read_stream, &mut carry) {
                Ok((0x8, _)) => break,
                Ok((0x9, payload)) => {
                    if let Ok(mut p) = rx_pongs.lock() { p.push(payload); }
                    rx_frames.1.notify_all();
                }
                Ok((0xA, _)) => {}
                Ok((0x2, payload)) => {
                    if payload.len() >= 9 {
                        let op = payload[0];
                        let key = u64::from_le_bytes(payload[1..9].try_into().unwrap_or([0; 8]));
                        match op {
                            WS_CMD_SUB if payload.len() >= 13 => {
                                let after = u32::from_le_bytes(payload[9..13].try_into().unwrap_or([0; 4]));
                                if let Ok(mut g) = rx_subs.lock() {
                                    g.insert(key, WsSub { after_serial: after, ready: true });
                                }
                                rx_frames.touch_key(key);
                                rx_frames.1.notify_all();
                            }
                            WS_CMD_UNSUB => {
                                if let Ok(mut g) = rx_subs.lock() { g.remove(&key); }
                            }
                            WS_CMD_ACK if payload.len() >= 13 => {
                                let serial = u32::from_le_bytes(payload[9..13].try_into().unwrap_or([0; 4]));
                                if let Ok(mut g) = rx_subs.lock() && let Some(sub) = g.get_mut(&key) {
                                    sub.after_serial = serial;
                                    sub.ready = true;
                                }
                                rx_frames.touch_key(key);
                                rx_frames.1.notify_all();
                            }
                            _ => {}
                        }
                    }
                }
                Ok(_) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
                Err(_) => break,
            }
        }
        rx_closed.store(true, Ordering::Release);
        rx_frames.1.notify_all();
    });

    let mut ready_keys: Vec<(u64, u32)> = Vec::new();
    while !stop.load(Ordering::Acquire) && !closed.load(Ordering::Acquire) {
        let seen = frames.1.snapshot();
        if let Ok(mut p) = pongs.lock() {
            for body in p.drain(..) {
                if write_ws_frame_pair(&mut write_stream, 0xA, &[], &body).is_err() {
                    closed.store(true, Ordering::Release);
                    break;
                }
            }
        }
        if closed.load(Ordering::Acquire) { break; }
        ready_keys.clear();
        if let Ok(g) = subs.lock() {
            for (&k, sub) in g.iter() {
                if sub.ready { ready_keys.push((k, sub.after_serial)); }
            }
        }
        for &(key, after) in &ready_keys {
            let (status, frame) = frames.fetch_frame_key(key, Some(after));
            match (status, frame) {
                (200, Some(px)) if px.len() >= FRAME_HEADER => {
                    let serial = read_u32(&px, 0);
                    let mut prefix = [0u8; 9];
                    prefix[0] = WS_MSG_FRAME;
                    prefix[1..9].copy_from_slice(&key.to_le_bytes());
                    if write_ws_frame_pair(&mut write_stream, 0x2, &prefix, &px).is_err() {
                        closed.store(true, Ordering::Release);
                        break;
                    }
                    if let Ok(mut g) = subs.lock() && let Some(sub) = g.get_mut(&key) {
                        sub.after_serial = serial;
                        sub.ready = false;
                    }
                }
                (410, _) => {
                    let mut prefix = [0u8; 9];
                    prefix[0] = WS_MSG_EXPIRED;
                    prefix[1..9].copy_from_slice(&key.to_le_bytes());
                    let _ = write_ws_frame_pair(&mut write_stream, 0x2, &prefix, &[]);
                    if let Ok(mut g) = subs.lock() { g.remove(&key); }
                }
                _ => {}
            }
        }
        if closed.load(Ordering::Acquire) { break; }
        frames.1.wait_changed_timeout(seen, Duration::from_millis(80));
    }

    closed.store(true, Ordering::Release);
    let _ = write_stream.shutdown(Shutdown::Both);
    if let Ok(h) = rx_handle { let _ = h.join(); }
}

#[derive(Default)]
pub(crate) struct LiveScenes {
    pub(crate) frames: FrameRouter,
    next_key: u64,
    sessions: HashMap<u64, Session>,
    http_server: Option<LoopbackFrameServer>,
    card_pool: Option<SharedCardPool>,
    card_pool_idle_since: Option<Instant>,
    poisoned_pool_ids: Arc<Mutex<HashSet<String>>>,
    we_assets_cache: Option<(Instant, String)>,
    timer_guard: Option<HighResTimerGuard>,
}

enum PoolCmd {
    Open { slot_id: u64, max_edge: u32, dir: String, assets: String, props: String },
    Render { slot_id: u64, cmd: [u8; COMMAND_BYTES] },
    Close { slot_id: u64 },
    Shutdown,
}

type PoolNotify = Arc<dyn Fn() + Send + Sync>;

struct PoolSlotEntry {
    item: WallpaperItem,
    state: SessionState,
    changed: PoolNotify,
    had_initial_poster: bool,
    drawn_count: u32,
    next_frame: Instant,
    rendered_poll: Option<Instant>,
    in_flight_poll: Option<Instant>,
    in_flight: bool,
    opened: bool,
    closing: bool,
}

struct PoolTable {
    entries: HashMap<u64, PoolSlotEntry>,
    dead: bool,
}

struct SharedCardPool {
    cmd_tx: mpsc::Sender<PoolCmd>,
    table: Arc<Mutex<PoolTable>>,
    signal: Arc<PoolSignal>,
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<std::process::Child>>>,
}

impl SharedCardPool {
    fn spawn(poisoned: Arc<Mutex<HashSet<String>>>) -> Result<Self, String> {
        let executable = std::env::current_exe().map_err(|e| format!("无法查找共享场景渲染器：{e}"))?;
        let mut cmd = Command::new(executable);
        cmd.creation_flags(CREATE_NO_WINDOW).arg("--render-live-scene-pool");
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|e| format!("无法启动共享场景渲染器：{e}"))?;
        assign_child_to_job(&child);

        let mut stdin = child.stdin.take().ok_or("无法连接共享场景渲染器输入。")?;
        let stdout = child.stdout.take().ok_or("无法读取共享场景渲染器输出。")?;
        let stderr = child.stderr.take();
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        if let Some(mut se) = stderr {
            let buf_c = stderr_buf.clone();
            let _ = std::thread::Builder::new().name("wallpull-pool-stderr".into()).spawn(move || {
                let (mut chunk, mut cap) = ([0u8; 1024], Vec::new());
                while let Ok(n) = se.read(&mut chunk) {
                    if n == 0 { break; }
                    let room = 2048usize.saturating_sub(cap.len());
                    if room > 0 { cap.extend_from_slice(&chunk[..n.min(room)]); }
                }
                if let Ok(mut g) = buf_c.lock() { *g = String::from_utf8_lossy(&cap).trim().to_owned(); }
            });
        }

        let (cmd_tx, cmd_rx) = mpsc::channel::<PoolCmd>();
        let table = Arc::new(Mutex::new(PoolTable { entries: HashMap::new(), dead: false }));
        let signal = Arc::new(PoolSignal::default());
        let stop = Arc::new(AtomicBool::new(false));
        let child_slot = Arc::new(Mutex::new(Some(child)));

        let (tx_table, tx_sig) = (table.clone(), signal.clone());
        std::thread::Builder::new().name("wallpull-pool-tx".into()).spawn(move || {
            use pool_proto::*;
            let mut w = io::BufWriter::with_capacity(64 * 1024, &mut stdin);
            while let Ok(msg) = cmd_rx.recv() {
                let write_res: io::Result<()> = match msg {
                    PoolCmd::Open { slot_id, max_edge, dir, assets, props } => {
                        w.write_all(&[OP_OPEN])
                            .and_then(|()| w.write_all(&slot_id.to_le_bytes()))
                            .and_then(|()| w.write_all(&max_edge.to_le_bytes()))
                            .and_then(|()| write_str(&mut w, &dir))
                            .and_then(|()| write_str(&mut w, &assets))
                            .and_then(|()| write_str(&mut w, &props))
                            .and_then(|()| w.flush())
                    }
                    PoolCmd::Render { slot_id, cmd } => {
                        w.write_all(&[OP_RENDER])
                            .and_then(|()| w.write_all(&slot_id.to_le_bytes()))
                            .and_then(|()| w.write_all(&cmd))
                            .and_then(|()| w.flush())
                    }
                    PoolCmd::Close { slot_id } => {
                        w.write_all(&[OP_CLOSE])
                            .and_then(|()| w.write_all(&slot_id.to_le_bytes()))
                            .and_then(|()| w.flush())
                    }
                    PoolCmd::Shutdown => {
                        let _ = w.write_all(&[OP_SHUTDOWN]).and_then(|()| w.flush());
                        break;
                    }
                };
                if write_res.is_err() {
                    if let Ok(mut t) = tx_table.lock() { t.dead = true; }
                    tx_sig.notify();
                    break;
                }
            }
        }).map_err(|e| format!("无法启动共享场景发送线程：{e}"))?;

        let (rx_table, rx_sig, rx_stop, rx_poison, rx_stderr) = (
            table.clone(), signal.clone(), stop.clone(), poisoned, stderr_buf,
        );
        std::thread::Builder::new().name("wallpull-pool-rx".into()).spawn(move || {
            use pool_proto::*;
            let mut r = io::BufReader::with_capacity(256 * 1024, stdout);
            let mut staging = Vec::new();
            let mut op = [0u8; 1];
            loop {
                if r.read_exact(&mut op).is_err() { break; }
                match op[0] {
                    RES_OPENED => {
                        let Ok(slot_id) = read_u64(&mut r) else { break };
                        let mut st_b = [0u8; 1];
                        if r.read_exact(&mut st_b).is_err() { break; }
                        let Ok(msg) = read_str(&mut r, 16 * 1024) else { break };
                        let mut cb_to_fire: Option<PoolNotify> = None;
                        if let Ok(mut t) = rx_table.lock() {
                            match st_b[0] {
                                OPEN_LIVE => {
                                    if let Some(e) = t.entries.get_mut(&slot_id) {
                                        e.opened = true;
                                        e.next_frame = Instant::now();
                                    }
                                }
                                OPEN_STATIC => {
                                    if let Some(e) = t.entries.remove(&slot_id) {
                                        set_phase(&e.state, Phase::Static, None);
                                        cb_to_fire = Some(e.changed);
                                    }
                                }
                                _ => {
                                    if let Some(e) = t.entries.remove(&slot_id) {
                                        set_phase(&e.state, Phase::Failed, Some(if msg.is_empty() { "场景渲染初始化失败。".into() } else { msg }));
                                        cb_to_fire = Some(e.changed);
                                    }
                                }
                            }
                        }
                        if let Some(cb) = cb_to_fire { cb(); }
                        rx_sig.notify();
                    }
                    RES_FRAME => {
                        let Ok(slot_id) = read_u64(&mut r) else { break };
                        let mut dims_raw = [0u8; 8];
                        if r.read_exact(&mut dims_raw).is_err() { break; }
                        let dims = (crate::live_scene::read_u32(&dims_raw, 0), crate::live_scene::read_u32(&dims_raw, 4));
                        if !valid_dimensions(dims) { break; }
                        let byte_len = dims.0 as usize * dims.1 as usize * 4;
                        let target_state = rx_table.lock().ok().and_then(|t| t.entries.get(&slot_id).map(|e| e.state.clone()));
                        if let Some(slot_state) = target_state {
                            let Ok(published) = publish_frame_body(&mut r, dims_raw, dims, &mut staging, &slot_state) else { break };
                            let mut fire_live: Option<(PoolNotify, Option<(WallpaperItem, SessionState)>)> = None;
                            let mut save_later: Option<(WallpaperItem, SessionState, PoolNotify)> = None;
                            if let Ok(mut t) = rx_table.lock() && let Some(e) = t.entries.get_mut(&slot_id) {
                                e.in_flight = false;
                                let poll_token = e.in_flight_poll.take();
                                if published { e.rendered_poll = poll_token; }
                                e.drawn_count = e.drawn_count.saturating_add(1);
                                let became_live = slot_state.0.lock().ok().is_some_and(|mut cur| {
                                    if cur.phase == Phase::Starting { cur.phase = Phase::Live; true } else { false }
                                });
                                if became_live {
                                    let poster = (!e.had_initial_poster).then(|| (e.item.clone(), slot_state.clone()));
                                    fire_live = Some((e.changed.clone(), poster));
                                } else if !e.had_initial_poster && e.drawn_count == 18 {
                                    save_later = Some((e.item.clone(), slot_state.clone(), e.changed.clone()));
                                }
                            }
                            if let Some((cb, poster)) = fire_live {
                                cb();
                                if let Some((item, st)) = poster {
                                    let cb2 = cb.clone();
                                    spawn_poster_save_if_needed(&item, &st, false, move || cb2());
                                }
                            } else if let Some((item, st, cb)) = save_later {
                                spawn_poster_save_if_needed(&item, &st, true, move || cb());
                            }
                        } else {
                            if staging.len() < byte_len { staging.resize(byte_len, 0); }
                            if r.read_exact(&mut staging[..byte_len]).is_err() { break; }
                        }
                        rx_sig.notify();
                    }
                    RES_UNCHANGED => {
                        let Ok(slot_id) = read_u64(&mut r) else { break };
                        if let Ok(mut t) = rx_table.lock() && let Some(e) = t.entries.get_mut(&slot_id) {
                            e.in_flight = false;
                            e.in_flight_poll = None;
                        }
                        rx_sig.notify();
                    }
                    RES_CLOSED => {
                        let Ok(slot_id) = read_u64(&mut r) else { break };
                        if let Ok(mut t) = rx_table.lock() { t.entries.remove(&slot_id); }
                        rx_sig.notify();
                    }
                    _ => break,
                }
            }

            let was_stopping = rx_stop.load(Ordering::Acquire);
            let detail = rx_stderr.lock().map(|g| g.clone()).unwrap_or_default();
            let err_msg = if detail.is_empty() { "共享场景渲染器已退出。".to_string() } else { detail };
            let mut failed_cbs: Vec<PoolNotify> = Vec::new();
            if let Ok(mut t) = rx_table.lock() {
                t.dead = true;
                for (_, e) in t.entries.drain() {
                    if !was_stopping && !e.closing {
                        let is_starting = e.state.0.lock().ok().is_some_and(|s| s.phase == Phase::Starting);
                        if is_starting && let Ok(mut p) = rx_poison.lock() { p.insert(e.item.id.clone()); }
                        set_phase(&e.state, Phase::Failed, Some(err_msg.clone()));
                        failed_cbs.push(e.changed);
                    }
                }
            }
            for cb in failed_cbs { cb(); }
            rx_sig.notify();
        }).map_err(|e| format!("无法启动共享场景读取线程：{e}"))?;

        let (sc_table, sc_sig, sc_stop, sc_tx) = (table.clone(), signal.clone(), stop.clone(), cmd_tx.clone());
        std::thread::Builder::new().name("wallpull-pool-sched".into()).spawn(move || {
            let mut due_cmds: Vec<(u64, [u8; COMMAND_BYTES])> = Vec::new();
            loop {
                if sc_stop.load(Ordering::Acquire) { break; }
                let mut next_wait = Duration::from_millis(60);
                due_cmds.clear();
                let now = Instant::now();
                let dead = {
                    let Ok(mut t) = sc_table.lock() else { break };
                    if t.dead { true } else {
                        let active_count = t.entries.values()
                            .filter(|e| e.opened && !e.closing)
                            .count();
                        let card_step = if active_count <= 8 {
                            CARD_FRAME_INTERVAL
                        } else {
                            Duration::from_millis(33)
                        };
                        for (&slot_id, e) in t.entries.iter_mut() {
                            if !e.opened || e.closing || e.in_flight { continue; }
                            let snap = e.state.0.lock().ok().map(|s| (s.phase, s.last_poll, s.target));
                            let Some((phase, last_poll, target)) = snap else { continue };
                            if matches!(phase, Phase::Gone | Phase::Failed | Phase::Static) { continue; }
                            if last_poll.elapsed() >= EXPIRE_AFTER { continue; }
                            if phase != Phase::Starting && e.rendered_poll.is_some_and(|rp| last_poll <= rp) { continue; }
                            if now < e.next_frame {
                                next_wait = next_wait.min(e.next_frame.saturating_duration_since(now));
                                continue;
                            }
                            e.in_flight = true;
                            e.in_flight_poll = Some(last_poll);
                            e.next_frame = if e.drawn_count == 0 {
                                now + card_step + Duration::from_millis((slot_id % 4) * 8)
                            } else if now > e.next_frame + card_step {
                                now + card_step
                            } else {
                                (e.next_frame + card_step).max(now + Duration::from_millis(4))
                            };
                            next_wait = next_wait.min(e.next_frame.saturating_duration_since(now));
                            due_cmds.push((slot_id, target.encode()));
                        }
                        false
                    }
                };
                if dead { break; }
                for (slot_id, cmd) in due_cmds.drain(..) {
                    if sc_tx.send(PoolCmd::Render { slot_id, cmd }).is_err() { return; }
                }
                sc_sig.wait_timeout(next_wait);
            }
        }).map_err(|e| format!("无法启动共享场景调度线程：{e}"))?;

        Ok(Self { cmd_tx, table, signal, stop, child: child_slot })
    }

    fn is_dead(&self) -> bool { self.table.lock().map_or(true, |t| t.dead) }

    fn open_slot(
        &self, slot_id: u64, item: WallpaperItem, max_edge: u32, assets: String,
        state: SessionState, changed: PoolNotify,
    ) -> Result<(), String> {
        let directory = Path::new(&item.workshop_directory);
        let props = scene_properties_path(&item.workshop_id)
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let had_initial_poster = existing_scene_live_poster(&item.workshop_id, directory).is_some();
        if let Ok(mut s) = state.0.lock() { s.pool_wake = Some(self.signal.clone()); }
        {
            let mut t = self.table.lock().map_err(|_| "无法访问共享场景表。")?;
            if t.dead { return Err("共享场景渲染器已失效。".into()); }
            t.entries.insert(slot_id, PoolSlotEntry {
                item: item.clone(), state, changed, had_initial_poster, drawn_count: 0,
                next_frame: Instant::now(), rendered_poll: None, in_flight_poll: None,
                in_flight: false, opened: false, closing: false,
            });
        }
        self.cmd_tx.send(PoolCmd::Open { slot_id, max_edge, dir: item.workshop_directory, assets, props })
            .map_err(|_| "共享场景渲染器通道已关闭。".to_string())?;
        self.signal.notify();
        Ok(())
    }

    fn close_slot(&self, slot_id: u64) {
        if let Ok(mut t) = self.table.lock() && let Some(e) = t.entries.get_mut(&slot_id) { e.closing = true; }
        let _ = self.cmd_tx.send(PoolCmd::Close { slot_id });
        self.signal.notify();
    }
}

impl Drop for SharedCardPool {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(PoolCmd::Shutdown);
        self.signal.notify();
        if let Ok(mut g) = self.child.lock() && let Some(mut c) = g.take() {
            let _ = c.kill();
            let _ = std::thread::Builder::new().name("wallpull-pool-reap".into()).spawn(move || { let _ = c.wait(); });
        }
    }
}

impl LiveScenes {
    fn sync_timer_resolution(&mut self) {
        if self.sessions.is_empty() { self.timer_guard = None; }
        else if self.timer_guard.is_none() { self.timer_guard = Some(HighResTimerGuard::acquire()); }
    }

    fn resolve_we_assets(&mut self, workshop_dir: &str) -> String {
        if let Some((at, ref path)) = self.we_assets_cache && at.elapsed() < WE_ASSETS_CACHE_TTL {
            return path.clone();
        }
        let resolved = try_find_install_directory(Some(workshop_dir))
            .map(|d| d.join("assets"))
            .filter(|d| d.is_dir())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.we_assets_cache = Some((Instant::now(), resolved.clone()));
        resolved
    }

    pub(crate) fn clear(&mut self) {
        self.sessions.clear();
        if let Ok(mut f) = self.frames.0.lock() { f.clear(); }
        self.frames.1.notify_all();
        self.card_pool = None;
        self.card_pool_idle_since = None;
        self.timer_guard = None;
    }

    pub(crate) fn shutdown(&mut self) {
        self.clear();
        self.http_server = None;
    }

    fn ensure_http_server(&mut self) {
        if self.http_server.is_none() {
            self.http_server = LoopbackFrameServer::start(self.frames.clone());
        }
    }

    pub(crate) fn invalidate(&mut self, id: &str) {
        let keys: Vec<u64> = self.sessions.iter().filter_map(|(k, s)| (s.id == id).then_some(*k)).collect();
        for k in keys { self.remove(k); }
    }

    pub(crate) fn open(
        &mut self, item: WallpaperItem, payload: &Value, request_id: Option<String>,
        changed: impl Fn(u64) + Send + Sync + 'static,
    ) -> Result<u64, String> {
        let (lease_id, target) = (read_lease(payload)?, RenderTarget::from_payload(payload)?);
        if !is_runnable_scene_project(&item) { return Err("此壁纸没有可打开的预览。".into()); }
        self.ensure_http_server();
        self.reap();
        let interactive = payload.get("interactive").and_then(Value::as_bool).unwrap_or(false);
        let needed_max_edge = if interactive || target.size.0.max(target.size.1) > CARD_MAX_DIM_THRESHOLD { 0 } else { 1024 };
        let existing_key = self.sessions.iter()
            .find(|(_, s)| s.id == item.id && (s.max_edge == 0) == (needed_max_edge == 0))
            .map(|(k, _)| *k);
        if self.sessions.iter().any(|(k, s)| Some(*k) != existing_key && s.leases.contains_key(lease_id)) {
            return Err("场景预览标识已在使用。".into());
        }
        let lease = Lease { target, request_id, reported: Phase::Starting };
        if let Some(key) = existing_key && let Some(s) = self.sessions.get_mut(&key) {
            if !s.leases.contains_key(lease_id) && s.leases.len() >= MAX_LEASES_PER_SESSION { return Err("当前场景已打开多个预览。".into()); }
            s.leases.insert(lease_id.into(), lease);
            s.idle_since = None;
            s.update_target();
            return Ok(key);
        }
        while self.sessions.len() >= MAX_SESSIONS {
            let evict = self.sessions.iter()
                .filter_map(|(k, s)| s.idle_since.map(|t| (*k, s.max_edge != 0, t)))
                .min_by_key(|(_, is_card, t)| (*is_card, *t))
                .map(|(k, _, _)| k)
                .or_else(|| {
                    (needed_max_edge == 0).then(|| {
                        self.sessions.iter().filter(|(_, s)| s.max_edge > 0).min_by_key(|(k, _)| **k).map(|(k, _)| *k)
                    }).flatten()
                });
            let Some(evict) = evict else { break };
            self.remove(evict);
        }
        if self.sessions.len() >= MAX_SESSIONS { return Err("同时播放的场景已达到上限。".into()); }

        self.next_key += 1;
        let key = self.next_key;
        let state = Arc::new((Mutex::new(State {
            target, phase: Phase::Starting, error: None, last_poll: Instant::now(), serial: 0,
            pixels: Arc::new(PooledFrame::empty()), pool: Arc::new(Mutex::new(Vec::with_capacity(2))), saved_poster: None,
            pool_wake: None, frame_ready: Some(self.frames.1.clone()),
        }), Condvar::new()));
        let (worker_state, id, changed) = (state.clone(), item.id.clone(), Arc::new(changed));
        let is_poisoned = self.poisoned_pool_ids.lock().ok().is_some_and(|p| p.contains(&id));
        let mut launched_in_pool = false;
        if needed_max_edge > 0 && !is_poisoned && is_pool_eligible_scene(&item) {
            if self.card_pool.as_ref().is_some_and(SharedCardPool::is_dead) { self.card_pool = None; }
            if self.card_pool.is_none() && let Ok(pool) = SharedCardPool::spawn(self.poisoned_pool_ids.clone()) {
                self.card_pool = Some(pool);
            }
            let assets = self.resolve_we_assets(&item.workshop_directory);
            if let Some(pool) = &self.card_pool {
                let cb = changed.clone();
                if pool.open_slot(key, item.clone(), needed_max_edge, assets, worker_state.clone(), Arc::new(move || cb(key))).is_ok() {
                    self.card_pool_idle_since = None;
                    launched_in_pool = true;
                } else {
                    self.card_pool = None;
                }
            }
        }
        if !launched_in_pool {
            std::thread::Builder::new().name("wallpull-live-scene".into()).spawn(move || {
                let cb = changed.clone();
                if let Err(err) = run_worker(&item, needed_max_edge, &worker_state, move || cb(key)) {
                    set_phase(&worker_state, Phase::Failed, Some(err));
                    changed(key);
                }
            }).map_err(|e| format!("无法创建场景预览任务：{e}"))?;
        }
        self.frames.0.lock().map_err(|_| "无法登记场景预览画面。")?.insert(key, state.clone());
        self.sessions.insert(key, Session {
            id, max_edge: needed_max_edge, leases: HashMap::from([(lease_id.into(), lease)]), active_pointer_lease: Some(lease_id.into()), state, idle_since: None,
        });
        self.sync_timer_resolution();
        Ok(key)
    }

    pub(crate) fn resize(&mut self, payload: &Value) -> Result<(), String> {
        let (id, target) = (read_lease(payload)?, RenderTarget::from_payload(payload)?);
        if let Some(s) = self.sessions.values_mut().find(|s| s.leases.contains_key(id)) {
            if let Some(l) = s.leases.get_mut(id) { l.target.size = target.size; }
            s.update_target();
        }
        Ok(())
    }

    pub(crate) fn pointer(&mut self, payload: &Value) -> Result<(), String> {
        let id = read_lease(payload)?;
        if let Some(s) = self.sessions.values_mut().find(|s| s.leases.contains_key(id)) {
            if let Some(l) = s.leases.get_mut(id) { l.target.set_pointer(payload); }
            s.active_pointer_lease = Some(id.to_string());
            s.update_target();
        }
        Ok(())
    }

    pub(crate) fn close(&mut self, payload: &Value) -> Result<(), String> {
        let id = read_lease(payload)?;
        for s in self.sessions.values_mut() {
            if s.leases.remove(id).is_some() {
                if s.active_pointer_lease.as_deref() == Some(id) { s.active_pointer_lease = s.leases.keys().next().cloned(); }
                s.update_target();
                if s.leases.is_empty() { s.idle_since = Some(Instant::now()); }
                break;
            }
        }
        self.reap();
        Ok(())
    }

    fn remove(&mut self, key: u64) {
        self.sessions.remove(&key);
        if let Ok(mut f) = self.frames.0.lock() { f.remove(&key); }
        self.frames.1.notify_all();
        if let Some(pool) = &self.card_pool { pool.close_slot(key); }
        self.sync_timer_resolution();
    }

    pub(crate) fn reap(&mut self) {
        if self.sessions.is_empty() && self.card_pool.is_none() { return; }
        let low_memory = system_memory_low();
        self.reap_with_pressure(low_memory);
    }

    fn reap_with_pressure(&mut self, low_memory: bool) {
        let stale: Vec<u64> = self.sessions.iter().filter_map(|(&k, s)| {
            let idle = s.idle_since;
            if idle.is_some_and(|t| t.elapsed() >= IDLE_KEEPALIVE) || (low_memory && idle.is_some()) { return Some(k); }
            s.state.0.lock().ok().and_then(|st| (matches!(st.phase, Phase::Gone | Phase::Failed) || st.last_poll.elapsed() > EXPIRE_AFTER).then_some(k))
        }).collect();
        for k in stale { self.remove(k); }
        while self.sessions.values().filter(|s| s.idle_since.is_some() && s.max_edge == 0).count() > 1 {
            let Some(evict) = self.sessions.iter().filter_map(|(k, s)| (s.max_edge == 0).then(|| s.idle_since.map(|t| (*k, t))).flatten()).min_by_key(|(_, t)| *t).map(|(k, _)| k) else { break };
            self.remove(evict);
        }
        while self.sessions.values().filter(|s| s.idle_since.is_some()).count() > WARM_IDLE_SESSIONS {
            let Some(evict) = self.sessions.iter().filter_map(|(k, s)| s.idle_since.map(|t| (*k, t))).min_by_key(|(_, t)| *t).map(|(k, _)| k) else { break };
            self.remove(evict);
        }
        let has_card_sessions = self.sessions.values().any(|s| s.max_edge > 0);
        if has_card_sessions {
            self.card_pool_idle_since = None;
        } else if let Some(pool) = &self.card_pool {
            if pool.is_dead() || low_memory {
                self.card_pool = None;
                self.card_pool_idle_since = None;
            } else {
                let since = *self.card_pool_idle_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= IDLE_KEEPALIVE {
                    self.card_pool = None;
                    self.card_pool_idle_since = None;
                }
            }
        }
    }

    pub(crate) fn take_saved_poster(&mut self, key: u64) -> Option<(String, String)> {
        let s = self.sessions.get(&key)?;
        Some((s.id.clone(), s.state.0.lock().ok()?.saved_poster.take()?))
    }

    pub(crate) fn replies(&mut self, key: u64) -> Vec<SceneReply> {
        let Some(session) = self.sessions.get_mut(&key) else { return Vec::new() };
        let Ok(state) = session.state.0.lock() else { return Vec::new() };
        let status = match state.phase {
            Phase::Starting | Phase::Gone => return Vec::new(),
            Phase::Live => "live", Phase::Static => "static", Phase::Failed => "error",
        };
        let primary_url = self.http_server.as_ref().map(|s| s.frame_url(key)).unwrap_or_else(|| format!("{FRAME_URL}{key}"));
        let fallback_url = format!("{FRAME_URL}{key}");
        session.leases.iter_mut().filter_map(|(id, lease)| {
            if lease.reported == state.phase { return None; }
            lease.reported = state.phase;
            let live = state.phase == Phase::Live;
            Some(SceneReply {
                payload: json!({
                    "id": session.id, "lease": id, "status": status,
                    "frameUrl": live.then(|| primary_url.clone()),
                    "fallbackFrameUrl": live.then(|| fallback_url.clone()),
                    "message": state.error,
                }),
                request_id: lease.request_id.clone(),
            })
        }).collect()
    }
}

fn system_memory_low() -> bool {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 { return false; }
    let used = status.ullTotalPhys.saturating_sub(status.ullAvailPhys);
    let low_commit = status.ullTotalPageFile > 0 && status.ullTotalPageFile.saturating_sub(status.ullAvailPageFile).saturating_mul(100) / status.ullTotalPageFile >= 85;
    used.saturating_mul(100) / status.ullTotalPhys >= 80 || low_commit
}

fn read_lease(payload: &Value) -> Result<&str, String> {
    payload["lease"].as_str()
        .filter(|l| (1..=80).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
        .ok_or_else(|| "场景预览标识无效。".into())
}

fn parse_after_query(query: &str) -> Option<u32> {
    query.split('&').find_map(|p| p.strip_prefix("after=")).and_then(|v| v.parse().ok())
}

impl FrameRouter {
    fn touch_key(&self, key: u64) {
        let slot = self.0.lock().ok().and_then(|g| g.get(&key).cloned());
        if let Some(slot) = slot {
            let wake = if let Ok(mut state) = slot.0.lock() && !matches!(state.phase, Phase::Gone | Phase::Failed) {
                state.last_poll = Instant::now();
                slot.1.notify_one();
                state.pool_wake.clone()
            } else { None };
            if let Some(w) = wake { w.notify(); }
        }
    }

    fn fetch_frame_key(&self, key: u64, after: Option<u32>) -> (u16, Option<Arc<PooledFrame>>) {
        let slot = self.0.lock().ok().and_then(|g| g.get(&key).cloned());
        if let Some(slot) = slot {
            let (result, wake) = if let Ok(mut state) = slot.0.lock() && !matches!(state.phase, Phase::Gone | Phase::Failed) {
                state.last_poll = Instant::now();
                slot.1.notify_one();
                let wake = state.pool_wake.clone();
                if state.phase == Phase::Live && Some(state.serial) != after && !state.pixels.is_empty() {
                    ((200, Some(Arc::clone(&state.pixels))), wake)
                } else {
                    ((204, None), wake)
                }
            } else {
                ((410, None), None)
            };
            if let Some(w) = wake { w.notify(); }
            return result;
        }
        (410, None)
    }

    fn fetch_frame(&self, key: &str, query: &str) -> (u16, Option<Arc<PooledFrame>>) {
        let Ok(k) = key.parse::<u64>() else { return (410, None) };
        self.fetch_frame_key(k, parse_after_query(query))
    }

    pub(crate) fn respond(&self, uri: &str, env: &ICoreWebView2Environment, args: &ICoreWebView2WebResourceRequestedEventArgs) -> bool {
        let Some(relative) = uri.strip_prefix(FRAME_URL) else { return false };
        let (key, query) = relative.split_once('?').unwrap_or((relative, ""));
        let (mut status, frame_ref) = self.fetch_frame(key, query);
        let stream: Option<IStream> = frame_ref.and_then(|px| {
            let s = unsafe { SHCreateMemStream(Some(&px)) };
            status = if s.is_some() { 200 } else { 503 };
            s
        });
        let reason = match status { 200 => w!("OK"), 204 => w!("No Content"), 410 => w!("Gone"), _ => w!("Unavailable") };
        unsafe {
            if let Ok(resp) = env.CreateWebResourceResponse(
                stream.as_ref(), status as i32, reason,
                w!("Content-Type: application/octet-stream\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: https://app.wallpapervault\r\nX-Content-Type-Options: nosniff"),
            ) {
                let _ = args.SetResponse(Some(&resp));
            }
        }
        true
    }
}

enum WorkerFrame { Drawn, Static }

fn run_worker(item: &WallpaperItem, max_edge: u32, state: &SessionState, changed: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|e| format!("无法查找场景渲染器：{e}"))?;
    let directory = Path::new(&item.workshop_directory);
    let assets = try_find_install_directory(directory.to_str()).map(|d| d.join("assets")).filter(|d| d.is_dir());
    let mut cmd = Command::new(executable);
    cmd.creation_flags(CREATE_NO_WINDOW).arg("--render-live-scene").arg(directory).args(assets);
    if max_edge > 0 { cmd.arg("--max-edge").arg(max_edge.to_string()); }
    if let Some(pf) = scene_properties_path(&item.workshop_id).filter(|p| p.is_file()) { cmd.arg("--props-file").arg(pf); }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("无法启动场景渲染器：{e}"))?;
    assign_child_to_job(&child);

    let stderr_buf = Arc::new(Mutex::new(String::new()));
    let stderr_handle = child.stderr.take().and_then(|mut stderr| {
        let buf_clone = stderr_buf.clone();
        std::thread::Builder::new().name("wallpull-scene-stderr".into()).spawn(move || {
            let (mut chunk, mut cap) = ([0u8; 1024], Vec::new());
            while let Ok(n) = stderr.read(&mut chunk) {
                if n == 0 { break; }
                let room = 2048usize.saturating_sub(cap.len());
                if room > 0 { cap.extend_from_slice(&chunk[..n.min(room)]); }
            }
            if let Ok(mut g) = buf_clone.lock() { *g = String::from_utf8_lossy(&cap).trim().to_owned(); }
        }).ok()
    });

    let changed = Arc::new(changed);
    let result = (|| {
        let mut request = child.stdin.take().ok_or("无法连接场景渲染器。")?;
        let stdout = child.stdout.take().ok_or("无法读取场景渲染器输出。")?;
        let (complete, frames) = mpsc::sync_channel(1);
        let frame_state = state.clone();
        std::thread::Builder::new().name("wallpull-scene-frame".into()).spawn(move || {
            let (mut stdout, mut staging) = (io::BufReader::with_capacity(256 * 1024, stdout), Vec::new());
            loop {
                let outcome = read_frame(&mut stdout, &mut staging, &frame_state);
                let keep = matches!(&outcome, Ok(WorkerFrame::Drawn));
                if complete.send(outcome).is_err() || !keep { break; }
            }
        }).map_err(|e| format!("无法启动预览读取任务：{e}"))?;

        let had_initial_poster = existing_scene_live_poster(&item.workshop_id, Path::new(&item.workshop_directory))
            .is_some_and(|p| image::image_dimensions(&p).is_ok_and(|(w, h)| w.max(h) >= 1280));
        let (mut next_frame, mut rendered_poll, mut drawn_count) = (Instant::now(), None, 0u32);
        loop {
            let Some((target, poll)) = wait_for_target(state, next_frame, rendered_poll)? else { return Ok(()) };
            let serial_before = state.0.lock().map(|s| s.serial).unwrap_or(0);
            let frame_start = Instant::now();
            let frame_step = if target.size.0.max(target.size.1) <= CARD_MAX_DIM_THRESHOLD { CARD_FRAME_INTERVAL } else { FRAME_INTERVAL };
            next_frame = if frame_start > next_frame + frame_step {
                frame_start + frame_step
            } else {
                (next_frame + frame_step).max(frame_start + Duration::from_millis(4))
            };
            request.write_all(&target.encode()).map_err(|e| format!("无法读取实时场景：{e}"))?;
            let wait_until = Instant::now() + STARTUP_TIMEOUT;
            let outcome = loop {
                match frames.recv_timeout(Duration::from_millis(100)) {
                    Ok(frame) => break frame?,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Err("场景渲染器已退出。".into()),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if state.0.lock().map_err(|_| "无法读取场景状态。")?.phase == Phase::Gone { return Ok(()); }
                        if Instant::now() >= wait_until { return Err("场景渲染等待超时。".into()); }
                    }
                }
            };
            match outcome {
                WorkerFrame::Static => { set_phase(state, Phase::Static, None); changed(); return Ok(()); }
                WorkerFrame::Drawn => {
                    drawn_count = drawn_count.saturating_add(1);
                    let (became_live, serial_after) = {
                        let mut cur = state.0.lock().map_err(|_| "无法读取场景状态。")?;
                        let live = if cur.phase == Phase::Starting { cur.phase = Phase::Live; true } else { false };
                        (live, cur.serial)
                    };
                    if serial_after != serial_before { rendered_poll = Some(poll); }
                    if became_live {
                        changed();
                        if !had_initial_poster {
                            let cb = changed.clone();
                            spawn_poster_save_if_needed(item, state, false, move || cb());
                        }
                    } else if !had_initial_poster && drawn_count == 18 {
                        let cb = changed.clone();
                        spawn_poster_save_if_needed(item, state, true, move || cb());
                    }
                }
            }
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    if let Some(h) = stderr_handle { let _ = h.join(); }
    result.map_err(|err| {
        let detail = stderr_buf.lock().map(|g| g.clone()).unwrap_or_default();
        if detail.is_empty() { err } else { detail }
    })
}

#[inline]
fn frames_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() { return false; }
    if a.len() <= 512 { return a == b; }
    if a[..8] != b[..8] { return false; }
    let payload = a.len() - 8;
    let step = (payload / 32).max(16);
    let mut off = 8usize;
    while off + 16 <= a.len() {
        if a[off..off + 16] != b[off..off + 16] { return false; }
        off += step;
    }
    a == b
}

fn read_frame(input: &mut impl Read, staging: &mut Vec<u8>, slot: &SessionState) -> Result<WorkerFrame, String> {
    let fail = |e| format!("场景渲染器未返回完整画面：{e}");
    let mut size = [0; 8];
    input.read_exact(&mut size).map_err(fail)?;
    let dims = (read_u32(&size, 0), read_u32(&size, 4));
    if dims == (0, 0) { return Ok(WorkerFrame::Static); }
    if dims == (u32::MAX, 0) { return Ok(WorkerFrame::Drawn); }
    if !valid_dimensions(dims) { return Err("场景渲染器返回的尺寸无效。".into()); }
    publish_frame_body(input, size, dims, staging, slot)?;
    Ok(WorkerFrame::Drawn)
}

fn publish_frame_body(input: &mut impl Read, size: [u8; 8], dims: (u32, u32), staging: &mut Vec<u8>, slot: &SessionState) -> Result<bool, String> {
    let fail = |e| format!("场景渲染器未返回完整画面：{e}");
    let need = FRAME_HEADER + (dims.0 as usize) * (dims.1 as usize) * 4;
    if staging.capacity() < need
        && let Ok(st) = slot.0.lock()
        && let Ok(mut p) = st.pool.lock()
        && let Some(buf) = p.pop()
    {
        *staging = buf;
    }
    staging.resize(need, 0);
    staging[4..FRAME_HEADER].copy_from_slice(&size);
    input.read_exact(&mut staging[FRAME_HEADER..]).map_err(fail)?;

    let (prev, pool) = {
        let state = slot.0.lock().map_err(|_| "无法保存场景画面。")?;
        if state.phase == Phase::Gone { return Ok(false); }
        (Arc::clone(&state.pixels), state.pool.clone())
    };
    let same = matches!((prev.get(4..), staging.get(4..)), (Some(p), Some(s)) if frames_equal(p, s));
    drop(prev);
    if same { return Ok(false); }
    let mut next_frame = std::mem::take(staging);
    let mut state = slot.0.lock().map_err(|_| "无法保存场景画面。")?;
    if state.phase != Phase::Gone {
        state.serial = state.serial.wrapping_add(1).max(1);
        next_frame[..4].copy_from_slice(&state.serial.to_le_bytes());
        let old = std::mem::replace(&mut state.pixels, Arc::new(PooledFrame::with_pool(next_frame, pool.clone())));
        let ready = state.frame_ready.clone();
        drop(state);
        if let Some(r) = ready { r.notify_all(); }
        if let Ok(recycled) = Arc::try_unwrap(old) {
            *staging = recycled.take_inner();
        } else if let Ok(mut p) = pool.lock() && let Some(buf) = p.pop() {
            *staging = buf;
        }
        return Ok(true);
    }
    Ok(false)
}

fn wait_for_target(state: &SessionState, next_frame: Instant, rendered_poll: Option<Instant>) -> Result<Option<(RenderTarget, Instant)>, String> {
    let mut cur = state.0.lock().map_err(|_| "无法读取场景状态。".to_owned())?;
    loop {
        let idle = cur.last_poll.elapsed();
        if cur.phase == Phase::Gone || idle >= EXPIRE_AFTER {
            cur.phase = Phase::Gone;
            cur.pixels = Arc::new(PooledFrame::empty());
            return Ok(None);
        }
        let until_frame = next_frame.saturating_duration_since(Instant::now());
        let wait = if rendered_poll.is_some_and(|p| p >= cur.last_poll) {
            EXPIRE_AFTER.saturating_sub(idle)
        } else if until_frame.is_zero() {
            return Ok(Some((cur.target, cur.last_poll)));
        } else {
            until_frame
        };
        cur = state.1.wait_timeout(cur, wait).map_err(|_| "无法读取场景状态。".to_owned())?.0;
    }
}

fn set_phase(state: &SessionState, phase: Phase, error: Option<String>) {
    if let Ok(mut d) = state.0.lock() && d.phase != Phase::Gone {
        (d.phase, d.error, d.pixels) = (phase, error, Arc::new(PooledFrame::empty()));
        state.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(size: (u32, u32), last_poll: Instant, serial: u32) -> SessionState {
        Arc::new((Mutex::new(State {
            target: RenderTarget { size, pointer: [0.0; 2] }, phase: Phase::Live,
            error: None, last_poll, serial, pixels: Arc::new(PooledFrame::empty()),
            pool: Arc::new(Mutex::new(Vec::new())), saved_poster: None, pool_wake: None, frame_ready: None,
        }), Condvar::new()))
    }

    #[test]
    fn live_targets_keep_retina_resolution_within_pixel_budget() {
        assert_eq!(fit_pixels((3456, 1440)).unwrap(), (3456, 1440));
        assert_eq!(fit_pixels((7680, 4320)).unwrap(), (3840, 2160));
        assert_eq!(fit_pixels((4320, 7680)).unwrap(), (2160, 3840));
        assert!(fit_pixels((0, 1440)).is_err());
        assert_eq!(parse_after_query("after=42&v=1"), Some(42));
        assert_eq!(parse_after_query("foo=1&after=7"), Some(7));
    }

    #[test]
    fn only_latest_complete_rgba_frame_is_visible() {
        let mut frame = [2_u32.to_le_bytes(), 1_u32.to_le_bytes()].concat();
        frame.extend_from_slice(&[0, 0, 255, 255, 255, 0, 0, 255]);
        let state = test_state((2, 1), Instant::now(), 9);
        let mut staging = Vec::new();
        assert!(matches!(read_frame(&mut &frame[..], &mut staging, &state), Ok(WorkerFrame::Drawn)));
        assert!(read_frame(&mut &frame[..frame.len() - 1], &mut staging, &state).is_err());
        let published = state.0.lock().unwrap();
        assert_eq!(read_u32(&published.pixels, 0), 10);
        assert_eq!(&published.pixels[4..], frame);
    }

    #[test]
    fn unchanged_frame_reports_unpublished_without_bumping_serial() {
        let size_arr: [u8; 8] = [2_u32.to_le_bytes(), 1_u32.to_le_bytes()].concat().try_into().unwrap();
        let px_a = [0u8, 0, 255, 255, 255, 0, 0, 255];
        let px_b = [10u8, 20, 30, 255, 255, 0, 0, 255];
        let state = test_state((2, 1), Instant::now(), 1);
        let mut staging = Vec::new();
        assert!(publish_frame_body(&mut &px_a[..], size_arr, (2, 1), &mut staging, &state).unwrap());
        assert_eq!(state.0.lock().unwrap().serial, 2);
        assert!(!publish_frame_body(&mut &px_a[..], size_arr, (2, 1), &mut staging, &state).unwrap());
        assert_eq!(state.0.lock().unwrap().serial, 2);
        assert!(publish_frame_body(&mut &px_b[..], size_arr, (2, 1), &mut staging, &state).unwrap());
        assert_eq!(state.0.lock().unwrap().serial, 3);
    }

    #[test]
    fn clear_preserves_shared_frame_router_arc() {
        let mut live = LiveScenes::default();
        let router_before = live.frames.clone();
        let state = test_state((320, 180), Instant::now(), 1);
        live.frames.0.lock().unwrap().insert(7, state.clone());
        live.sessions.insert(7, Session {
            id: "wp-7".into(), max_edge: 1024, leases: HashMap::new(), active_pointer_lease: None, state: state.clone(), idle_since: None,
        });
        live.clear();
        assert!(Arc::ptr_eq(&router_before.0, &live.frames.0));
        assert!(router_before.0.lock().unwrap().is_empty());
        assert_eq!(state.0.lock().unwrap().phase, Phase::Gone);
    }

    #[test]
    fn periodic_reap_enforces_warm_idle_caps_and_pressure() {
        let mut live = LiveScenes::default();
        for key in 1..=6u64 {
            let state = test_state((320, 180), Instant::now(), key as u32);
            live.frames.0.lock().unwrap().insert(key, state.clone());
            live.sessions.insert(key, Session {
                id: format!("wp-{key}"), max_edge: 1024, leases: HashMap::new(), active_pointer_lease: None,
                state, idle_since: Some(Instant::now() - Duration::from_secs(2)),
            });
        }
        live.reap_with_pressure(false);
        assert_eq!(live.sessions.len(), WARM_IDLE_SESSIONS);
        live.reap_with_pressure(true);
        assert!(live.sessions.is_empty());
        assert!(live.frames.0.lock().unwrap().is_empty());
    }

    #[test]
    fn loopback_websocket_handshake_and_multiplexed_frame_push() {
        assert_eq!(ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let router = FrameRouter::default();
        let state = test_state((2, 1), Instant::now(), 11);
        let expected = vec![11, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 7, 8, 9, 255, 1, 2, 3, 255];
        state.0.lock().unwrap().pixels = Arc::new(PooledFrame { buf: expected.clone(), pool: None });
        router.0.lock().unwrap().insert(42, state);
        let server = LoopbackFrameServer::start(router).expect("start loopback");

        let mut sock = TcpStream::connect(("127.0.0.1", server.port)).expect("connect ws");
        sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let req = format!(
            "GET /ls/{}/ws HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://app.wallpapervault\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
            server.token
        );
        sock.write_all(req.as_bytes()).unwrap();
        let mut resp = Vec::new();
        let mut tmp = [0u8; 256];
        let hdr_end = loop {
            if let Some(p) = resp.windows(4).position(|w| w == b"\r\n\r\n") { break p + 4; }
            let n = sock.read(&mut tmp).unwrap();
            assert!(n > 0);
            resp.extend_from_slice(&tmp[..n]);
        };
        let head = String::from_utf8_lossy(&resp[..hdr_end]);
        assert!(head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
        assert!(head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
        resp.drain(..hdr_end);

        let mut cmd = [0u8; 13];
        cmd[0] = WS_CMD_SUB;
        cmd[1..9].copy_from_slice(&42u64.to_le_bytes());
        cmd[9..13].copy_from_slice(&0u32.to_le_bytes());
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        let mut frame = vec![0x82, 0x80 | 13];
        frame.extend_from_slice(&mask);
        for (i, b) in cmd.iter().enumerate() { frame.push(b ^ mask[i & 3]); }
        sock.write_all(&frame).unwrap();

        let (op, body) = read_ws_client_frame(&mut sock, &mut resp).unwrap();
        assert_eq!(op, 0x2);
        assert_eq!(body[0], WS_MSG_FRAME);
        assert_eq!(u64::from_le_bytes(body[1..9].try_into().unwrap()), 42);
        assert_eq!(&body[9..], &expected[..]);
        let _ = sock.shutdown(Shutdown::Both);
    }
}
