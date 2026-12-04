use crate::media::sanitize_cache_key;
use crate::models::{WallpaperItem, clean_path_str};
use crate::process_runner::assign_child_to_job;
use crate::settings::{atomic_write_file, cache_root};
use crate::we_bridge::try_find_install_directory;
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{self, IoSlice, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant, UNIX_EPOCH};
use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Environment, ICoreWebView2WebResourceRequestedEventArgs};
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
const CARD_FRAME_INTERVAL: Duration = Duration::from_millis(50);
const CARD_MAX_DIM_THRESHOLD: u32 = 800;
const EXPIRE_AFTER: Duration = Duration::from_secs(90);
const IDLE_KEEPALIVE: Duration = Duration::from_secs(15);
const FRAME_HEADER: usize = 12;
pub(crate) const COMMAND_BYTES: usize = 16;
pub(crate) const OFFSCREEN_POINTER: [f32; 2] = [-10.0, -10.0];

pub fn is_runnable_scene_project(item: &WallpaperItem) -> bool {
    if !item.original_type.eq_ignore_ascii_case("scene") || item.item_type == "video" || item.workshop_directory.trim().is_empty() {
        return false;
    }
    let dir = Path::new(&item.workshop_directory);
    dir.join("project.json").is_file() && (dir.join("scene.pkg").is_file() || dir.join("scene.json").is_file())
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

pub fn scene_live_poster_path(workshop_id: &str, workshop_dir: &Path) -> Option<PathBuf> {
    if workshop_id.trim().is_empty() { return None; }
    let manifest = [workshop_dir.join("scene.pkg"), workshop_dir.join("scene.json")].into_iter().find(|p| p.is_file())?;
    let meta = fs::metadata(&manifest).ok()?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let props_sig = scene_properties_path(workshop_id).and_then(|p| fs::metadata(p).ok()).map(|pm| {
        let pmtime = pm.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
        format!("-p{}-{pmtime}", pm.len())
    }).unwrap_or_default();
    Some(cache_root().join("scene-live-posters").join(format!("{}-{}-{mtime}{props_sig}-v2.jpg", sanitize_cache_key(workshop_id), meta.len())))
}

pub fn existing_scene_live_poster(workshop_id: &str, workshop_dir: &Path) -> Option<String> {
    let path = scene_live_poster_path(workshop_id, workshop_dir)?;
    let meta = fs::metadata(&path).ok()?;
    (meta.is_file() && meta.len() >= 1024).then(|| clean_path_str(&path))
}

fn spawn_poster_save_if_needed(item: &WallpaperItem, state: &SessionState, notify: impl Fn() + Send + 'static) {
    let Some(dest) = scene_live_poster_path(&item.workshop_id, Path::new(&item.workshop_directory)) else { return };
    if fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() >= 1024) { return; }
    let Some(frame) = state.0.lock().ok().map(|g| g.pixels.clone()) else { return };
    if frame.len() <= FRAME_HEADER { return; }
    let (w, h) = (read_u32(&frame, 4), read_u32(&frame, 8));
    let Some(need) = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).and_then(|n| n.checked_add(FRAME_HEADER)) else { return };
    if w < 240 || h < 135 || frame.len() < need { return; }
    let state_clone = state.clone();
    std::thread::spawn(move || {
        let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
        for px in frame[FRAME_HEADER..need].as_chunks::<4>().0 { rgb.extend_from_slice(&px[..3]); }
        let mut jpg = Vec::with_capacity(rgb.len() / 6);
        if JpegEncoder::new_with_quality(&mut jpg, 92).encode(&rgb, w, h, ExtendedColorType::Rgb8).is_ok()
            && atomic_write_file(&dest, &jpg).is_ok()
            && let Ok(mut guard) = state_clone.0.lock()
        {
            guard.saved_poster = Some(clean_path_str(&dest));
            drop(guard);
            notify();
        }
    });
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Starting, Live, Static, Failed, Gone }

struct State {
    target: RenderTarget, phase: Phase, error: Option<String>, last_poll: Instant,
    serial: u32, pixels: Arc<Vec<u8>>, saved_poster: Option<String>,
}
type SessionState = Arc<(Mutex<State>, Condvar)>;
struct Lease { target: RenderTarget, request_id: Option<String>, reported: Phase }
struct Session { id: String, leases: HashMap<String, Lease>, active_pointer_lease: Option<String>, state: SessionState, idle_since: Option<Instant> }

impl Session {
    fn update_target(&self) {
        let Some(largest) = self.leases.values().max_by_key(|l| l.target.size.0.saturating_mul(l.target.size.1)) else { return };
        let pointer = self.active_pointer_lease.as_deref().and_then(|id| self.leases.get(id)).map_or(largest.target.pointer, |l| l.target.pointer);
        if let Ok(mut s) = self.state.0.lock() { s.target = RenderTarget { size: largest.target.size, pointer }; self.state.1.notify_one(); }
    }
}
impl Drop for Session { fn drop(&mut self) { set_phase(&self.state, Phase::Gone, None); } }

pub(crate) struct SceneReply { pub(crate) payload: Value, pub(crate) request_id: Option<String> }

#[derive(Clone, Default)]
pub(crate) struct FrameRouter(Arc<Mutex<HashMap<u64, SessionState>>>);

/// Zero-STA-COM loopback HTTP/1.1 Keep-Alive frame server so WebView2 live-scene polling
/// never marshals megabyte COM `IStream` reads across the Win32 UI thread.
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
                let (fr, tk, st, ac) = (frames.clone(), tok_bg.clone(), stop_bg.clone(), active_conns.clone());
                let _ = std::thread::Builder::new().name("wallpull-live-conn".into()).spawn(move || {
                    serve_loopback_conn(stream, &fr, &tk, &st);
                    ac.fetch_sub(1, Ordering::AcqRel);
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
        let (is_options, get_rest, bad_origin, close) = {
            let req_text = String::from_utf8_lossy(&buf[..header_end]);
            let mut lines = req_text.lines();
            let Some(first) = lines.next() else { return };
            let mut parts = first.split_whitespace();
            let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let (mut bad_origin, mut close) = (false, false);
            for l in lines {
                if let Some((k, v)) = l.split_once(':') {
                    let (k, v) = (k.trim(), v.trim());
                    if k.eq_ignore_ascii_case("connection") && v.to_ascii_lowercase().contains("close") { close = true; }
                    else if k.eq_ignore_ascii_case("origin") && !v.eq_ignore_ascii_case("https://app.wallpapervault") { bad_origin = true; }
                }
            }
            (method == "OPTIONS", (method == "GET").then(|| target.strip_prefix(&prefix).map(str::to_owned)).flatten(), bad_origin, close)
        };
        buf.drain(..header_end);
        let conn_hdr = if close { "Connection: close\r\n" } else { "Connection: keep-alive\r\n" };

        let mut hdr_buf = [0u8; 384];
        let write_hdr = |buf: &mut [u8; 384], args: std::fmt::Arguments<'_>| -> usize {
            let mut cur = io::Cursor::new(&mut buf[..]);
            let _ = io::Write::write_fmt(&mut cur, args);
            cur.position() as usize
        };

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

#[derive(Default)]
pub(crate) struct LiveScenes {
    pub(crate) frames: FrameRouter,
    next_key: u64,
    sessions: HashMap<u64, Session>,
    http_server: Option<LoopbackFrameServer>,
}

impl LiveScenes {
    pub(crate) fn clear(&mut self) {
        self.sessions.clear();
        if let Ok(mut f) = self.frames.0.lock() { f.clear(); }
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
        if let Some(k) = self.sessions.iter().find_map(|(k, s)| (s.id == id).then_some(*k)) { self.remove(k); }
    }

    pub(crate) fn open(
        &mut self, item: WallpaperItem, payload: &Value, request_id: Option<String>,
        changed: impl Fn(u64) + Send + Sync + 'static,
    ) -> Result<u64, String> {
        let (lease_id, target) = (read_lease(payload)?, RenderTarget::from_payload(payload)?);
        if !is_runnable_scene_project(&item) { return Err("此壁纸没有可打开的预览。".into()); }
        self.ensure_http_server();
        self.reap();
        let existing_key = self.sessions.iter().find(|(_, s)| s.id == item.id).map(|(k, _)| *k);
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
            let Some(evict) = self.sessions.iter().filter_map(|(k, s)| s.idle_since.map(|t| (*k, t))).min_by_key(|(_, t)| *t).map(|(k, _)| k) else { break };
            self.remove(evict);
        }
        if self.sessions.len() >= MAX_SESSIONS { return Err("同时播放的场景已达到上限。".into()); }

        self.next_key += 1;
        let key = self.next_key;
        let state = Arc::new((Mutex::new(State {
            target, phase: Phase::Starting, error: None, last_poll: Instant::now(), serial: 0, pixels: Arc::new(Vec::new()), saved_poster: None,
        }), Condvar::new()));
        let (worker_state, id, changed) = (state.clone(), item.id.clone(), Arc::new(changed));
        std::thread::Builder::new().name("wallpull-live-scene".into()).spawn(move || {
            let cb = changed.clone();
            if let Err(err) = run_worker(&item, &worker_state, move || cb(key)) {
                set_phase(&worker_state, Phase::Failed, Some(err));
                changed(key);
            }
        }).map_err(|e| format!("无法创建场景预览任务：{e}"))?;
        self.frames.0.lock().map_err(|_| "无法登记场景预览画面。")?.insert(key, state.clone());
        self.sessions.insert(key, Session {
            id, leases: HashMap::from([(lease_id.into(), lease)]), active_pointer_lease: Some(lease_id.into()), state, idle_since: None,
        });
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
    }

    fn reap(&mut self) {
        let stale: Vec<u64> = self.sessions.iter().filter_map(|(&k, s)| {
            if s.idle_since.is_some_and(|t| t.elapsed() >= IDLE_KEEPALIVE) { return Some(k); }
            s.state.0.lock().ok().and_then(|st| (st.phase == Phase::Gone || st.last_poll.elapsed() > EXPIRE_AFTER).then_some(k))
        }).collect();
        for k in stale { self.remove(k); }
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

fn read_lease(payload: &Value) -> Result<&str, String> {
    payload["lease"].as_str()
        .filter(|l| (1..=80).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
        .ok_or_else(|| "场景预览标识无效。".into())
}

fn parse_after_query(query: &str) -> Option<u32> {
    query.split('&').find_map(|p| p.strip_prefix("after=")).and_then(|v| v.parse().ok())
}

impl FrameRouter {
    fn fetch_frame(&self, key: &str, query: &str) -> (u16, Option<Arc<Vec<u8>>>) {
        let after = parse_after_query(query);
        let slot = key.parse::<u64>().ok().and_then(|k| self.0.lock().ok()?.get(&k).cloned());
        if let Some(slot) = slot && let Ok(mut state) = slot.0.lock() && !matches!(state.phase, Phase::Gone | Phase::Failed) {
            state.last_poll = Instant::now();
            slot.1.notify_one();
            if state.phase == Phase::Live && Some(state.serial) != after && !state.pixels.is_empty() {
                return (200, Some(Arc::clone(&state.pixels)));
            }
            return (204, None);
        }
        (410, None)
    }

    pub(crate) fn respond(&self, uri: &str, env: &ICoreWebView2Environment, args: &ICoreWebView2WebResourceRequestedEventArgs) -> bool {
        let Some(relative) = uri.strip_prefix(FRAME_URL) else { return false };
        let (key, query) = relative.split_once('?').unwrap_or((relative, ""));
        let (mut status, frame_ref) = self.fetch_frame(key, query);
        let stream: Option<IStream> = frame_ref.and_then(|px| {
            // SAFETY: SHCreateMemStream copies the borrowed bytes synchronously into a COM memory stream.
            let s = unsafe { SHCreateMemStream(Some(&px)) };
            status = if s.is_some() { 200 } else { 503 };
            s
        });
        let reason = match status { 200 => w!("OK"), 204 => w!("No Content"), 410 => w!("Gone"), _ => w!("Unavailable") };
        // SAFETY: invoked from the owning WebView STA thread; COM retains `stream`.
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

fn run_worker(item: &WallpaperItem, state: &SessionState, changed: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|e| format!("无法查找场景渲染器：{e}"))?;
    let directory = Path::new(&item.workshop_directory);
    let assets = try_find_install_directory(directory.to_str()).map(|d| d.join("assets")).filter(|d| d.is_dir());
    let mut cmd = Command::new(executable);
    cmd.creation_flags(CREATE_NO_WINDOW).arg("--render-live-scene").arg(directory).args(assets);
    if let Some(pf) = scene_properties_path(&item.workshop_id).filter(|p| p.is_file()) { cmd.arg("--props-file").arg(pf); }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("无法启动场景渲染器：{e}"))?;
    assign_child_to_job(&child);

    // Always drain stderr asynchronously into a bounded 2 KiB buffer so child never deadlocks on Windows' 4 KiB pipe.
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

        let (mut next_frame, mut rendered_poll) = (Instant::now(), None);
        loop {
            let Some((target, poll)) = wait_for_target(state, next_frame, rendered_poll)? else { return Ok(()) };
            rendered_poll = Some(poll);
            let frame_step = if target.size.0.max(target.size.1) <= CARD_MAX_DIM_THRESHOLD {
                CARD_FRAME_INTERVAL
            } else {
                FRAME_INTERVAL
            };
            next_frame = Instant::now() + frame_step;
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
                    let became_live = {
                        let mut cur = state.0.lock().map_err(|_| "无法读取场景状态。")?;
                        if cur.phase == Phase::Starting { cur.phase = Phase::Live; true } else { false }
                    };
                    if became_live {
                        changed();
                        let cb = changed.clone();
                        spawn_poster_save_if_needed(item, state, move || cb());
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
    if !valid_dimensions(dims) { return Err("场景渲染器返回的尺寸无效。".into()); }
    staging.resize(FRAME_HEADER + (dims.0 as usize) * (dims.1 as usize) * 4, 0);
    staging[4..FRAME_HEADER].copy_from_slice(&size);
    input.read_exact(&mut staging[FRAME_HEADER..]).map_err(fail)?;

    let prev = {
        let state = slot.0.lock().map_err(|_| "无法保存场景画面。")?;
        if state.phase == Phase::Gone { return Ok(WorkerFrame::Drawn); }
        Arc::clone(&state.pixels)
    };
    let same = matches!((prev.get(4..), staging.get(4..)), (Some(p), Some(s)) if frames_equal(p, s));
    drop(prev); // Release ref BEFORE Arc::try_unwrap(old) below so double-buffer recycling actually succeeds!
    if same { return Ok(WorkerFrame::Drawn); }
    let mut next_frame = std::mem::take(staging);
    let mut state = slot.0.lock().map_err(|_| "无法保存场景画面。")?;
    if state.phase != Phase::Gone {
        state.serial = state.serial.wrapping_add(1).max(1);
        next_frame[..4].copy_from_slice(&state.serial.to_le_bytes());
        let old = std::mem::replace(&mut state.pixels, Arc::new(next_frame));
        drop(state);
        // Keep existing len intact so `staging.resize(need, 0)` avoids a 33 MB memset before `read_exact` overwrites it.
        if let Ok(recycled) = Arc::try_unwrap(old) { *staging = recycled; }
    }
    Ok(WorkerFrame::Drawn)
}

fn wait_for_target(state: &SessionState, next_frame: Instant, rendered_poll: Option<Instant>) -> Result<Option<(RenderTarget, Instant)>, String> {
    let mut cur = state.0.lock().map_err(|_| "无法读取场景状态。".to_owned())?;
    loop {
        let idle = cur.last_poll.elapsed();
        if cur.phase == Phase::Gone || idle >= EXPIRE_AFTER {
            cur.phase = Phase::Gone;
            cur.pixels = Arc::new(Vec::new());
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
        (d.phase, d.error, d.pixels) = (phase, error, Arc::new(Vec::new()));
        state.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(size: (u32, u32), last_poll: Instant, serial: u32) -> SessionState {
        Arc::new((Mutex::new(State {
            target: RenderTarget { size, pointer: [0.0; 2] }, phase: Phase::Live,
            error: None, last_poll, serial, pixels: Arc::new(Vec::new()), saved_poster: None,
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
        assert!(matches!(read_frame(&mut &frame[..], &mut staging, &state), Ok(WorkerFrame::Drawn)));
        assert!(read_frame(&mut &frame[..frame.len() - 1], &mut staging, &state).is_err());
        let published = state.0.lock().unwrap();
        assert_eq!(read_u32(&published.pixels, 0), 10);
        assert_eq!(&published.pixels[4..], frame);
    }

    #[test]
    fn live_render_waits_for_new_consumer_demand() {
        let first_poll = Instant::now();
        let session = test_state((600, 400), first_poll, 1);
        let worker = session.clone();
        let (send, receive) = mpsc::channel();
        let thread = std::thread::spawn(move || { send.send(wait_for_target(&worker, first_poll, Some(first_poll)).unwrap()).unwrap(); });
        assert!(matches!(receive.recv_timeout(Duration::from_millis(35)), Err(mpsc::RecvTimeoutError::Timeout)));
        let next_poll = Instant::now();
        session.0.lock().unwrap().last_poll = next_poll;
        session.1.notify_one();
        let (target, poll) = receive.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
        assert_eq!((target.size, poll), ((600, 400), next_poll));
        thread.join().unwrap();
    }

    #[test]
    fn clear_preserves_shared_frame_router_arc() {
        let mut live = LiveScenes::default();
        let router_before = live.frames.clone();
        let state = test_state((320, 180), Instant::now(), 1);
        live.frames.0.lock().unwrap().insert(7, state.clone());
        live.sessions.insert(7, Session {
            id: "wp-7".into(), leases: HashMap::new(), active_pointer_lease: None, state: state.clone(), idle_since: None,
        });
        live.clear();
        assert!(Arc::ptr_eq(&router_before.0, &live.frames.0));
        assert!(router_before.0.lock().unwrap().is_empty());
        assert_eq!(state.0.lock().unwrap().phase, Phase::Gone);
    }

    #[test]
    fn loopback_frame_server_serves_keepalive_frames_and_rejects_bad_tokens() {
        fn read_http(sock: &mut TcpStream, carry: &mut Vec<u8>) -> (String, Vec<u8>) {
            let mut tmp = [0u8; 512];
            let hdr_end = loop {
                if let Some(p) = carry.windows(4).position(|w| w == b"\r\n\r\n") { break p + 4; }
                let n = sock.read(&mut tmp).unwrap();
                assert!(n > 0);
                carry.extend_from_slice(&tmp[..n]);
            };
            let head = String::from_utf8_lossy(&carry[..hdr_end]).into_owned();
            let content_len = head.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok()).flatten()
            }).unwrap_or(0);
            carry.drain(..hdr_end);
            while carry.len() < content_len {
                let n = sock.read(&mut tmp).unwrap();
                assert!(n > 0);
                carry.extend_from_slice(&tmp[..n]);
            }
            let body = carry.drain(..content_len).collect();
            (head, body)
        }

        let router = FrameRouter::default();
        let state = test_state((2, 1), Instant::now(), 5);
        let expected = vec![5, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 10, 20, 30, 255, 40, 50, 60, 255];
        state.0.lock().unwrap().pixels = Arc::new(expected.clone());
        router.0.lock().unwrap().insert(9, state);
        let server = LoopbackFrameServer::start(router).expect("start loopback");
        let mut sock = TcpStream::connect(("127.0.0.1", server.port)).expect("connect");
        sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut carry = Vec::new();
        // 1. OPTIONS PNA preflight on keep-alive connection.
        sock.write_all(format!("OPTIONS /ls/{}/9 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", server.token).as_bytes()).unwrap();
        let (h0, _) = read_http(&mut sock, &mut carry);
        assert!(h0.starts_with("HTTP/1.1 204 No Content\r\n") && h0.contains("Access-Control-Allow-Private-Network: true"));
        // 2. GET with after=0 returns 200 OK + exact pixel frame.
        sock.write_all(format!("GET /ls/{}/9?after=0 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", server.token).as_bytes()).unwrap();
        let (h1, b1) = read_http(&mut sock, &mut carry);
        assert!(h1.starts_with("HTTP/1.1 200 OK\r\n"));
        assert_eq!(b1, expected);
        // 3. Same keep-alive socket with matching after=5 returns 204 No Content.
        sock.write_all(format!("GET /ls/{}/9?after=5 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", server.token).as_bytes()).unwrap();
        let (h2, _) = read_http(&mut sock, &mut carry);
        assert!(h2.starts_with("HTTP/1.1 204 No Content\r\n"));
        // 4. Cross-origin request from untrusted Origin is rejected with 403 Forbidden.
        sock.write_all(format!("GET /ls/{}/9?after=0 HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\r\n", server.token).as_bytes()).unwrap();
        let (h_bad_orig, _) = read_http(&mut sock, &mut carry);
        assert!(h_bad_orig.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        // 5. Wrong token returns 403 Forbidden.
        sock.write_all(b"GET /ls/deadbeef/9 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let (h3, _) = read_http(&mut sock, &mut carry);
        assert!(h3.starts_with("HTTP/1.1 403 Forbidden\r\n"));
    }

    #[test]
    fn read_frame_recycles_staging_buffer_without_realloc() {
        let state = test_state((2, 1), Instant::now(), 0);
        let mut staging = Vec::new();
        let mut frame1 = Vec::new();
        frame1.extend_from_slice(&2u32.to_le_bytes());
        frame1.extend_from_slice(&1u32.to_le_bytes());
        frame1.extend_from_slice(&[1, 2, 3, 255, 4, 5, 6, 255]);
        read_frame(&mut &frame1[..], &mut staging, &state).unwrap();
        let mut frame2 = Vec::new();
        frame2.extend_from_slice(&2u32.to_le_bytes());
        frame2.extend_from_slice(&1u32.to_le_bytes());
        frame2.extend_from_slice(&[9, 8, 7, 255, 6, 5, 4, 255]);
        read_frame(&mut &frame2[..], &mut staging, &state).unwrap();
        // After 2nd distinct frame, previous frame1 buffer must have been recycled back into `staging`!
        assert!(staging.len() >= FRAME_HEADER + 8 && staging.capacity() >= FRAME_HEADER + 8);
    }
}
