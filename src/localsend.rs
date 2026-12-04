use crate::actions::{
    clean_track_title, format_byte_size, get_safe_file_name, get_unique_destination_path,
    is_windows_reserved_name,
};
use crate::clipboard::copy_media_to_clipboard;
use crate::image_capture::{load_oriented_image, prune_dir_keep_newest};
use crate::models::{SceneLayerManifest, TrustedLanPeer, WallpaperItem};
use crate::scene_studio::{SceneStudioSession, has_inspectable_2d_scene, open_studio_session};
use crate::settings::{
    cache_root, generate_lan_device_id, generate_lan_pair_pin, is_valid_pair_pin,
    next_entropy_bytes,
};
use crate::we_bridge::resolve_wallpaper_asset_path;
use image::GenericImageView;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use rayon::prelude::*;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::net::{
    Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, ToSocketAddrs, UdpSocket,
};
use std::os::windows::io::FromRawSocket;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Networking::WinSock::{
    AF_INET, IN_ADDR, INVALID_SOCKET, IPPROTO_UDP, SO_REUSEADDR, SOCK_DGRAM, SOCKADDR,
    SOCKADDR_IN, SOL_SOCKET, WSACleanup, WSADATA, WSAStartup, bind, closesocket, gethostname,
    setsockopt, socket,
};

pub const LOCALSEND_MULTICAST_IP: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 88);
pub const LOCALSEND_DEFAULT_PORT: u16 = 53417;
pub const WALLPULL_LAN_CHANNEL: &str = "wallpull-lan-v2";
const LOCALSEND_VERSION: &str = "2.1";
const PEER_TTL_MS: u64 = 95_000;
const PEER_HEARTBEAT_STALE_MS: u64 = 25_000;
const PEER_MAX_MISSED_PROBES: u8 = 3;
const SESSION_TTL_MS: u64 = 1_800_000;
const STUDIO_CACHE_TTL: Duration = Duration::from_secs(300);
const MAX_ACTIVE_SESSIONS: usize = 32;
const MAX_SESSION_FILES: usize = 256;
const MAX_PAIR_FAILURE_IPS: usize = 256;
const MAX_LAN_UPLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_LAN_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_HTTP_THREADS: usize = 32;
const MAX_UDP_REPLY_THREADS: usize = 4;
const MAX_KEEPALIVE_REQS: usize = 128;

static ACTIVE_HTTP_THREADS: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_UDP_REPLY_THREADS: AtomicUsize = AtomicUsize::new(0);
static LAST_LAN_CACHE_PRUNE_MS: AtomicU64 = AtomicU64::new(0);
static TOK_SEQ: AtomicU64 = AtomicU64::new(1);

type KeyLocks = OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>>;
type EventCb = Arc<Mutex<Option<Box<dyn Fn(LocalSendEvent) + Send + Sync>>>>;
type ShaIndexEntry = (PathBuf, HashMap<String, (PathBuf, String)>);
type ProbeCache = OnceLock<Mutex<HashMap<String, (u64, u64, IosMp4Action)>>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSendDeviceInfo {
    pub alias: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_type: Option<String>,
    pub fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    #[serde(default)]
    pub download: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announce: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpull_channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSendPeer {
    pub fingerprint: String,
    pub alias: String,
    pub device_model: Option<String>,
    pub device_type: Option<String>,
    pub ip: String,
    pub port: u16,
    pub protocol: String,
    pub download: bool,
    pub is_wallpull_ipad: bool,
    pub last_seen_ms: u64,
    #[serde(skip)]
    pub missed_probes: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogAudioTrack {
    pub index: usize,
    pub name: String,
    pub file_name: String,
    pub mime_type: String,
    pub size: u64,
    #[serde(default)]
    pub is_embedded: bool,
    #[serde(skip_serializing)]
    pub source_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub id: String,
    pub workshop_id: String,
    pub title: String,
    #[serde(rename = "type")]
    pub media_type: String,
    pub resolution: Option<String>,
    pub duration: Option<String>,
    pub file_size: i64,
    pub color_bucket: Option<String>,
    pub file_name: String,
    pub mime_type: String,
    #[serde(default)]
    pub content_rating: String,
    #[serde(default)]
    pub has_preview_video: bool,
    #[serde(default)]
    pub has_scene_layers: bool,
    #[serde(default)]
    pub asset_count: usize,
    #[serde(default)]
    pub audio_tracks: Vec<CatalogAudioTrack>,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(skip_serializing)]
    pub source_path: String,
    #[serde(skip_serializing)]
    pub asset_paths: Vec<String>,
    #[serde(skip_serializing)]
    pub preview_path: String,
    #[serde(skip_serializing)]
    pub preview_video_path: Option<String>,
    #[serde(skip_serializing)]
    pub workshop_directory: String,
}

#[derive(Debug, Clone)]
pub enum TransferSource {
    File(PathBuf),
    Memory(Arc<Vec<u8>>),
}

#[derive(Debug, Clone)]
pub struct OutgoingTransferFile {
    pub id: String,
    pub file_name: String,
    pub mime_type: String,
    pub source: TransferSource,
    pub wallpull_target: String,
    pub wallpull_kind: String,
    pub wallpull_title: String,
    pub wallpull_resolution: Option<String>,
    pub wallpull_item_id: Option<String>,
    pub wallpull_has_scene_layers: bool,
    pub wallpull_content_rating: Option<String>,
}

#[derive(Debug, Clone)]
pub enum LocalSendEvent {
    PeersChanged,
    TrustUpdated(Vec<TrustedLanPeer>),
    FileReceived { message: String, destination: Option<String> },
    WallpaperImported { project_dir: String, title: String, sender_alias: String, apply_desktop: bool },
    RemoteApplyRequested { item_id: String, asset_index: Option<usize>, sender_alias: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendProgressInfo {
    pub title: String,
    pub stage: String,
    pub current: usize,
    pub total: usize,
    pub bytes_sent: u64,
    pub total_bytes: u64,
    pub bytes_per_second: u64,
}

#[derive(Debug)]
pub enum SendTransferError {
    PairingRequired,
    Message(String),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PrepareUploadRequest {
    info: LocalSendDeviceInfo,
    files: HashMap<String, IncomingFileDto>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct IncomingFileDto {
    id: String,
    file_name: String,
    size: u64,
    file_type: String,
    sha256: Option<String>,
    preview: Option<String>,
    metadata: Option<IncomingFileMetadata>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct IncomingFileMetadata {
    modified: Option<String>,
    accessed: Option<String>,
    wallpull_target: Option<String>,
    wallpull_kind: Option<String>,
    wallpull_title: Option<String>,
    wallpull_resolution: Option<String>,
    wallpull_item_id: Option<String>,
    wallpull_has_scene_layers: Option<bool>,
    wallpull_content_rating: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PrepareUploadResponse {
    session_id: String,
    files: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct PendingUploadFile {
    dto: IncomingFileDto,
    token: String,
    claimed: bool,
}

#[derive(Debug, Clone)]
struct UploadSession {
    sender_alias: String,
    files: HashMap<String, PendingUploadFile>,
    temp_paths: Vec<PathBuf>,
    created_at_ms: u64,
}

struct HubRuntimeState {
    enabled: bool,
    alias: String,
    export_dir: String,
    imported_dir: PathBuf,
    port: u16,
    fingerprint: String,
    pair_pin: String,
    trusted_peers: HashMap<String, TrustedLanPeer>,
    pair_failures: HashMap<String, Vec<Instant>>,
    peers: HashMap<String, LocalSendPeer>,
    known_endpoints: HashSet<(Ipv4Addr, u16)>,
    sessions: HashMap<String, UploadSession>,
    catalog: Vec<CatalogEntry>,
    catalog_by_id: HashMap<String, CatalogEntry>,
    catalog_json: Option<Arc<Vec<u8>>>,
    favorite_ids: HashSet<String>,
    studio_cache: Option<(String, Instant, Arc<SceneStudioSession>)>,
    imported_sha_cache: Option<ShaIndexEntry>,
}

pub struct LocalSendHub {
    state: Arc<RwLock<HubRuntimeState>>,
    stop: Arc<AtomicBool>,
    discovery_running: Arc<AtomicBool>,
    event_cb: EventCb,
}

struct WsaGuard(bool);
impl WsaGuard {
    fn enter() -> Result<Self, i32> {
        let mut wsa = WSADATA::default();
        // SAFETY: Valid WSADATA out-pointer; matched by WSACleanup in Drop when rc == 0.
        match unsafe { WSAStartup(0x0202, &mut wsa) } {
            0 => Ok(Self(true)),
            rc => Err(rc),
        }
    }
}
impl Drop for WsaGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Pairs with successful WSAStartup above.
            unsafe { let _ = WSACleanup(); }
        }
    }
}

struct ProgressReader<'a, R, F> {
    inner: R,
    on_delta: &'a mut F,
}
impl<R: Read, F: FnMut(u64)> Read for ProgressReader<'_, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 { (self.on_delta)(n as u64); }
        Ok(n)
    }
}

impl LocalSendHub {
    #[cfg(test)]
    pub fn start(
        enabled: bool,
        alias: &str,
        export_dir: &str,
        bind_sockets: bool,
        on_event: impl Fn(LocalSendEvent) + Send + Sync + 'static,
    ) -> Arc<Self> {
        let hub = Self::start_with_identity(
            enabled, alias, export_dir, &generate_lan_device_id(), &generate_lan_pair_pin(),
            &[], bind_sockets, on_event,
        );
        if let Ok(mut g) = hub.state.write() {
            g.imported_dir = Path::new(export_dir).join("ImportedWallpapers");
        }
        hub
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_with_identity(
        enabled: bool,
        alias: &str,
        export_dir: &str,
        device_id: &str,
        pair_pin: &str,
        trusted: &[TrustedLanPeer],
        bind_sockets: bool,
        on_event: impl Fn(LocalSendEvent) + Send + Sync + 'static,
    ) -> Arc<Self> {
        let fp = if device_id.trim().len() >= 16 { device_id.trim().to_string() } else { generate_lan_device_id() };
        let pin = if is_valid_pair_pin(pair_pin) { pair_pin.trim().to_string() } else { generate_lan_pair_pin() };
        let trusted_peers = trusted
            .iter()
            .filter(|t| !t.fingerprint.is_empty() && !t.incoming_token.is_empty())
            .map(|t| (t.fingerprint.clone(), t.clone()))
            .collect();

        let state = Arc::new(RwLock::new(HubRuntimeState {
            enabled, alias: clean_alias(alias), export_dir: export_dir.to_string(),
            imported_dir: crate::settings::imported_wallpapers_root(), port: 0,
            fingerprint: fp, pair_pin: pin, trusted_peers, pair_failures: HashMap::new(),
            peers: HashMap::new(), known_endpoints: HashSet::new(), sessions: HashMap::new(),
            catalog: Vec::new(), catalog_by_id: HashMap::new(), catalog_json: None,
            favorite_ids: HashSet::new(), studio_cache: None, imported_sha_cache: None,
        }));
        let hub = Arc::new(Self {
            state, stop: Arc::new(AtomicBool::new(false)),
            discovery_running: Arc::new(AtomicBool::new(false)),
            event_cb: Arc::new(Mutex::new(Some(Box::new(on_event)))),
        });
        if bind_sockets { hub.spawn_services(); }
        hub
    }

    pub fn clear_runtime_caches(&self) {
        if let Ok(mut g) = self.state.write() {
            g.studio_cache = None;
            g.imported_sha_cache = None;
        }
    }

    pub fn rotate_pair_pin(&self) -> String {
        let new_pin = generate_lan_pair_pin();
        if let Ok(mut g) = self.state.write() { g.pair_pin = new_pin.clone(); }
        new_pin
    }

    pub fn clear_trusted_peers(&self) -> Vec<TrustedLanPeer> {
        if let Ok(mut g) = self.state.write() { g.trusted_peers.clear(); }
        emit_event(&self.event_cb, LocalSendEvent::TrustUpdated(Vec::new()));
        emit_event(&self.event_cb, LocalSendEvent::PeersChanged);
        Vec::new()
    }

    pub fn update_config(&self, enabled: bool, alias: &str, export_dir: &str) {
        if let Ok(mut g) = self.state.write() {
            g.enabled = enabled;
            g.alias = clean_alias(alias);
            g.export_dir = export_dir.to_string();
        }
        if enabled { self.announce_multicast(); }
    }

    pub fn set_favorite_ids(&self, ids: &[String]) {
        let fav_set: HashSet<String> = ids.iter().cloned().collect();
        if let Ok(mut g) = self.state.write() {
            for e in &mut g.catalog { e.is_favorite = fav_set.contains(&e.id); }
            for e in g.catalog_by_id.values_mut() { e.is_favorite = fav_set.contains(&e.id); }
            g.catalog_json = serde_json::to_vec(&g.catalog).ok().map(Arc::new);
            g.favorite_ids = fav_set;
        }
    }

    pub fn update_catalog(&self, items: &[WallpaperItem]) {
        let fav_set = self.state.read().map(|g| g.favorite_ids.clone()).unwrap_or_default();
        let has_ffmpeg = crate::media::find_executable("ffmpeg.exe").is_some();
        let mut entries: Vec<CatalogEntry> = items
            .par_iter()
            .filter_map(|w| build_catalog_entry(w, &fav_set, has_ffmpeg))
            .collect();
        entries.sort_by_cached_key(|e| e.title.to_lowercase());
        let by_id: HashMap<String, CatalogEntry> = entries.iter().map(|e| (e.id.clone(), e.clone())).collect();
        let serialized = serde_json::to_vec(&entries).ok().map(Arc::new);
        if let Ok(mut g) = self.state.write() {
            g.catalog = entries;
            g.catalog_by_id = by_id;
            g.catalog_json = serialized;
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let port = self.state.read().map(|g| g.port).unwrap_or(0);
        if port > 0 {
            let _ = TcpStream::connect_timeout(
                &SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)),
                Duration::from_millis(80),
            );
        }
    }

    pub fn status_snapshot(&self) -> serde_json::Value {
        let now = now_ms();
        let (enabled, alias, port, fingerprint, pair_pin, peers_json, trusted_count) = {
            let mut g = self.state.write().unwrap_or_else(|e| e.into_inner());
            g.peers.retain(|_, p| !is_peer_expired(p, now));
            let mut list: Vec<LocalSendPeer> = g.peers.values().cloned().collect();
            list.sort_by(|a, b| b.is_wallpull_ipad.cmp(&a.is_wallpull_ipad).then_with(|| a.alias.to_lowercase().cmp(&b.alias.to_lowercase())));
            let enriched: Vec<serde_json::Value> = list.into_iter().map(|p| {
                let is_trusted = g.trusted_peers.get(&p.fingerprint).is_some_and(|t| !t.outgoing_token.is_empty() && !t.incoming_token.is_empty());
                let mut v = serde_json::to_value(&p).unwrap_or_else(|_| serde_json::json!({}));
                if let Some(obj) = v.as_object_mut() { obj.insert("isTrusted".into(), is_trusted.into()); }
                v
            }).collect();
            (g.enabled, g.alias.clone(), g.port, g.fingerprint.clone(), g.pair_pin.clone(), enriched, g.trusted_peers.len())
        };
        serde_json::json!({
            "enabled": enabled, "alias": alias, "port": port, "fingerprint": fingerprint,
            "pairPin": pair_pin, "trustedCount": trusted_count, "localIps": list_lan_ipv4s(), "peers": peers_json,
        })
    }

    pub fn peers_snapshot(&self) -> Vec<LocalSendPeer> {
        let now = now_ms();
        let mut g = self.state.write().unwrap_or_else(|e| e.into_inner());
        g.peers.retain(|_, p| !is_peer_expired(p, now));
        let mut list: Vec<LocalSendPeer> = g.peers.values().cloned().collect();
        list.sort_by(|a, b| b.is_wallpull_ipad.cmp(&a.is_wallpull_ipad).then_with(|| b.last_seen_ms.cmp(&a.last_seen_ms)));
        list
    }

    pub fn find_peer(&self, fingerprint: Option<&str>) -> Option<LocalSendPeer> {
        let peers = self.peers_snapshot();
        if let Some(fp) = fingerprint && let Some(found) = peers.iter().find(|p| p.fingerprint == fp) {
            return Some(found.clone());
        }
        peers.into_iter().find(|p| p.is_wallpull_ipad)
    }

    pub fn device_info(&self, announce: Option<bool>) -> LocalSendDeviceInfo {
        let g = self.state.read().unwrap_or_else(|e| e.into_inner());
        LocalSendDeviceInfo {
            alias: g.alias.clone(), version: LOCALSEND_VERSION.to_string(),
            device_model: Some("WallPull Windows".to_string()), device_type: Some("desktop".to_string()),
            fingerprint: g.fingerprint.clone(), port: (g.port > 0).then_some(g.port),
            protocol: Some("http".to_string()), download: true, announce,
            wallpull_channel: Some(WALLPULL_LAN_CHANNEL.to_string()),
        }
    }

    pub fn heartbeat_known_peers(&self) {
        let now = now_ms();
        cleanup_expired_sessions(&self.state, now);
        let (enabled, my_fp, targets) = {
            let g = self.state.read().unwrap_or_else(|e| e.into_inner());
            if !g.enabled { return; }
            let mut ep: HashMap<(Ipv4Addr, u16), String> = g.known_endpoints.iter().map(|&k| (k, "http".into())).collect();
            for p in g.peers.values() {
                if let Ok(ip) = p.ip.parse::<Ipv4Addr>() { ep.insert((ip, p.port), p.protocol.clone()); }
            }
            (g.enabled, g.fingerprint.clone(), ep.into_iter().map(|((ip, port), proto)| (ip, port, proto)).collect::<Vec<_>>())
        };
        if !enabled || targets.is_empty() {
            let changed = self.state.write().map(|mut g| {
                let before = g.peers.len();
                g.peers.retain(|_, p| !is_peer_expired(p, now));
                g.peers.len() != before
            }).unwrap_or(false);
            if changed { emit_event(&self.event_cb, LocalSendEvent::PeersChanged); }
            return;
        }

        let body = serde_json::to_vec(&self.device_info(None)).unwrap_or_default();
        let agent = build_lan_agent(Duration::from_millis(800), Duration::from_millis(1600));
        let mut any_changed = false;
        let mut failed = HashSet::new();
        for (ip, port, proto) in targets {
            let scheme = if proto.eq_ignore_ascii_case("https") { "https" } else { "http" };
            if let Ok((200, resp)) = lan_post_json(&agent, scheme, ip, port, "/api/localsend/v2/register", &body, None)
                && let Ok(peer_info) = serde_json::from_slice::<LocalSendDeviceInfo>(&resp)
            {
                if peer_info.fingerprint != my_fp && is_wallpull_device_info(&peer_info)
                    && upsert_peer(&self.state, peer_info, ip.to_string(), Some(port), Some(scheme), false)
                {
                    any_changed = true;
                }
                continue;
            }
            failed.insert((ip.to_string(), port));
        }

        {
            let check_now = now_ms();
            let mut g = self.state.write().unwrap_or_else(|e| e.into_inner());
            for p in g.peers.values_mut() {
                if failed.contains(&(p.ip.clone(), p.port)) { p.missed_probes = p.missed_probes.saturating_add(1); }
            }
            let before = g.peers.len();
            g.peers.retain(|_, p| !is_peer_expired(p, check_now));
            if g.peers.len() != before { any_changed = true; }
        }
        if any_changed { emit_event(&self.event_cb, LocalSendEvent::PeersChanged); }
    }

    pub fn announce_multicast(&self) {
        if !self.state.read().map(|g| g.enabled).unwrap_or(false) { return; }
        let Ok(payload) = serde_json::to_vec(&self.device_info(Some(true))) else { return };
        let target = SocketAddrV4::new(LOCALSEND_MULTICAST_IP, LOCALSEND_DEFAULT_PORT);
        for ip in list_lan_ipv4s().into_iter().chain(std::iter::once(Ipv4Addr::UNSPECIFIED)) {
            if let Ok(sock) = UdpSocket::bind(SocketAddrV4::new(ip, 0)) {
                let _ = sock.set_multicast_ttl_v4(2);
                let _ = sock.send_to(&payload, target);
            }
        }
    }

    pub fn refresh_discovery(&self) {
        self.announce_multicast();
        if self.discovery_running.compare_exchange(false, true, Ordering::SeqCst, Ordering::Relaxed).is_err() {
            return;
        }
        let (state, cb, stop, running, info) = (
            self.state.clone(), self.event_cb.clone(), self.stop.clone(),
            self.discovery_running.clone(), self.device_info(None),
        );
        std::thread::spawn(move || {
            struct Reset(Arc<AtomicBool>);
            impl Drop for Reset { fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); } }
            let _reset = Reset(running);
            let body = serde_json::to_vec(&info).unwrap_or_default();
            let my_fp = info.fingerprint;

            let mut host_ips = Vec::new();
            let mut seen = HashSet::new();
            for lan_ip in list_lan_ipv4s() {
                let o = lan_ip.octets();
                for host in 1u8..=254 {
                    let ip = Ipv4Addr::new(o[0], o[1], o[2], host);
                    if ip != lan_ip && seen.insert(ip) { host_ips.push(ip); }
                }
            }
            if host_ips.is_empty() { return; }

            let found_any = AtomicBool::new(false);
            let fallback_hosts: Mutex<Vec<Ipv4Addr>> = Mutex::new(Vec::new());
            let chunk_size = host_ips.len().div_ceil(64usize.min(host_ips.len()));
            std::thread::scope(|s| {
                for chunk in host_ips.chunks(chunk_size.max(1)) {
                    let (body, fp, st, sp, fa, fb) = (&body, &my_fp, &state, &stop, &found_any, &fallback_hosts);
                    s.spawn(move || {
                        let agent = build_lan_agent(Duration::from_millis(220), Duration::from_millis(450));
                        for &ip in chunk {
                            if sp.load(Ordering::Relaxed) { return; }
                            match probe_register_endpoint(&agent, ip, LOCALSEND_DEFAULT_PORT, body) {
                                ProbeOutcome::Found(peer_info, proto) => {
                                    if peer_info.fingerprint != *fp
                                        && upsert_peer(st, peer_info, ip.to_string(), Some(LOCALSEND_DEFAULT_PORT), Some(proto), false)
                                    {
                                        fa.store(true, Ordering::Relaxed);
                                    }
                                }
                                ProbeOutcome::HostAlivePortClosed => {
                                    if let Ok(mut g) = fb.lock() { g.push(ip); }
                                }
                                ProbeOutcome::Unreachable => {}
                            }
                        }
                    });
                }
            });

            let mut extra_ips = fallback_hosts.into_inner().unwrap_or_default();
            if let Ok(g) = state.read() {
                extra_ips.extend(g.known_endpoints.iter().map(|&(ip, _)| ip));
            }
            extra_ips.sort_unstable();
            extra_ips.dedup();
            if !extra_ips.is_empty() && !stop.load(Ordering::Relaxed) {
                let chunk_size = extra_ips.len().div_ceil(16usize.min(extra_ips.len()));
                std::thread::scope(|s| {
                    for chunk in extra_ips.chunks(chunk_size.max(1)) {
                        let (body, fp, st, sp, fa) = (&body, &my_fp, &state, &stop, &found_any);
                        s.spawn(move || {
                            let agent = build_lan_agent(Duration::from_millis(220), Duration::from_millis(450));
                            for &ip in chunk {
                                for offset in 1..=5u16 {
                                    if sp.load(Ordering::Relaxed) { return; }
                                    let port = LOCALSEND_DEFAULT_PORT + offset;
                                    if let ProbeOutcome::Found(peer_info, proto) = probe_register_endpoint(&agent, ip, port, body) {
                                        if peer_info.fingerprint != *fp
                                            && upsert_peer(st, peer_info, ip.to_string(), Some(port), Some(proto), false)
                                        {
                                            fa.store(true, Ordering::Relaxed);
                                        }
                                        break;
                                    }
                                }
                            }
                        });
                    }
                });
            }
            if found_any.load(Ordering::Relaxed) { emit_event(&cb, LocalSendEvent::PeersChanged); }
        });
    }

    pub fn pair_with_peer(&self, peer: &LocalSendPeer, pin: &str) -> Result<String, String> {
        let pin = pin.trim();
        if !is_valid_pair_pin(pin) { return Err("请输入 4 位数字配对码".to_string()); }
        let client_token = generate_hex_token_32();
        let req_bytes = serde_json::to_vec(&serde_json::json!({
            "info": self.device_info(None), "pin": pin, "clientToken": client_token,
        })).map_err(|e| e.to_string())?;
        let ip: Ipv4Addr = peer.ip.parse().map_err(|_| format!("设备 IP 无效：{}", peer.ip))?;
        let scheme = if peer.protocol.eq_ignore_ascii_case("https") { "https" } else { "http" };
        let agent = build_lan_agent(Duration::from_secs(5), Duration::from_secs(12));
        let (status, resp_bytes) = lan_post_json(&agent, scheme, ip, peer.port, "/api/localsend/v2/wallpull/pair", &req_bytes, None)
            .map_err(|e| format!("无法连接设备「{}」配对：{e}", peer.alias))?;
        match status {
            401 => return Err("配对码错误，请核对 iPad 上显示的 4 位数字".to_string()),
            429 => return Err("配对失败次数过多，请 1 分钟后再试".to_string()),
            s if !(200..300).contains(&s) => return Err(format!("设备「{}」拒绝配对（HTTP {s}）", peer.alias)),
            _ => {}
        }
        let parsed: serde_json::Value = serde_json::from_slice(&resp_bytes).map_err(|e| format!("解析配对响应失败：{e}"))?;
        let server_token = parsed.get("token").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
            .ok_or_else(|| "对端未返回配对凭证".to_string())?.to_string();
        let remote_fp = parsed.get("fingerprint").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
            .unwrap_or(&peer.fingerprint).to_string();
        let remote_alias = parsed.get("alias").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
            .unwrap_or(&peer.alias).to_string();

        let rec = TrustedLanPeer {
            fingerprint: remote_fp.clone(), alias: clean_alias(&remote_alias),
            incoming_token: client_token, outgoing_token: server_token,
            last_ip: peer.ip.clone(), last_port: peer.port,
        };
        let list = {
            let mut g = self.state.write().unwrap_or_else(|e| e.into_inner());
            if peer.fingerprint != remote_fp && !peer.fingerprint.is_empty() {
                g.trusted_peers.insert(peer.fingerprint.clone(), rec.clone());
            }
            g.trusted_peers.insert(remote_fp, rec);
            g.trusted_peers.values().cloned().collect()
        };
        emit_event(&self.event_cb, LocalSendEvent::TrustUpdated(list));
        emit_event(&self.event_cb, LocalSendEvent::PeersChanged);
        Ok(format!("已与「{remote_alias}」完成安全配对"))
    }

    #[cfg(test)]
    pub fn send_files_to_peer(&self, peer: &LocalSendPeer, files: &[OutgoingTransferFile]) -> Result<String, String> {
        self.send_files_to_peer_with_progress(peer, files, |_| {}).map_err(|e| match e {
            SendTransferError::PairingRequired => "需要首次 4 位配对码验证".to_string(),
            SendTransferError::Message(m) => m,
        })
    }

    pub fn send_files_to_peer_with_progress<F>(
        &self,
        peer: &LocalSendPeer,
        files: &[OutgoingTransferFile],
        mut on_progress: F,
    ) -> Result<String, SendTransferError>
    where
        F: FnMut(SendProgressInfo),
    {
        if files.is_empty() { return Err(SendTransferError::Message("没有可发送的文件。".to_string())); }
        let ip: Ipv4Addr = peer.ip.parse().map_err(|_| SendTransferError::Message(format!("设备 IP 无效：{}", peer.ip)))?;
        let scheme = if peer.protocol.eq_ignore_ascii_case("https") { "https" } else { "http" };
        let outgoing_token = self.state.read().ok()
            .and_then(|g| g.trusted_peers.get(&peer.fingerprint).map(|t| t.outgoing_token.clone()))
            .filter(|t| !t.is_empty());

        let metrics: Vec<(u64, String)> = files.par_iter()
            .map(|item| compute_source_metrics(&item.source))
            .collect::<Result<Vec<_>, _>>()
            .map_err(SendTransferError::Message)?;

        let mut file_dtos = HashMap::with_capacity(files.len());
        let mut sizes = HashMap::with_capacity(files.len());
        let mut grand_total_bytes = 0u64;
        for (item, (size, sha256)) in files.iter().zip(metrics) {
            sizes.insert(item.id.clone(), size);
            grand_total_bytes = grand_total_bytes.saturating_add(size);
            let mut meta = serde_json::Map::from_iter([
                ("wallpullTarget".into(), item.wallpull_target.clone().into()),
                ("wallpullKind".into(), item.wallpull_kind.clone().into()),
                ("wallpullTitle".into(), item.wallpull_title.clone().into()),
            ]);
            if let Some(r) = &item.wallpull_resolution { meta.insert("wallpullResolution".into(), r.clone().into()); }
            if let Some(id) = &item.wallpull_item_id { meta.insert("wallpullItemId".into(), id.clone().into()); }
            if item.wallpull_has_scene_layers { meta.insert("wallpullHasSceneLayers".into(), true.into()); }
            if let Some(r) = item.wallpull_content_rating.as_deref().filter(|s| !s.trim().is_empty()) {
                meta.insert("wallpullContentRating".into(), r.into());
            }
            file_dtos.insert(item.id.clone(), serde_json::json!({
                "id": item.id, "fileName": item.file_name, "size": size,
                "fileType": item.mime_type, "sha256": sha256, "metadata": meta,
            }));
        }

        let prep_bytes = serde_json::to_vec(&serde_json::json!({ "info": self.device_info(None), "files": file_dtos }))
            .map_err(|e| SendTransferError::Message(e.to_string()))?;
        let prep_agent = build_lan_agent(Duration::from_secs(6), Duration::from_secs(30));
        let (status, resp_bytes) = lan_post_json(&prep_agent, scheme, ip, peer.port, "/api/localsend/v2/prepare-upload", &prep_bytes, outgoing_token.as_deref())
            .map_err(|e| SendTransferError::Message(format!("无法连接设备「{}」({}:{})：{e}", peer.alias, peer.ip, peer.port)))?;
        match status {
            401 => { self.invalidate_outgoing_trust(&peer.fingerprint); return Err(SendTransferError::PairingRequired); }
            204 => return Ok(format!("{} 已确认无需重复传输。", peer.alias)),
            200 => {}
            s => return Err(SendTransferError::Message(format!("设备「{}」返回状态码 {s}。", peer.alias))),
        }
        let parsed: serde_json::Value = serde_json::from_slice(&resp_bytes)
            .map_err(|e| SendTransferError::Message(format!("解析设备响应失败：{e}")))?;
        let session_id = parsed.get("sessionId").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
            .ok_or_else(|| SendTransferError::Message("对端未返回有效的传输会话 ID。".to_string()))?.to_string();
        let accepted = parsed.get("files").and_then(|v| v.as_object())
            .ok_or_else(|| SendTransferError::Message("对端拒绝了本次传输请求。".to_string()))?;

        let upload_agent = build_lan_agent(Duration::from_secs(10), Duration::from_secs(600));
        let started_at = Instant::now();
        let mut last_emit: Option<Instant> = None;
        let mut bytes_sent = 0u64;
        let mut sent_count = 0usize;
        let total = files.len();

        for (idx, item) in files.iter().enumerate() {
            let Some(token) = accepted.get(&item.id).and_then(|v| v.as_str()) else { continue };
            let speed = |sent: u64| (sent as f64 / started_at.elapsed().as_secs_f64().max(0.1)) as u64;
            on_progress(SendProgressInfo {
                title: item.wallpull_title.clone(), stage: "sending".into(),
                current: idx + 1, total, bytes_sent, total_bytes: grand_total_bytes, bytes_per_second: speed(bytes_sent),
            });
            let url = format!(
                "{scheme}://{ip}:{}/api/localsend/v2/upload?sessionId={}&fileId={}&token={}",
                peer.port, urlencoding::encode(&session_id), urlencoding::encode(&item.id), urlencoding::encode(token)
            );
            let mut req = upload_agent.post(&url).set("Content-Type", "application/octet-stream");
            if let Some(tok) = outgoing_token.as_deref() { req = req.set("X-WallPull-Token", tok); }

            let map_ureq = |r: Result<ureq::Response, ureq::Error>| match r {
                Ok(_) => Ok(()),
                Err(ureq::Error::Status(code, _)) => Err(format!("对端返回 HTTP {code}")),
                Err(e) => Err(e.to_string()),
            };
            let res = match &item.source {
                TransferSource::Memory(bytes) => {
                    let r = map_ureq(req.set("Content-Length", &bytes.len().to_string()).send_bytes(bytes.as_slice()));
                    bytes_sent = bytes_sent.saturating_add(bytes.len() as u64);
                    r
                }
                TransferSource::File(path) => {
                    let size = *sizes.get(&item.id).unwrap_or(&0);
                    let f = File::open(path).map_err(|e| SendTransferError::Message(format!("打开待发文件失败：{e}")))?;
                    let mut on_delta = |delta: u64| {
                        bytes_sent = bytes_sent.saturating_add(delta);
                        if last_emit.is_none_or(|t| t.elapsed() >= Duration::from_millis(120)) {
                            last_emit = Some(Instant::now());
                            on_progress(SendProgressInfo {
                                title: item.wallpull_title.clone(), stage: "sending".into(),
                                current: idx + 1, total, bytes_sent, total_bytes: grand_total_bytes,
                                bytes_per_second: speed(bytes_sent),
                            });
                        }
                    };
                    let reader = ProgressReader { inner: BufReader::with_capacity(128 * 1024, f), on_delta: &mut on_delta };
                    map_ureq(req.set("Content-Length", &size.to_string()).send(reader))
                }
            };
            if let Err(err) = res {
                let cancel_agent = build_lan_agent(Duration::from_secs(2), Duration::from_secs(3));
                let _ = lan_post_json(&cancel_agent, scheme, ip, peer.port, &format!("/api/localsend/v2/cancel?sessionId={}", urlencoding::encode(&session_id)), &[], outgoing_token.as_deref());
                return Err(SendTransferError::Message(format!("发送到「{}」时中断：{err}", peer.alias)));
            }
            sent_count += 1;
        }

        if sent_count == 0 { return Err(SendTransferError::Message(format!("设备「{}」未接收任何文件。", peer.alias))); }
        touch_peer_by_ip(&self.state, &peer.ip);
        if files.iter().all(|f| f.wallpull_target == "clipboard") {
            Ok(format!("已通过 WallPull 跨端直传隔空推送到「{}」剪贴板，切去微信直接粘贴即可", peer.alias))
        } else if sent_count == 1 {
            Ok(format!("已通过 WallPull 跨端直传发送给「{}」：{}（{}）", peer.alias, files[0].wallpull_title, format_byte_size(grand_total_bytes as i64)))
        } else {
            Ok(format!("已通过 WallPull 跨端直传发送 {sent_count} 项到「{}」（共 {}）", peer.alias, format_byte_size(grand_total_bytes as i64)))
        }
    }

    fn invalidate_outgoing_trust(&self, fp: &str) {
        let updated = self.state.write().ok().and_then(|mut g| {
            let t = g.trusted_peers.get_mut(fp)?;
            if t.outgoing_token.is_empty() { return None; }
            t.outgoing_token.clear();
            Some(g.trusted_peers.values().cloned().collect())
        });
        if let Some(list) = updated {
            emit_event(&self.event_cb, LocalSendEvent::TrustUpdated(list));
            emit_event(&self.event_cb, LocalSendEvent::PeersChanged);
        }
    }

    fn spawn_services(self: &Arc<Self>) {
        for port in LOCALSEND_DEFAULT_PORT..=(LOCALSEND_DEFAULT_PORT + 5) {
            if let Ok(listener) = TcpListener::bind(("0.0.0.0", port)) {
                if let Ok(mut g) = self.state.write() { g.port = port; }
                let h = self.clone();
                std::thread::spawn(move || run_http_accept_loop(h, listener));
                break;
            }
        }
        let h_udp = self.clone();
        std::thread::spawn(move || run_udp_multicast_loop(h_udp));
        let h_beacon = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            if h_beacon.stop.load(Ordering::SeqCst) { return; }
            h_beacon.refresh_discovery();
            while !h_beacon.stop.load(Ordering::SeqCst) {
                h_beacon.announce_multicast();
                h_beacon.heartbeat_known_peers();
                for _ in 0..16 {
                    if h_beacon.stop.load(Ordering::SeqCst) { return; }
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        });
    }
}

fn build_catalog_entry(w: &WallpaperItem, fav_set: &HashSet<String>, has_ffmpeg: bool) -> Option<CatalogEntry> {
    let resolved = resolve_wallpaper_asset_path(w, None);
    let path = Path::new(&resolved);
    let has_scene_pkg = !w.workshop_directory.is_empty() && Path::new(&w.workshop_directory).join("scene.pkg").is_file();
    if !path.is_file() && !has_scene_pkg { return None; }

    let raw_name = path.file_name().and_then(|n| n.to_str()).map(String::from)
        .unwrap_or_else(|| format!("{}.bin", get_safe_file_name(&w.title, &w.workshop_id)));
    let ext_lower = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    let preview_video_path = w.preview_video_path.as_ref().filter(|p| Path::new(p).is_file()).cloned();
    let needs_ios_mp4 = w.item_type == "video" && !matches!(ext_lower.as_str(), "mp4" | "mov" | "m4v") && has_ffmpeg;
    let file_name = if needs_ios_mp4 {
        let stem = Path::new(&raw_name).file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("video");
        format!("{stem}.mp4")
    } else {
        raw_name
    };
    let mime_type = if needs_ios_mp4 { "video/mp4".to_string() } else { mime_for_path(path, &w.item_type) };
    let file_size = fs::metadata(path).map(|m| m.len() as i64).unwrap_or(w.file_size);
    let asset_paths: Vec<String> = w.asset_paths.as_ref()
        .map(|l| l.iter().filter(|p| has_scene_pkg || Path::new(p).is_file()).cloned().collect::<Vec<_>>())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![resolved.clone()]);
    let asset_count = asset_paths.len();
    let has_scene_layers = w.item_type == "image" && !w.workshop_directory.is_empty() && has_inspectable_2d_scene(&w.workshop_directory);
    let content_rating = if !w.workshop_directory.is_empty() {
        crate::scanner::inspect_workshop_extra(&w.workshop_directory).content_rating
    } else {
        "Everyone".to_string()
    };

    let mut audio_tracks = Vec::new();
    for raw_p in w.audio_paths.iter().flatten() {
        let tp = Path::new(raw_p);
        if !tp.is_file() && !has_scene_pkg { continue; }
        let ext = tp.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        let is_video_audio = matches!(ext.as_str(), "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v")
            || crate::media::detect_media_type(tp) == Some("video");
        if is_video_audio && !has_ffmpeg { continue; }
        let track_title = clean_track_title(raw_p);
        let safe_title = get_safe_file_name(if is_video_audio { &w.title } else { &track_title }, "bgm");
        let (out_name, out_mime) = if is_video_audio {
            (format!("{safe_title}.m4a"), "audio/mp4".to_string())
        } else if ext == "ogg" {
            (format!("{safe_title}.wav"), "audio/wav".to_string())
        } else {
            let actual = tp.file_name().and_then(|n| n.to_str()).map(String::from).unwrap_or_else(|| format!("{safe_title}.{ext}"));
            (actual, audio_mime_for_ext(&ext).to_string())
        };
        audio_tracks.push(CatalogAudioTrack {
            index: audio_tracks.len(),
            name: if is_video_audio { format!("{} (视频原声)", w.title) } else { track_title },
            file_name: out_name, mime_type: out_mime,
            size: fs::metadata(tp).map(|m| m.len()).unwrap_or(0),
            is_embedded: is_video_audio, source_path: raw_p.clone(),
        });
    }

    Some(CatalogEntry {
        id: w.id.clone(), workshop_id: w.workshop_id.clone(), title: w.title.clone(),
        media_type: w.item_type.clone(), resolution: w.resolution.clone(), duration: w.duration.clone(),
        file_size, color_bucket: w.color_bucket.clone(), file_name, mime_type, content_rating,
        has_preview_video: w.item_type == "video" && (preview_video_path.is_some() || has_ffmpeg),
        has_scene_layers, asset_count, audio_tracks, is_favorite: fav_set.contains(&w.id),
        source_path: resolved, asset_paths, preview_path: w.preview_path.clone(),
        preview_video_path, workshop_directory: w.workshop_directory.clone(),
    })
}

fn run_http_accept_loop(hub: Arc<LocalSendHub>, listener: TcpListener) {
    let _ = listener.set_nonblocking(false);
    while !hub.stop.load(Ordering::SeqCst) {
        let Ok((stream, remote_addr)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if hub.stop.load(Ordering::SeqCst) { break; }
        if ACTIVE_HTTP_THREADS.fetch_add(1, Ordering::SeqCst) >= MAX_HTTP_THREADS {
            ACTIVE_HTTP_THREADS.fetch_sub(1, Ordering::SeqCst);
            let mut rejected = stream;
            let _ = rejected.set_write_timeout(Some(Duration::from_secs(2)));
            let _ = write_json_error(&mut rejected, 503, "Server busy");
            continue;
        }
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        let h = hub.clone();
        std::thread::spawn(move || {
            struct Slot;
            impl Drop for Slot { fn drop(&mut self) { ACTIVE_HTTP_THREADS.fetch_sub(1, Ordering::SeqCst); } }
            let _s = Slot;
            let _ = handle_http_connection(&h, stream, remote_addr);
        });
    }
}

fn lookup_catalog_entry(hub: &LocalSendHub, stream: &mut TcpStream, query: &HashMap<String, String>) -> Result<Option<CatalogEntry>, String> {
    let Some(id) = query.get("id") else {
        write_json_error(stream, 400, "Missing id")?;
        return Ok(None);
    };
    let entry = hub.state.read().ok().and_then(|g| g.catalog_by_id.get(id).cloned());
    if entry.is_none() { write_json_error(stream, 404, "Not found")?; }
    Ok(entry)
}

fn handle_http_connection(hub: &LocalSendHub, mut stream: TcpStream, remote_addr: SocketAddr) -> Result<(), String> {
    let mut read_buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];

    for req_num in 0..MAX_KEEPALIVE_REQS {
        if hub.stop.load(Ordering::Relaxed) { break; }
        let timeout_secs = if req_num == 0 { 5 } else { 8 };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(timeout_secs)));
        let start = Instant::now();
        let header_end = loop {
            if let Some(pos) = find_subsequence(&read_buf, b"\r\n\r\n") { break pos + 4; }
            if start.elapsed() > Duration::from_secs(timeout_secs) {
                if req_num == 0 { write_json_error(&mut stream, 408, "Header read timeout")?; }
                return Ok(());
            }
            if read_buf.len() > 64 * 1024 {
                write_json_error(&mut stream, 431, "Headers too large")?;
                return Ok(());
            }
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(()),
                Ok(n) => read_buf.extend_from_slice(&chunk[..n]),
                Err(e) if req_num > 0 && matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::ConnectionReset) => return Ok(()),
                Err(e) => return Err(e.to_string()),
            }
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));

        let head_str = String::from_utf8_lossy(&read_buf[..header_end]).into_owned();
        let mut lines = head_str.lines();
        let mut parts = lines.next().unwrap_or("").split_whitespace();
        let method = parts.next().unwrap_or("").to_ascii_uppercase();
        let raw_target = parts.next().unwrap_or("/");
        let (path, query_str) = raw_target.split_once('?').unwrap_or((raw_target, ""));
        let query = parse_query_params(query_str);
        let headers: HashMap<String, String> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        let content_len = headers.get("content-length").and_then(|v| v.parse::<u64>().ok());
        let is_chunked = headers.get("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
        let is_bodyless_get = method == "GET" && !is_chunked && content_len.unwrap_or(0) == 0;
        let can_keepalive = is_bodyless_get
            && !headers.get("connection").is_some_and(|v| v.eq_ignore_ascii_case("close"))
            && req_num + 1 < MAX_KEEPALIVE_REQS;

        let leftover = if is_bodyless_get {
            read_buf.drain(..header_end);
            Vec::new()
        } else {
            let rem = read_buf[header_end..].to_vec();
            read_buf.clear();
            rem
        };

        if !hub.state.read().map(|g| g.enabled).unwrap_or(false) {
            write_json_error(&mut stream, 503, "LocalSend receiver disabled")?;
            return Ok(());
        }
        let is_public = matches!(
            (method.as_str(), path),
            ("GET", "/api/localsend/v2/info")
                | ("POST", "/api/localsend/v2/register")
                | ("POST", "/api/localsend/v2/wallpull/pair")
        );
        let authed_fp = if is_public {
            None
        } else {
            let Some(fp) = authorize_request(&hub.state, &headers, &query, None) else {
                write_json_error_code(&mut stream, 401, "PAIRING_REQUIRED", "需要首次 4 位配对码验证")?;
                return Ok(());
            };
            Some(fp)
        };

        let sender_ip = remote_addr.ip().to_string();
        let keep_conn = match (method.as_str(), path) {
            ("GET", "/api/localsend/v2/info") => {
                write_json_response(&mut stream, 200, &hub.device_info(None), can_keepalive)?;
                can_keepalive
            }
            ("POST", "/api/localsend/v2/register") => {
                let body = read_small_body(&mut stream, &leftover, content_len, is_chunked, 256 * 1024)?;
                let Ok(peer_info) = serde_json::from_slice::<LocalSendDeviceInfo>(&body) else {
                    write_json_error(&mut stream, 400, "Invalid register payload")?;
                    return Ok(());
                };
                let my_fp = hub.state.read().map(|g| g.fingerprint.clone()).unwrap_or_default();
                if peer_info.fingerprint != my_fp {
                    let auth_ok = authorize_request(&hub.state, &headers, &query, Some(&peer_info.fingerprint)).is_some();
                    if upsert_peer(&hub.state, peer_info, sender_ip, None, None, auth_ok) {
                        emit_event(&hub.event_cb, LocalSendEvent::PeersChanged);
                    }
                }
                write_json_response(&mut stream, 200, &hub.device_info(None), false)?;
                false
            }
            ("POST", "/api/localsend/v2/wallpull/pair") => {
                let body = read_small_body(&mut stream, &leftover, content_len, is_chunked, 128 * 1024)?;
                handle_pair_request(hub, &mut stream, &sender_ip, &body)?;
                false
            }
            ("POST", "/api/localsend/v2/prepare-upload") => {
                let body = read_small_body(&mut stream, &leftover, content_len, is_chunked, 8 * 1024 * 1024)?;
                handle_prepare_upload(hub, &mut stream, &sender_ip, authed_fp.as_deref(), &body)?;
                false
            }
            ("POST", "/api/localsend/v2/upload") => {
                handle_upload_request(hub, &mut stream, &sender_ip, &query, &leftover, content_len, is_chunked)?;
                false
            }
            ("POST", "/api/localsend/v2/cancel") => {
                if let Some(sid) = query.get("sessionId")
                    && let Ok(mut g) = hub.state.write()
                    && let Some(sess) = g.sessions.remove(sid)
                {
                    for p in sess.temp_paths { let _ = fs::remove_file(p); }
                }
                write_status_empty(&mut stream, 200, "OK")?;
                false
            }
            ("GET", "/api/localsend/v2/wallpull/catalog") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                let json_bytes = {
                    let g = hub.state.read().unwrap_or_else(|e| e.into_inner());
                    g.catalog_json.clone().unwrap_or_else(|| Arc::new(serde_json::to_vec(&g.catalog).unwrap_or_else(|_| b"[]".to_vec())))
                };
                write_raw_json_response(&mut stream, 200, &json_bytes, can_keepalive)?;
                can_keepalive
            }
            ("GET", "/api/localsend/v2/wallpull/thumb") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                if let Some(entry) = lookup_catalog_entry(hub, &mut stream, &query)? {
                    match get_or_build_lan_thumb(&entry) {
                        Ok(bytes) => { write_binary_response(&mut stream, "image/jpeg", &bytes, can_keepalive)?; can_keepalive }
                        Err(_) => { write_json_error(&mut stream, 404, "Thumbnail unavailable")?; false }
                    }
                } else { false }
            }
            ("GET", "/api/localsend/v2/wallpull/asset") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                if let Some(entry) = lookup_catalog_entry(hub, &mut stream, &query)? {
                    let idx = query.get("index").and_then(|s| s.parse::<usize>().ok());
                    let raw = PathBuf::from(idx.and_then(|i| entry.asset_paths.get(i)).map(String::as_str).unwrap_or(&entry.source_path));
                    crate::pkg::ensure_scene_file_materialized(&entry.workshop_id, &entry.workshop_directory, &raw);
                    let (serve_path, serve_mime) = if entry.media_type == "video" {
                        let cid = match idx { Some(i) if i > 0 => format!("{}_a{i}", entry.id), _ => entry.id.clone() };
                        match ensure_ios_compatible_mp4(&cid, &raw, None) {
                            Ok(mp4) => (mp4, "video/mp4".to_string()),
                            Err(msg) => { write_json_error(&mut stream, 500, &msg)?; return Ok(()); }
                        }
                    } else {
                        let m = mime_for_path(&raw, &entry.media_type);
                        (raw, m)
                    };
                    serve_file_with_range(&mut stream, &serve_path, &serve_mime, headers.get("range").map(String::as_str), can_keepalive)?
                } else { false }
            }
            ("GET", "/api/localsend/v2/wallpull/preview-video") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                if let Some(entry) = lookup_catalog_entry(hub, &mut stream, &query)? {
                    match ensure_lan_preview_video(&entry) {
                        Ok(clip) => serve_file_with_range(&mut stream, &clip, "video/mp4", headers.get("range").map(String::as_str), can_keepalive)?,
                        Err(_) => { write_json_error(&mut stream, 404, "Preview video unavailable")?; false }
                    }
                } else { false }
            }
            ("GET", "/api/localsend/v2/wallpull/audio") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                if let Some(entry) = lookup_catalog_entry(hub, &mut stream, &query)? {
                    let track_idx = query.get("track").and_then(|s| s.parse().ok()).unwrap_or(0);
                    let Some(track) = entry.audio_tracks.get(track_idx) else {
                        write_json_error(&mut stream, 404, "Audio track not found")?;
                        return Ok(());
                    };
                    let src = Path::new(&track.source_path);
                    crate::pkg::ensure_scene_file_materialized(&entry.workshop_id, &entry.workshop_directory, src);
                    let is_ogg = src.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ogg"));
                    let range = headers.get("range").map(String::as_str);
                    if track.is_embedded || crate::media::detect_media_type(src) == Some("video") {
                        match ensure_m4a_from_video(&entry.id, track_idx, src) {
                            Ok(p) => serve_file_with_range(&mut stream, &p, "audio/mp4", range, can_keepalive)?,
                            Err(e) => { write_json_error(&mut stream, 500, &format!("Video BGM extract failed: {e}"))?; false }
                        }
                    } else if is_ogg {
                        match ensure_wav_from_ogg(&entry.id, track_idx, src) {
                            Ok(p) => serve_file_with_range(&mut stream, &p, "audio/wav", range, can_keepalive)?,
                            Err(e) => { write_json_error(&mut stream, 500, &format!("Audio decode failed: {e}"))?; false }
                        }
                    } else {
                        serve_file_with_range(&mut stream, src, &track.mime_type, range, can_keepalive)?
                    }
                } else { false }
            }
            ("GET", "/api/localsend/v2/wallpull/studio/manifest") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                let Some(id) = query.get("id") else { write_json_error(&mut stream, 400, "Missing id")?; return Ok(()); };
                match get_or_open_lan_studio_session(hub, id) {
                    Ok(s) => { write_json_response(&mut stream, 200, &s.manifest, can_keepalive)?; can_keepalive }
                    Err(msg) => { write_json_error(&mut stream, 404, &msg)?; false }
                }
            }
            ("POST", "/api/localsend/v2/wallpull/studio/render") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                let body = read_small_body(&mut stream, &leftover, content_len, is_chunked, 2 * 1024 * 1024)?;
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct RenderReq { id: String, visible_layers: Vec<usize>, max_dimension: Option<i32>, preserve_transparency: Option<bool>, trim_bounds: Option<bool> }
                let Ok(req) = serde_json::from_slice::<RenderReq>(&body) else {
                    write_json_error(&mut stream, 400, "Invalid render payload")?;
                    return Ok(());
                };
                match get_or_open_lan_studio_session(hub, &req.id) {
                    Ok(s) => {
                        let vis: HashSet<usize> = req.visible_layers.into_iter().collect();
                        match s.render_subset_to_png_bytes(&vis, req.max_dimension.unwrap_or(2048), req.preserve_transparency.unwrap_or(true), req.trim_bounds.unwrap_or(false)) {
                            Ok((bytes, _)) => write_binary_response(&mut stream, "image/png", &bytes, false)?,
                            Err(msg) => write_json_error(&mut stream, 500, &msg)?,
                        }
                    }
                    Err(msg) => write_json_error(&mut stream, 404, &msg)?,
                }
                false
            }
            ("POST", "/api/localsend/v2/wallpull/remote-apply") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                let body = read_small_body(&mut stream, &leftover, content_len, is_chunked, 64 * 1024)?;
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct RemoteApplyReq { id: String, asset_index: Option<usize> }
                let Ok(req) = serde_json::from_slice::<RemoteApplyReq>(&body) else {
                    write_json_error(&mut stream, 400, "Invalid remote-apply payload")?;
                    return Ok(());
                };
                let item_id = req.id.trim().to_string();
                if item_id.is_empty() {
                    write_json_error(&mut stream, 400, "Missing wallpaper id")?;
                    return Ok(());
                }
                let sender_alias = {
                    let g = hub.state.read().unwrap_or_else(|e| e.into_inner());
                    authed_fp.as_deref()
                        .and_then(|fp| g.trusted_peers.get(fp).map(|p| p.alias.clone()))
                        .filter(|a| !a.trim().is_empty())
                        .unwrap_or_else(|| "WallPull iPad".to_string())
                };
                emit_event(&hub.event_cb, LocalSendEvent::RemoteApplyRequested {
                    item_id,
                    asset_index: req.asset_index,
                    sender_alias,
                });
                write_json_response(&mut stream, 200, &serde_json::json!({ "ok": true }), false)?;
                false
            }
            ("GET", "/api/localsend/v2/wallpull/studio/offline-bundle") => {
                touch_peer_by_ip(&hub.state, &sender_ip);
                let Some(id) = query.get("id") else { write_json_error(&mut stream, 400, "Missing id")?; return Ok(()); };
                match get_or_open_lan_studio_session(hub, id) {
                    Ok(s) => {
                        #[derive(Serialize)]
                        #[serde(rename_all = "camelCase")]
                        struct Bundle<'a> { manifest: &'a SceneLayerManifest, groups: Vec<OfflineGroupPayload> }
                        let groups = render_studio_offline_groups(&s);
                        write_json_response(&mut stream, 200, &Bundle { manifest: &s.manifest, groups }, can_keepalive)?;
                        can_keepalive
                    }
                    Err(msg) => { write_json_error(&mut stream, 404, &msg)?; false }
                }
            }
            _ => { write_json_error(&mut stream, 404, "Not Found")?; false }
        };
        if !keep_conn { break; }
    }
    Ok(())
}

fn handle_pair_request(hub: &LocalSendHub, stream: &mut TcpStream, sender_ip: &str, body: &[u8]) -> Result<(), String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PairReq { info: LocalSendDeviceInfo, pin: String, client_token: String }
    let Ok(req) = serde_json::from_slice::<PairReq>(body) else {
        return write_json_error(stream, 400, "Invalid pair payload");
    };
    if !is_wallpull_device_info(&req.info) || req.client_token.trim().len() < 16 {
        return write_json_error(stream, 403, "Rejected device");
    }

    enum Decision {
        RateLimited,
        InvalidPin,
        Accepted { server_token: String, my_fp: String, my_alias: String, trust_list: Vec<TrustedLanPeer> },
    }
    let decision = {
        let mut guard = hub.state.write().unwrap_or_else(|e| e.into_inner());
        let g = &mut *guard;
        let now = Instant::now();
        if g.pair_failures.len() >= MAX_PAIR_FAILURE_IPS && !g.pair_failures.contains_key(sender_ip) {
            g.pair_failures.retain(|_, list| { list.retain(|t| now.duration_since(*t) <= Duration::from_secs(60)); !list.is_empty() });
            if g.pair_failures.len() >= MAX_PAIR_FAILURE_IPS {
                return write_json_error_code(stream, 429, "RATE_LIMITED", "配对尝试过于频繁，请稍后再试");
            }
        }
        let fails = g.pair_failures.entry(sender_ip.to_string()).or_default();
        fails.retain(|t| now.duration_since(*t) <= Duration::from_secs(60));
        if fails.len() >= 8 {
            Decision::RateLimited
        } else if !constant_time_eq(req.pin.trim().as_bytes(), g.pair_pin.as_bytes()) {
            fails.push(now);
            Decision::InvalidPin
        } else {
            let server_token = generate_hex_token_32();
            let rec = TrustedLanPeer {
                fingerprint: req.info.fingerprint.clone(), alias: clean_alias(&req.info.alias),
                incoming_token: server_token.clone(), outgoing_token: req.client_token.trim().to_string(),
                last_ip: sender_ip.to_string(), last_port: req.info.port.filter(|&p| p > 0).unwrap_or(LOCALSEND_DEFAULT_PORT),
            };
            g.pair_failures.remove(sender_ip);
            g.trusted_peers.insert(rec.fingerprint.clone(), rec);
            Decision::Accepted {
                server_token, my_fp: g.fingerprint.clone(), my_alias: g.alias.clone(),
                trust_list: g.trusted_peers.values().cloned().collect(),
            }
        }
    };
    match decision {
        Decision::RateLimited => write_json_error_code(stream, 429, "RATE_LIMITED", "配对尝试过于频繁，请稍后再试"),
        Decision::InvalidPin => write_json_error_code(stream, 401, "INVALID_PIN", "配对码错误"),
        Decision::Accepted { server_token, my_fp, my_alias, trust_list } => {
            upsert_peer(&hub.state, req.info, sender_ip.to_string(), None, None, true);
            emit_event(&hub.event_cb, LocalSendEvent::TrustUpdated(trust_list));
            emit_event(&hub.event_cb, LocalSendEvent::PeersChanged);
            write_json_response(stream, 200, &serde_json::json!({
                "ok": true, "token": server_token, "fingerprint": my_fp, "alias": my_alias,
            }), false)
        }
    }
}

fn handle_prepare_upload(hub: &LocalSendHub, stream: &mut TcpStream, sender_ip: &str, authed_fp: Option<&str>, body: &[u8]) -> Result<(), String> {
    let Ok(req) = serde_json::from_slice::<PrepareUploadRequest>(body) else {
        return write_json_error(stream, 400, "Invalid prepare-upload payload");
    };
    if !is_wallpull_device_info(&req.info) { return write_json_error(stream, 403, "Only WallPull devices are permitted"); }
    if req.files.is_empty() { return write_status_empty(stream, 204, "No Content"); }
    if req.files.len() > MAX_SESSION_FILES { return write_json_error(stream, 413, "Too many files in single upload session"); }
    if req.files.values().any(|d| d.size == 0 || d.size > MAX_LAN_UPLOAD_BYTES) {
        return write_json_error(stream, 413, "File size exceeds limit or is empty");
    }

    cleanup_expired_sessions(&hub.state, now_ms());
    let session_id = format!("wp-{}", generate_token());
    let mut file_tokens = HashMap::with_capacity(req.files.len());
    let mut session_files = HashMap::with_capacity(req.files.len());
    for (fid, dto) in req.files {
        let tok = generate_token();
        file_tokens.insert(fid.clone(), tok.clone());
        session_files.insert(fid, PendingUploadFile { dto, token: tok, claimed: false });
    }
    let sender_alias = req.info.alias.clone();
    {
        let mut g = hub.state.write().unwrap_or_else(|e| e.into_inner());
        if g.sessions.len() >= MAX_ACTIVE_SESSIONS {
            return write_json_error(stream, 503, "Too many concurrent upload sessions");
        }
        g.sessions.insert(session_id.clone(), UploadSession {
            sender_alias, files: session_files, temp_paths: Vec::new(), created_at_ms: now_ms(),
        });
    }
    let same_peer_auth = authed_fp.is_some_and(|fp| fp == req.info.fingerprint);
    upsert_peer(&hub.state, req.info, sender_ip.to_string(), None, None, same_peer_auth);
    emit_event(&hub.event_cb, LocalSendEvent::PeersChanged);
    write_json_response(stream, 200, &PrepareUploadResponse { session_id, files: file_tokens }, false)
}

fn handle_upload_request(
    hub: &LocalSendHub,
    stream: &mut TcpStream,
    sender_ip: &str,
    query: &HashMap<String, String>,
    leftover: &[u8],
    content_len: Option<u64>,
    is_chunked: bool,
) -> Result<(), String> {
    let (Some(session_id), Some(file_id), Some(token)) = (query.get("sessionId").cloned(), query.get("fileId").cloned(), query.get("token").cloned()) else {
        return write_json_error(stream, 400, "Missing sessionId, fileId, or token");
    };
    let (pending, sender_alias, managed_root) = {
        let mut g = hub.state.write().unwrap_or_else(|e| e.into_inner());
        let imported_dir = g.imported_dir.clone();
        let Some(sess) = g.sessions.get_mut(&session_id) else { return write_json_error(stream, 403, "Invalid session"); };
        let sender_alias = sess.sender_alias.clone();
        let Some(item) = sess.files.get_mut(&file_id) else { return write_json_error(stream, 403, "Invalid fileId"); };
        if !constant_time_eq(item.token.as_bytes(), token.as_bytes()) { return write_json_error(stream, 403, "Invalid token"); }
        if item.claimed { return write_json_error(stream, 409, "File already uploading or completed"); }
        item.claimed = true;
        (item.clone(), sender_alias, imported_dir)
    };

    struct ClaimGuard<'a> { state: &'a Arc<RwLock<HubRuntimeState>>, sid: &'a str, fid: &'a str, active: bool }
    impl Drop for ClaimGuard<'_> {
        fn drop(&mut self) {
            if self.active && let Ok(mut g) = self.state.write() && let Some(s) = g.sessions.get_mut(self.sid) && let Some(i) = s.files.get_mut(self.fid) {
                i.claimed = false;
            }
        }
    }
    let mut claim_guard = ClaimGuard { state: &hub.state, sid: &session_id, fid: &file_id, active: true };

    let max_expected = pending.dto.size.min(MAX_LAN_UPLOAD_BYTES);
    if !is_chunked {
        match content_len {
            Some(cl) if cl == pending.dto.size && cl <= MAX_LAN_UPLOAD_BYTES => {}
            Some(_) => return write_json_error(stream, 413, "Content-Length mismatch or exceeds limit"),
            None => return write_json_error(stream, 411, "Content-Length required"),
        }
    }

    let tmp_dir = cache_root().join("localsend-tmp");
    let _ = fs::create_dir_all(&tmp_dir);
    let tmp_file = tmp_dir.join(format!("{}_{}.part", get_safe_file_name(&session_id, "s"), generate_token()));
    if let Ok(mut g) = hub.state.write() && let Some(s) = g.sessions.get_mut(&session_id) {
        s.temp_paths.push(tmp_file.clone());
    }
    let mut tmp_guard = TempFileGuard::new(tmp_file.clone());

    let (sha_hex, received_bytes) = match stream_body_to_file(stream, leftover, content_len, is_chunked, max_expected, &tmp_file) {
        Ok(res) => res,
        Err(e) => return write_json_error(stream, 400, &format!("Receive error: {e}")),
    };
    if is_chunked && pending.dto.size > 0 && received_bytes != pending.dto.size {
        return write_json_error(stream, 400, "Chunked upload size mismatch");
    }
    if let Some(exp) = pending.dto.sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) && !exp.eq_ignore_ascii_case(&sha_hex) {
        return write_json_error(stream, 422, "Checksum mismatch (sha256)");
    }

    let meta_target = pending.dto.metadata.as_ref().and_then(|m| m.wallpull_target.as_deref()).unwrap_or("vault");
    let is_img = pending.dto.file_type.starts_with("image/") || matches!(
        Path::new(&pending.dto.file_name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "heic" | "heif" | "avif")
    );

    if meta_target == "clipboard" && is_img {
        let clip_dir = cache_root().join("clipboard-staging");
        if let Err(err) = fs::create_dir_all(&clip_dir) { return write_json_error(stream, 500, &err.to_string()); }
        let raw_ext = Path::new(&pending.dto.file_name).extension().and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase).filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_else(|| "png".to_string());
        let staged = clip_dir.join(format!("clip-{}.{raw_ext}", generate_token()));
        if commit_temp_file_strict(&tmp_file, &staged).is_err() {
            return write_json_error(stream, 500, "Staging clipboard image failed");
        }
        tmp_guard.disarm();
        prune_dir_keep_newest(&clip_dir, Some(&staged), 2);
        if let Err(img_err) = copy_media_to_clipboard(&staged, true) {
            let mut clip_ok = false;
            if let Some(ffmpeg) = crate::media::find_executable("ffmpeg.exe") {
                let png_fb = clip_dir.join(format!("clip-{}.png", generate_token()));
                let mut args = crate::process_runner::os_args(["-y", "-i"]);
                args.push(staged.as_os_str().to_os_string());
                args.extend(crate::process_runner::os_args(["-frames:v", "1"]));
                args.push(png_fb.as_os_str().to_os_string());
                if matches!(crate::process_runner::run_status(&ffmpeg, &args, None, Duration::from_secs(15), None), Ok(true))
                    && png_fb.is_file() && copy_media_to_clipboard(&png_fb, true).is_ok()
                {
                    let _ = fs::remove_file(&staged);
                    prune_dir_keep_newest(&clip_dir, Some(&png_fb), 2);
                    clip_ok = true;
                } else {
                    let _ = fs::remove_file(&png_fb);
                }
            }
            if !clip_ok && copy_media_to_clipboard(&staged, false).is_err() {
                let _ = fs::remove_file(&staged);
                return write_json_error(stream, 500, &img_err);
            }
        }
        claim_guard.active = false;
        complete_session_file(&hub.state, &session_id, &file_id);
        touch_peer_by_ip(&hub.state, sender_ip);
        write_status_empty(stream, 200, "OK")?;
        emit_event(&hub.event_cb, LocalSendEvent::FileReceived {
            message: format!("已接收来自「{sender_alias}」的图片并写入剪贴板，可直接 Ctrl+V 发送"),
            destination: None,
        });
        return Ok(());
    }

    if let Err(err) = fs::create_dir_all(&managed_root) { return write_json_error(stream, 500, &err.to_string()); }
    let clean_name = sanitize_incoming_filename(&pending.dto.file_name);
    let fallback_title = Path::new(&clean_name).file_stem().and_then(|s| s.to_str()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("iPad 壁纸").to_string();
    let item_title = pending.dto.metadata.as_ref().and_then(|m| m.wallpull_title.as_deref()).map(str::trim).filter(|s| !s.is_empty()).map(String::from).unwrap_or(fallback_title);
    let content_rating = pending.dto.metadata.as_ref().and_then(|m| m.wallpull_content_rating.as_deref()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("Everyone").to_string();

    let imported_dir = if let Some(existing) = find_existing_imported_by_sha(&hub.state, &managed_root, &sha_hex) {
        existing
    } else {
        let folder_id = format!("99{:013}{:03}", now_ms() % 10_000_000_000_000, TOK_SEQ.fetch_add(1, Ordering::Relaxed) % 1000);
        let project_dir = managed_root.join(&folder_id);
        let persist: Result<(), String> = (|| {
            fs::create_dir_all(&project_dir).map_err(|e| e.to_string())?;
            let final_path = get_unique_destination_path(&project_dir, &clean_name);
            commit_temp_file_strict(&tmp_file, &final_path)?;
            tmp_guard.disarm();
            let stored_rel = final_path.file_name().and_then(|n| n.to_str()).unwrap_or(&clean_name);
            let media_type = if crate::media::detect_media_type(&final_path) == Some("video") { "video" } else { "image" };
            let pj_bytes = serde_json::to_vec_pretty(&serde_json::json!({
                "title": item_title, "file": stored_rel, "type": media_type,
                "contentrating": content_rating, "wallpullSource": sender_alias, "wallpullSha256": sha_hex,
            })).map_err(|e| e.to_string())?;
            let pj_tmp = project_dir.join("project.json.tmp");
            fs::write(&pj_tmp, &pj_bytes).map_err(|e| e.to_string())?;
            commit_temp_file_strict(&pj_tmp, &project_dir.join("project.json"))
        })();
        if let Err(err) = persist {
            let _ = fs::remove_dir_all(&project_dir);
            return write_json_error(stream, 500, &err);
        }
        record_imported_sha(&hub.state, &managed_root, &sha_hex, &project_dir, &item_title);
        (project_dir, item_title)
    };

    claim_guard.active = false;
    complete_session_file(&hub.state, &session_id, &file_id);
    touch_peer_by_ip(&hub.state, sender_ip);
    write_status_empty(stream, 200, "OK")?;
    emit_event(&hub.event_cb, LocalSendEvent::WallpaperImported {
        project_dir: crate::models::clean_path_str(&imported_dir.0),
        title: imported_dir.1,
        sender_alias,
        apply_desktop: meta_target == "desktop",
    });
    Ok(())
}

fn run_udp_multicast_loop(hub: Arc<LocalSendHub>) {
    let Ok(sock) = create_reuseaddr_udp_socket(LOCALSEND_DEFAULT_PORT) else { return };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = sock.set_multicast_loop_v4(false);
    let mut last_join: Option<Instant> = None;
    let mut last_reply: HashMap<(String, u16), Instant> = HashMap::new();
    let mut buf = [0u8; 8192];

    while !hub.stop.load(Ordering::SeqCst) {
        if last_join.is_none_or(|t| t.elapsed() >= Duration::from_secs(15)) {
            let ips = list_lan_ipv4s();
            for ip in &ips { let _ = sock.join_multicast_v4(&LOCALSEND_MULTICAST_IP, ip); }
            if ips.is_empty() { let _ = sock.join_multicast_v4(&LOCALSEND_MULTICAST_IP, &Ipv4Addr::UNSPECIFIED); }
            last_join = Some(Instant::now());
        }
        let Ok((n, src_addr)) = sock.recv_from(&mut buf) else { continue };
        let Ok((enabled, my_fp)) = hub.state.read().map(|g| (g.enabled, g.fingerprint.clone())) else { continue };
        if !enabled { continue; }
        let Ok(peer_info) = serde_json::from_slice::<LocalSendDeviceInfo>(&buf[..n]) else { continue };
        if peer_info.fingerprint == my_fp || !is_wallpull_device_info(&peer_info) { continue; }
        let peer_ip = src_addr.ip().to_string();
        let should_reply = peer_info.announce.unwrap_or(false);
        let peer_port = peer_info.port.unwrap_or(LOCALSEND_DEFAULT_PORT);
        let peer_proto = match peer_info.protocol.as_deref().unwrap_or("http").to_ascii_lowercase().as_str() {
            "https" => "https", "http" => "http", _ => continue,
        };
        if !(LOCALSEND_DEFAULT_PORT..=LOCALSEND_DEFAULT_PORT + 5).contains(&peer_port) { continue; }
        if upsert_peer(&hub.state, peer_info, peer_ip.clone(), None, None, false) {
            emit_event(&hub.event_cb, LocalSendEvent::PeersChanged);
        }
        if !should_reply { continue; }

        let now = Instant::now();
        if last_reply.len() >= 64 { last_reply.retain(|_, t| now.duration_since(*t) < Duration::from_secs(30)); }
        let key = (peer_ip.clone(), peer_port);
        if last_reply.get(&key).is_some_and(|t| now.duration_since(*t) < Duration::from_secs(3)) { continue; }
        if ACTIVE_UDP_REPLY_THREADS.fetch_add(1, Ordering::SeqCst) >= MAX_UDP_REPLY_THREADS {
            ACTIVE_UDP_REPLY_THREADS.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        last_reply.insert(key, now);
        let reply_bytes = serde_json::to_vec(&hub.device_info(None)).unwrap_or_default();
        let udp_reply_bytes = serde_json::to_vec(&hub.device_info(Some(false))).unwrap_or_default();
        std::thread::spawn(move || {
            struct Guard;
            impl Drop for Guard { fn drop(&mut self) { ACTIVE_UDP_REPLY_THREADS.fetch_sub(1, Ordering::SeqCst); } }
            let _g = Guard;
            let ok = peer_ip.parse::<Ipv4Addr>().ok().is_some_and(|ip| {
                let agent = build_lan_agent(Duration::from_millis(450), Duration::from_millis(800));
                lan_post_json(&agent, peer_proto, ip, peer_port, "/api/localsend/v2/register", &reply_bytes, None).is_ok()
            });
            if !ok && !udp_reply_bytes.is_empty() && let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
                let _ = s.send_to(&udp_reply_bytes, SocketAddrV4::new(LOCALSEND_MULTICAST_IP, LOCALSEND_DEFAULT_PORT));
            }
        });
    }
}

fn create_reuseaddr_udp_socket(port: u16) -> Result<UdpSocket, String> {
    let _wsa = WsaGuard::enter().map_err(|rc| format!("WSAStartup failed: {rc}"))?;
    // SAFETY: Standard WinSock IPv4 UDP socket with SO_REUSEADDR wrapped in std UdpSocket.
    unsafe {
        let sock = socket(AF_INET.0 as i32, SOCK_DGRAM, IPPROTO_UDP.0).map_err(|e| format!("socket failed: {e}"))?;
        if sock == INVALID_SOCKET { return Err("INVALID_SOCKET".to_string()); }
        let _ = setsockopt(sock, SOL_SOCKET, SO_REUSEADDR, Some(&1i32.to_ne_bytes()));
        let addr = SOCKADDR_IN { sin_family: AF_INET, sin_port: port.to_be(), sin_addr: IN_ADDR::default(), sin_zero: [0; 8] };
        if bind(sock, (&raw const addr).cast::<SOCKADDR>(), size_of::<SOCKADDR_IN>() as i32) != 0 {
            let _ = closesocket(sock);
            return Err("UDP bind failed".to_string());
        }
        Ok(UdpSocket::from_raw_socket(sock.0 as std::os::windows::io::RawSocket))
    }
}

pub fn list_lan_ipv4s() -> Vec<Ipv4Addr> {
    let mut set = HashSet::new();
    let _wsa = WsaGuard::enter().ok();
    let mut host_buf = [0u8; 256];
    // SAFETY: 256-byte writable buffer passed to WinSock gethostname.
    if unsafe { gethostname(&mut host_buf) } == 0 {
        let nul = host_buf.iter().position(|&b| b == 0).unwrap_or(host_buf.len());
        if let Ok(host) = std::str::from_utf8(&host_buf[..nul]) && let Ok(addrs) = (host, 0u16).to_socket_addrs() {
            for sa in addrs {
                if let SocketAddr::V4(v4) = sa && is_usable_lan_ipv4(*v4.ip()) { set.insert(*v4.ip()); }
            }
        }
    }
    if let Ok(probe) = UdpSocket::bind("0.0.0.0:0")
        && probe.connect(("239.255.77.88", LOCALSEND_DEFAULT_PORT)).is_ok()
        && let Ok(SocketAddr::V4(v4)) = probe.local_addr()
        && is_usable_lan_ipv4(*v4.ip())
    {
        set.insert(*v4.ip());
    }
    let mut list: Vec<Ipv4Addr> = set.into_iter().collect();
    list.sort_by_key(|ip| {
        let o = ip.octets();
        let rank = match (o[0], o[1]) { (192, 168) => 0, (10, _) => 1, (172, 16..=31) => 2, _ => 3 };
        (rank, u32::from(*ip))
    });
    list
}

fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || ip.is_link_local() || (o[0] == 198 && (o[1] == 18 || o[1] == 19)))
}

fn is_wallpull_device_info(info: &LocalSendDeviceInfo) -> bool {
    info.wallpull_channel.as_deref() == Some(WALLPULL_LAN_CHANNEL)
        || info.device_model.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("wallpull"))
}

fn is_peer_expired(peer: &LocalSendPeer, now_ms: u64) -> bool {
    let age = now_ms.saturating_sub(peer.last_seen_ms);
    age > PEER_TTL_MS || (peer.missed_probes >= PEER_MAX_MISSED_PROBES && age > PEER_HEARTBEAT_STALE_MS)
}

fn touch_peer_by_ip(state: &Arc<RwLock<HubRuntimeState>>, ip: &str) {
    let now = now_ms();
    if let Ok(g) = state.read() && !g.peers.values().any(|p| p.ip == ip && (p.missed_probes > 0 || now.saturating_sub(p.last_seen_ms) >= 2_000)) {
        return;
    }
    if let Ok(mut g) = state.write() {
        for p in g.peers.values_mut().filter(|p| p.ip == ip) {
            p.last_seen_ms = now;
            p.missed_probes = 0;
        }
    }
}

fn complete_session_file(state: &Arc<RwLock<HubRuntimeState>>, session_id: &str, file_id: &str) {
    if let Ok(mut g) = state.write() && g.sessions.get_mut(session_id).is_some_and(|s| { s.files.remove(file_id); s.files.is_empty() }) {
        g.sessions.remove(session_id);
    }
}

fn cleanup_expired_sessions(state: &Arc<RwLock<HubRuntimeState>>, now_ms: u64) {
    let stale_paths: Vec<PathBuf> = if let Ok(mut g) = state.write() {
        let expired: Vec<String> = g.sessions.iter().filter(|(_, s)| now_ms.saturating_sub(s.created_at_ms) > SESSION_TTL_MS).map(|(id, _)| id.clone()).collect();
        let mut paths = Vec::new();
        for sid in expired {
            if let Some(s) = g.sessions.remove(&sid) { paths.extend(s.temp_paths); }
        }
        let now_i = Instant::now();
        g.pair_failures.retain(|_, list| { list.retain(|t| now_i.duration_since(*t) <= Duration::from_secs(60)); !list.is_empty() });
        if g.studio_cache.as_ref().is_some_and(|(_, ts, _)| ts.elapsed() > STUDIO_CACHE_TTL) {
            g.studio_cache = None;
        }
        paths
    } else {
        Vec::new()
    };
    for p in stale_paths { let _ = fs::remove_file(p); }
}

fn cached_lan_ipv4s() -> Vec<Ipv4Addr> {
    static CACHE: OnceLock<Mutex<(Instant, Vec<Ipv4Addr>)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new((Instant::now() - Duration::from_secs(60), Vec::new())));
    if let Ok(mut g) = lock.lock() {
        if g.0.elapsed() < Duration::from_secs(15) && !g.1.is_empty() { return g.1.clone(); }
        let fresh = list_lan_ipv4s();
        *g = (Instant::now(), fresh.clone());
        return fresh;
    }
    list_lan_ipv4s()
}

fn upsert_peer(
    state: &Arc<RwLock<HubRuntimeState>>,
    info: LocalSendDeviceInfo,
    ip: String,
    port_override: Option<u16>,
    proto_override: Option<&str>,
    auth_verified: bool,
) -> bool {
    if !is_wallpull_device_info(&info) { return false; }
    if !cfg!(test) {
        let parsed = ip.parse::<Ipv4Addr>().ok();
        if ip == "127.0.0.1" || parsed.is_some_and(|v4| cached_lan_ipv4s().contains(&v4)) {
            return false;
        }
    }
    let port = port_override.or(info.port).filter(|&p| p > 0).unwrap_or(LOCALSEND_DEFAULT_PORT);
    let protocol = proto_override.or(info.protocol.as_deref())
        .map(|s| if s.eq_ignore_ascii_case("https") { "https" } else { "http" })
        .unwrap_or("http").to_string();
    let m = info.device_model.as_deref().map(str::to_ascii_lowercase).unwrap_or_default();
    let t = info.device_type.as_deref().map(str::to_ascii_lowercase).unwrap_or_default();
    let is_wallpull_ipad = m.contains("ipad") || t == "mobile" || (!m.contains("windows") && !m.contains("pc") && t != "desktop" && m.contains("wallpull"));
    let peer = LocalSendPeer {
        fingerprint: info.fingerprint.clone(), alias: info.alias, device_model: info.device_model,
        device_type: info.device_type, ip: ip.clone(), port, protocol, download: info.download,
        is_wallpull_ipad, last_seen_ms: now_ms(), missed_probes: 0,
    };

    let mut guard = state.write().unwrap_or_else(|e| e.into_inner());
    let g = &mut *guard;
    if let Some(trusted) = g.trusted_peers.get_mut(&peer.fingerprint) {
        if !auth_verified {
            let blocked = g.peers.get(&peer.fingerprint).map_or_else(
                || !trusted.last_ip.is_empty() && (trusted.last_ip != peer.ip || (trusted.last_port != 0 && trusted.last_port != peer.port)),
                |prev| prev.ip != peer.ip || prev.port != peer.port,
            );
            if blocked { return false; }
        } else {
            trusted.last_ip = peer.ip.clone();
            trusted.last_port = peer.port;
        }
    }
    if let Ok(parsed_ip) = ip.parse::<Ipv4Addr>() {
        if g.known_endpoints.len() >= 16 { g.known_endpoints.clear(); }
        g.known_endpoints.insert((parsed_ip, port));
    }
    g.peers.retain(|fp, prev| fp == &peer.fingerprint || prev.ip != peer.ip || prev.port != peer.port);
    let changed = g.peers.get(&peer.fingerprint).is_none_or(|prev| prev.alias != peer.alias || prev.ip != peer.ip || prev.port != peer.port || prev.protocol != peer.protocol);
    g.peers.insert(peer.fingerprint.clone(), peer);
    changed
}

fn emit_event(cb: &EventCb, event: LocalSendEvent) {
    if let Ok(g) = cb.lock() && let Some(f) = g.as_ref() { f(event); }
}

fn inflight_lock_for(map_cell: &KeyLocks, key: &str) -> Arc<Mutex<()>> {
    let mut g = map_cell.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner());
    if g.len() > 512 { g.retain(|_, arc| Arc::strong_count(arc) > 1); }
    g.entry(key.to_string()).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
}

fn thumb_decode_sema() -> &'static (Mutex<usize>, Condvar) {
    static SEMA: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
    SEMA.get_or_init(|| (Mutex::new(0usize), Condvar::new()))
}

fn source_cache_stamp(path: &Path) -> String {
    let Ok(meta) = fs::metadata(path) else { return "0".to_string() };
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{:x}-{mtime:x}", meta.len())
}

fn commit_temp_file_strict(tmp: &Path, dest: &Path) -> Result<(), String> {
    if fs::rename(tmp, dest).is_ok() { return Ok(()); }
    let _ = fs::remove_file(dest);
    if fs::rename(tmp, dest).is_ok() { return Ok(()); }
    if let Err(err) = fs::copy(tmp, dest) {
        let _ = fs::remove_file(dest);
        let _ = fs::remove_file(tmp);
        return Err(err.to_string());
    }
    let _ = fs::remove_file(tmp);
    Ok(())
}

struct TempFileGuard(Option<PathBuf>);
impl TempFileGuard {
    fn new(path: PathBuf) -> Self { Self(Some(path)) }
    fn disarm(&mut self) { self.0 = None; }
}
impl Drop for TempFileGuard {
    fn drop(&mut self) { if let Some(p) = self.0.take() { let _ = fs::remove_file(p); } }
}

fn get_or_build_cached_file<F>(locks: &KeyLocks, dir: &Path, cache_key: &str, ext: &str, min_bytes: u64, build: F) -> Result<PathBuf, String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    let _ = fs::create_dir_all(dir);
    let dest = dir.join(format!("{cache_key}.{ext}"));
    let is_valid = |p: &Path| fs::metadata(p).map(|m| m.is_file() && m.len() >= min_bytes).unwrap_or(false);
    if is_valid(&dest) { return Ok(dest); }
    let lock = inflight_lock_for(locks, cache_key);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if is_valid(&dest) { return Ok(dest); }
    let tmp = dir.join(format!("{cache_key}.{}.part.{ext}", generate_token()));
    let mut tmp_guard = TempFileGuard::new(tmp.clone());
    build(&tmp)?;
    if !is_valid(&tmp) { return Err("生成的缓存文件为空或损坏".to_string()); }
    commit_temp_file_strict(&tmp, &dest)?;
    tmp_guard.disarm();
    maybe_prune_lan_disk_caches();
    Ok(dest)
}

fn get_or_build_lan_thumb(entry: &CatalogEntry) -> Result<Vec<u8>, String> {
    static LOCKS: KeyLocks = OnceLock::new();
    let cand = if entry.media_type == "image" && Path::new(&entry.source_path).is_file() {
        Path::new(&entry.source_path)
    } else if !entry.preview_path.is_empty() && Path::new(&entry.preview_path).is_file() {
        Path::new(&entry.preview_path)
    } else {
        crate::pkg::ensure_scene_file_materialized(&entry.workshop_id, &entry.workshop_directory, Path::new(&entry.source_path));
        if Path::new(&entry.source_path).is_file() { Path::new(&entry.source_path) } else { return Err("No preview image".to_string()); }
    };
    let key = format!("{}_{}", get_safe_file_name(&entry.id, "thumb"), source_cache_stamp(cand));
    let dest = get_or_build_cached_file(&LOCKS, &cache_root().join("lan-thumbs-v2"), &key, "jpg", 1, |tmp| {
        let (mtx, cv) = thumb_decode_sema();
        {
            let mut active = mtx.lock().unwrap_or_else(|e| e.into_inner());
            while *active >= 4 { active = cv.wait(active).unwrap_or_else(|e| e.into_inner()); }
            *active += 1;
        }
        struct Rel;
        impl Drop for Rel {
            fn drop(&mut self) {
                let (m, cv) = thumb_decode_sema();
                let mut a = m.lock().unwrap_or_else(|e| e.into_inner());
                *a = a.saturating_sub(1);
                cv.notify_one();
            }
        }
        let _r = Rel;
        let img = load_oriented_image(cand)?;
        let (w, h) = img.dimensions();
        let resized = if w > 1280 || h > 1280 { img.resize(1280, 1280, FilterType::Triangle) } else { img };
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90).encode_image(&resized.to_rgb8()).map_err(|e| e.to_string())?;
        fs::write(tmp, &out).map_err(|e| e.to_string())
    })?;
    fs::read(dest).map_err(|e| e.to_string())
}

fn maybe_prune_lan_disk_caches() {
    let now = now_ms();
    let prev = LAST_LAN_CACHE_PRUNE_MS.load(Ordering::Relaxed);
    if now.saturating_sub(prev) < 60_000
        || LAST_LAN_CACHE_PRUNE_MS.compare_exchange(prev, now, Ordering::SeqCst, Ordering::Relaxed).is_err()
    {
        return;
    }
    std::thread::spawn(|| {
        let root = cache_root();
        let mut entries = Vec::new();
        let mut total_bytes = 0u64;
        for sub in ["lan-thumbs-v2", "lan-audio", "lan_ios_mp4_v2", "lan_preview_mp4_v3"] {
            let Ok(rd) = fs::read_dir(root.join(sub)) else { continue };
            for item in rd.flatten() {
                if let Ok(m) = item.metadata() && m.is_file() {
                    total_bytes = total_bytes.saturating_add(m.len());
                    entries.push((m.modified().unwrap_or(UNIX_EPOCH), m.len(), item.path()));
                }
            }
        }
        if total_bytes <= MAX_LAN_CACHE_BYTES { return; }
        let target = (MAX_LAN_CACHE_BYTES * 4) / 5;
        entries.sort_by_key(|(mt, _, _)| *mt);
        for (_, len, path) in entries {
            if total_bytes <= target { break; }
            if fs::remove_file(&path).is_ok() { total_bytes = total_bytes.saturating_sub(len); }
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OfflineGroupPayload {
    key: String,
    title: String,
    role: String,
    default_visible: bool,
    png_base64: String,
}

fn get_or_open_lan_studio_session(hub: &LocalSendHub, item_id: &str) -> Result<Arc<SceneStudioSession>, String> {
    static STUDIO_LOCKS: KeyLocks = OnceLock::new();
    let check = || -> Option<Arc<SceneStudioSession>> {
        let g = hub.state.read().ok()?;
        let (cid, ts, s) = g.studio_cache.as_ref()?;
        (cid == item_id && ts.elapsed() <= STUDIO_CACHE_TTL).then(|| s.clone())
    };
    if let Some(s) = check() { return Ok(s); }
    let lock = inflight_lock_for(&STUDIO_LOCKS, item_id);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = check() { return Ok(s); }

    let ws_dir = hub.state.read().map_err(|e| e.to_string())?.catalog_by_id.get(item_id).map(|e| e.workshop_directory.clone()).unwrap_or_default();
    if ws_dir.is_empty() { return Err("未找到对应的 2D 图层包目录".to_string()); }
    let session = Arc::new(open_studio_session(&Path::new(&ws_dir).join("scene.pkg")).ok_or_else(|| "当前壁纸不支持 2D 透视拆解".to_string())?);
    if let Ok(mut g) = hub.state.write() { g.studio_cache = Some((item_id.to_string(), Instant::now(), session.clone())); }
    Ok(session)
}

fn render_studio_offline_groups(session: &SceneStudioSession) -> Vec<OfflineGroupPayload> {
    let default_set: HashSet<usize> = session.manifest.layers.iter().filter(|l| l.default_visible).map(|l| l.index).collect();
    // Iterate groups sequentially so `studio_pool()` parallelizes each group without N-way cold-cache RAM spikes.
    session.manifest.groups.iter().filter_map(|group| {
        let mut vis: HashSet<usize> = group.layer_indices.iter().copied().filter(|i| default_set.contains(i)).collect();
        if vis.is_empty() { vis = group.layer_indices.iter().copied().collect(); }
        let (bytes, r) = session.render_subset_to_png_bytes(&vis, 1920, true, false).ok()?;
        if !r.has_pixels || bytes.is_empty() { return None; }
        Some(OfflineGroupPayload {
            key: group.key.clone(), title: group.title.clone(), role: group.role.clone(),
            default_visible: group.default_visible, png_base64: encode_base64(&bytes),
        })
    }).collect()
}

fn encode_base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for c in input.chunks(3) {
        let n = ((c[0] as u32) << 16) | ((c.get(1).copied().unwrap_or(0) as u32) << 8) | (c.get(2).copied().unwrap_or(0) as u32);
        out.push(T[((n >> 18) & 0x3F) as usize] as char);
        out.push(T[((n >> 12) & 0x3F) as usize] as char);
        out.push(if c.len() > 1 { T[((n >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if c.len() > 2 { T[(n & 0x3F) as usize] as char } else { '=' });
    }
    out
}

fn write_wav_pcm16_to_path<F>(dest: &Path, channels: u16, sample_rate: u32, mut write_samples: F) -> Result<(), String>
where
    F: FnMut(&mut BufWriter<File>) -> Result<u32, String>,
{
    let ch = channels.max(1);
    let sr = sample_rate.max(8000);
    let block_align = ch.checked_mul(2).ok_or_else(|| "WAV 声道参数溢出".to_string())?;
    let byte_rate = sr.checked_mul(block_align as u32).ok_or_else(|| "WAV 采样率参数溢出".to_string())?;
    let mut hdr = [0u8; 44];
    hdr[0..4].copy_from_slice(b"RIFF");
    hdr[8..12].copy_from_slice(b"WAVE");
    hdr[12..16].copy_from_slice(b"fmt ");
    hdr[16..20].copy_from_slice(&16u32.to_le_bytes());
    hdr[20..22].copy_from_slice(&1u16.to_le_bytes());
    hdr[22..24].copy_from_slice(&ch.to_le_bytes());
    hdr[24..28].copy_from_slice(&sr.to_le_bytes());
    hdr[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    hdr[32..34].copy_from_slice(&block_align.to_le_bytes());
    hdr[34..36].copy_from_slice(&16u16.to_le_bytes());
    hdr[36..40].copy_from_slice(b"data");

    let mut out = BufWriter::with_capacity(64 * 1024, File::create(dest).map_err(|e| e.to_string())?);
    out.write_all(&hdr).map_err(|e| e.to_string())?;
    let data_bytes = write_samples(&mut out)?;
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    let mut raw = fs::OpenOptions::new().write(true).open(dest).map_err(|e| e.to_string())?;
    raw.seek(SeekFrom::Start(4)).map_err(|e| e.to_string())?;
    raw.write_all(&(data_bytes + 36).to_le_bytes()).map_err(|e| e.to_string())?;
    raw.seek(SeekFrom::Start(40)).map_err(|e| e.to_string())?;
    raw.write_all(&data_bytes.to_le_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
fn write_wav_pcm16_from_samples(dest: &Path, channels: u16, sample_rate: u32, samples: impl Iterator<Item = i16>) -> Result<(), String> {
    let mut iter = samples;
    write_wav_pcm16_to_path(dest, channels, sample_rate, |out| {
        let mut data_bytes = 0u32;
        for s in iter.by_ref() {
            data_bytes = data_bytes.checked_add(2).filter(|&b| b <= u32::MAX - 36).ok_or_else(|| "WAV 音频长度超出 4GB 上限".to_string())?;
            out.write_all(&s.to_le_bytes()).map_err(|e| e.to_string())?;
        }
        Ok(data_bytes)
    })
}

fn ensure_wav_from_ogg(item_id: &str, track_idx: usize, src_ogg: &Path) -> Result<PathBuf, String> {
    static WAV_LOCKS: KeyLocks = OnceLock::new();
    if !src_ogg.is_file() { return Err("音频源文件不存在".to_string()); }
    let key = format!("{}_{track_idx}_{}", get_safe_file_name(item_id, "audio"), source_cache_stamp(src_ogg));
    get_or_build_cached_file(&WAV_LOCKS, &cache_root().join("lan-audio"), &key, "wav", 45, |tmp| {
        let mut srr = lewton::inside_ogg::OggStreamReader::new(File::open(src_ogg).map_err(|e| e.to_string())?)
            .map_err(|e| format!("解析 OGG 音频失败：{e:?}"))?;
        let (ch, sr) = (srr.ident_hdr.audio_channels as u16, srr.ident_hdr.audio_sample_rate);
        write_wav_pcm16_to_path(tmp, ch, sr, |out| {
            let mut data_bytes = 0u32;
            let mut buf = Vec::new();
            while let Some(pkt) = srr.read_dec_packet_itl().map_err(|e| format!("解码 OGG 音频帧失败：{e:?}"))? {
                let pb = pkt.len().checked_mul(2).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| "WAV 音频长度超出 4GB 上限".to_string())?;
                data_bytes = data_bytes.checked_add(pb).filter(|&b| b <= u32::MAX - 36).ok_or_else(|| "WAV 音频长度超出 4GB 上限".to_string())?;
                buf.clear();
                buf.reserve(pkt.len() * 2);
                for s in pkt { buf.extend_from_slice(&s.to_le_bytes()); }
                out.write_all(&buf).map_err(|e| e.to_string())?;
            }
            Ok(data_bytes)
        })
    })
}

fn ensure_m4a_from_video(item_id: &str, track_idx: usize, src_video: &Path) -> Result<PathBuf, String> {
    static M4A_LOCKS: KeyLocks = OnceLock::new();
    if !src_video.is_file() { return Err("视频源文件不存在".to_string()); }
    let key = format!("{}_{track_idx}_{}_m4a", get_safe_file_name(item_id, "audio"), source_cache_stamp(src_video));
    get_or_build_cached_file(&M4A_LOCKS, &cache_root().join("lan-audio"), &key, "m4a", 257, |tmp| {
        let ffmpeg = crate::media::find_executable("ffmpeg.exe").ok_or_else(|| "未找到 ffmpeg".to_string())?;
        let args = crate::process_runner::os_args([
            "-y", "-i", &src_video.to_string_lossy(), "-vn", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", &tmp.to_string_lossy(),
        ]);
        let out = crate::process_runner::run_output(&ffmpeg, &args, None, Duration::from_secs(120), None)?;
        if out.status.success() { Ok(()) } else { Err("提取视频音频失败".to_string()) }
    })
}

fn scan_imported_sha_index(managed_root: &Path) -> HashMap<String, (PathBuf, String)> {
    let mut index = HashMap::new();
    let Ok(entries) = fs::read_dir(managed_root) else { return index };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() { continue; }
        let Ok(bytes) = fs::read(dir.join("project.json")) else { continue };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
        let sha = val.get("wallpullSha256").and_then(|s| s.as_str()).map(str::trim).unwrap_or("");
        let rel = val.get("file").and_then(|s| s.as_str()).unwrap_or("");
        if !sha.is_empty() && !rel.is_empty() && dir.join(rel).is_file() {
            let title = val.get("title").and_then(|s| s.as_str()).unwrap_or("iPad 壁纸").to_string();
            index.insert(sha.to_ascii_lowercase(), (dir, title));
        }
    }
    index
}

fn find_existing_imported_by_sha(state: &Arc<RwLock<HubRuntimeState>>, managed_root: &Path, sha_hex: &str) -> Option<(PathBuf, String)> {
    let needle = sha_hex.trim().to_ascii_lowercase();
    if needle.is_empty() { return None; }
    if let Ok(g) = state.read() && let Some((root, map)) = &g.imported_sha_cache && root == managed_root {
        return map.get(&needle).filter(|(dir, _)| dir.join("project.json").is_file()).cloned();
    }
    let index = scan_imported_sha_index(managed_root);
    let found = index.get(&needle).cloned();
    if let Ok(mut g) = state.write() { g.imported_sha_cache = Some((managed_root.to_path_buf(), index)); }
    found
}

fn record_imported_sha(state: &Arc<RwLock<HubRuntimeState>>, managed_root: &Path, sha_hex: &str, project_dir: &Path, title: &str) {
    let needle = sha_hex.trim().to_ascii_lowercase();
    if !needle.is_empty() && let Ok(mut g) = state.write() && let Some((root, map)) = &mut g.imported_sha_cache && root == managed_root {
        map.insert(needle, (project_dir.to_path_buf(), title.to_string()));
    }
}

fn parse_ffprobe_fps(raw: &str) -> f64 {
    let t = raw.trim();
    if let Some((n, d)) = t.split_once('/') {
        let den = d.trim().parse::<f64>().unwrap_or(1.0);
        if den > 0.0 { n.trim().parse::<f64>().unwrap_or(0.0) / den } else { 0.0 }
    } else {
        t.parse::<f64>().unwrap_or(0.0)
    }
}

#[derive(Clone, Copy)]
enum IosMp4Action { Direct, RemuxHevcTag, TranscodeH264 }

fn inspect_mp4_for_ios(src_path: &Path) -> IosMp4Action {
    static PROBE_CACHE: ProbeCache = OnceLock::new();
    let sig = fs::metadata(src_path).ok().map(|m| {
        (m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0))
    });
    let key = src_path.to_string_lossy().into_owned();
    let cache = PROBE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((len, mt)) = sig && let Ok(g) = cache.lock() && let Some(&(cl, cm, act)) = g.get(&key) && cl == len && cm == mt {
        return act;
    }
    let act = inspect_mp4_for_ios_uncached(src_path);
    if let Some((len, mt)) = sig && let Ok(mut g) = cache.lock() {
        if g.len() > 2048 { g.clear(); }
        g.insert(key, (len, mt, act));
    }
    act
}

fn inspect_mp4_for_ios_uncached(src_path: &Path) -> IosMp4Action {
    let Some(ffprobe) = crate::media::find_executable("ffprobe.exe") else { return IosMp4Action::Direct };
    let mut args = crate::process_runner::os_args([
        "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,codec_tag_string,pix_fmt,r_frame_rate",
        "-of", "csv=p=0",
    ]);
    args.push(src_path.as_os_str().to_os_string());
    let Ok(out) = crate::process_runner::run_output(&ffprobe, &args, None, Duration::from_secs(10), None) else { return IosMp4Action::Direct };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = stdout.lines().next().unwrap_or("").split(',').map(str::trim).collect();
    if parts.len() < 4 { return IosMp4Action::Direct; }
    let (codec, tag, pix, fps_ok) = (parts[0].to_ascii_lowercase(), parts[1], parts[2].to_ascii_lowercase(), parse_ffprobe_fps(parts[3]) <= 62.0);
    if codec == "h264" && matches!(pix.as_str(), "yuv420p" | "yuvj420p") && fps_ok { return IosMp4Action::Direct; }
    if codec == "hevc" && matches!(pix.as_str(), "yuv420p" | "yuvj420p" | "yuv420p10le" | "") && fps_ok {
        return if tag.eq_ignore_ascii_case("hvc1") { IosMp4Action::Direct } else { IosMp4Action::RemuxHevcTag };
    }
    IosMp4Action::TranscodeH264
}

pub fn ensure_ios_compatible_mp4(item_id: &str, src_path: &Path, _fallback_preview: Option<&str>) -> Result<PathBuf, String> {
    static TRANSCODE_LOCKS: KeyLocks = OnceLock::new();
    if !src_path.is_file() { return Err("视频源文件不存在".to_string()); }
    let ext = src_path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    let action = if matches!(ext.as_str(), "mp4" | "mov" | "m4v") { inspect_mp4_for_ios(src_path) } else { IosMp4Action::TranscodeH264 };
    if matches!(action, IosMp4Action::Direct) { return Ok(src_path.to_path_buf()); }
    let key = format!("{}_{}", get_safe_file_name(item_id, "video"), source_cache_stamp(src_path));
    get_or_build_cached_file(&TRANSCODE_LOCKS, &cache_root().join("lan_ios_mp4_v2"), &key, "mp4", 1025, |tmp| {
        let ffmpeg = crate::media::find_executable("ffmpeg.exe").ok_or_else(|| "当前视频编码不被 iPad 原生支持，且电脑端未找到 ffmpeg.exe 转码组件。".to_string())?;
        let (src_s, tmp_s) = (src_path.to_string_lossy(), tmp.to_string_lossy());
        let args = if matches!(action, IosMp4Action::RemuxHevcTag) {
            crate::process_runner::os_args(["-y", "-i", &src_s, "-c", "copy", "-tag:v", "hvc1", "-movflags", "+faststart", &tmp_s])
        } else {
            crate::process_runner::os_args([
                "-y", "-i", &src_s, "-c:v", "libx264", "-preset", "veryfast", "-crf", "19", "-r", "60",
                "-pix_fmt", "yuv420p", "-movflags", "+faststart", "-c:a", "aac", "-b:a", "192k", &tmp_s,
            ])
        };
        if matches!(crate::process_runner::run_status(&ffmpeg, &args, None, Duration::from_secs(180), None), Ok(true)) {
            Ok(())
        } else {
            Err("视频转码为 iPad 兼容格式失败（可能编码异常或超时），已中止发送以避免损坏文件入库。".to_string())
        }
    })
}

fn ensure_lan_preview_video(entry: &CatalogEntry) -> Result<PathBuf, String> {
    static PREVIEW_LOCKS: KeyLocks = OnceLock::new();
    if entry.media_type != "video" { return Err("Not a video".to_string()); }
    let ffmpeg_opt = crate::media::find_executable("ffmpeg.exe");
    let existing = entry.preview_video_path.as_deref().map(Path::new).filter(|p| p.is_file());
    if let Some(p) = existing {
        let is_legacy = p.file_name().and_then(|n| n.to_str()).is_some_and(|s| s.contains("-square-") || s.contains("-480p-"));
        if !is_legacy || ffmpeg_opt.is_none() { return Ok(p.to_path_buf()); }
    }
    let src = Path::new(&entry.source_path);
    crate::pkg::ensure_scene_file_materialized(&entry.workshop_id, &entry.workshop_directory, src);
    if !src.is_file() { return existing.map(Path::to_path_buf).ok_or_else(|| "Source video missing".to_string()); }
    if let Some(ffmpeg) = ffmpeg_opt {
        let key = format!("{}_{}", get_safe_file_name(&entry.id, "prev"), source_cache_stamp(src));
        if let Ok(dest) = get_or_build_cached_file(&PREVIEW_LOCKS, &cache_root().join("lan_preview_mp4_v3"), &key, "mp4", 1025, |tmp| {
            let args = crate::process_runner::os_args([
                "-y", "-t", "12", "-i", &src.to_string_lossy(), "-an", "-vf", "scale='min(1280,iw)':-2",
                "-r", "30", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "21", "-pix_fmt", "yuv420p",
                "-movflags", "+faststart", &tmp.to_string_lossy(),
            ]);
            if matches!(crate::process_runner::run_status(&ffmpeg, &args, None, Duration::from_secs(45), None), Ok(true)) {
                Ok(())
            } else {
                Err("preview encode failed".to_string())
            }
        }) {
            return Ok(dest);
        }
    }
    if let Some(p) = existing { return Ok(p.to_path_buf()); }
    ensure_ios_compatible_mp4(&entry.id, src, None)
}

fn audio_mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "mp3" => "audio/mpeg", "wav" => "audio/wav", "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac", "ogg" => "audio/ogg", _ => "application/octet-stream",
    }
}

fn conn_hdr(keep_alive: bool) -> &'static str { if keep_alive { "keep-alive" } else { "close" } }

fn serve_file_with_range(stream: &mut TcpStream, path: &Path, mime_type: &str, range_header: Option<&str>, keep_alive: bool) -> Result<bool, String> {
    if !path.is_file() { write_json_error(stream, 404, "File not found")?; return Ok(false); }
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let total_len = file.metadata().map(|m| m.len()).map_err(|e| e.to_string())?;
    let (start, end, is_partial) = match range_header {
        Some(rh) => match parse_byte_range(rh, total_len) {
            Some((s, e)) => (s, e, true),
            None => {
                let hdr = format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total_len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                stream.write_all(hdr.as_bytes()).map_err(|e| e.to_string())?;
                return Ok(false);
            }
        },
        None => (0, total_len.saturating_sub(1), false),
    };
    let content_len = if total_len == 0 { 0 } else { end - start + 1 };
    let status = if is_partial { "HTTP/1.1 206 Partial Content" } else { "HTTP/1.1 200 OK" };
    let mut hdr = format!(
        "{status}\r\nContent-Type: {mime_type}\r\nAccept-Ranges: bytes\r\nContent-Length: {content_len}\r\nCache-Control: no-store\r\nConnection: {}\r\n",
        conn_hdr(keep_alive)
    );
    if is_partial { hdr.push_str(&format!("Content-Range: bytes {start}-{end}/{total_len}\r\n")); }
    hdr.push_str("\r\n");
    stream.write_all(hdr.as_bytes()).map_err(|e| e.to_string())?;
    if content_len > 0 {
        file.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
        let mut rem = content_len;
        let mut buf = [0u8; 128 * 1024];
        while rem > 0 {
            let take = (rem as usize).min(buf.len());
            let n = file.read(&mut buf[..take]).map_err(|e| e.to_string())?;
            if n == 0 { return Ok(false); }
            stream.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            rem -= n as u64;
        }
    }
    stream.flush().map_err(|e| e.to_string())?;
    Ok(keep_alive)
}

fn parse_byte_range(header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 { return None; }
    let (s, e) = header.trim().strip_prefix("bytes=")?.split(',').next()?.trim().split_once('-')?;
    if s.is_empty() {
        let suffix: u64 = e.trim().parse().ok()?;
        return (suffix > 0).then(|| (total_len.saturating_sub(suffix), total_len - 1));
    }
    let start: u64 = s.trim().parse().ok()?;
    if start >= total_len { return None; }
    let end = if e.trim().is_empty() { total_len - 1 } else { e.trim().parse::<u64>().ok()?.min(total_len - 1) };
    (end >= start).then_some((start, end))
}

fn read_bounded_line<R: std::io::BufRead>(reader: &mut R, max_len: usize) -> Result<String, String> {
    let mut buf = Vec::with_capacity(64);
    let n = std::io::BufRead::read_until(&mut reader.take((max_len + 1) as u64), b'\n', &mut buf).map_err(|e| e.to_string())?;
    if n == 0 { return Err("Unexpected EOF while reading chunk header".to_string()); }
    if buf.len() > max_len { return Err("Chunk header line too long".to_string()); }
    String::from_utf8(buf).map_err(|_| "Invalid UTF-8 in chunk header".to_string())
}

fn stream_body_to_file(stream: &mut TcpStream, leftover: &[u8], content_len: Option<u64>, is_chunked: bool, max_bytes: u64, dest: &Path) -> Result<(String, u64), String> {
    let mut out = BufWriter::with_capacity(256 * 1024, File::create(dest).map_err(|e| e.to_string())?);
    let mut hasher = Sha256::new();
    let mut reader = std::io::Read::chain(std::io::Cursor::new(leftover), stream);
    let mut received = 0u64;
    let mut buf = [0u8; 128 * 1024];

    if is_chunked {
        let mut br = BufReader::with_capacity(128 * 1024, reader);
        loop {
            let line = read_bounded_line(&mut br, 128)?;
            let sz = usize::from_str_radix(line.trim().split(';').next().unwrap_or("").trim(), 16)
                .map_err(|_| "Invalid chunk size".to_string())?;
            if sz == 0 { break; }
            if received.checked_add(sz as u64).is_none_or(|t| t > max_bytes) {
                return Err("Upload exceeds declared/maximum byte limit".to_string());
            }
            let mut rem = sz;
            while rem > 0 {
                let take = rem.min(buf.len());
                br.read_exact(&mut buf[..take]).map_err(|e| e.to_string())?;
                hasher.update(&buf[..take]);
                out.write_all(&buf[..take]).map_err(|e| e.to_string())?;
                rem -= take;
                received += take as u64;
            }
            let mut crlf = [0u8; 2];
            br.read_exact(&mut crlf).map_err(|e| e.to_string())?;
            if crlf != *b"\r\n" { return Err("Malformed chunk terminator".to_string()); }
        }
    } else if let Some(mut rem) = content_len {
        if rem > max_bytes { return Err("Upload exceeds declared/maximum byte limit".to_string()); }
        while rem > 0 {
            let take = (rem as usize).min(buf.len());
            let n = reader.read(&mut buf[..take]).map_err(|e| e.to_string())?;
            if n == 0 { return Err("Unexpected EOF before Content-Length completed".to_string()); }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            rem -= n as u64;
            received += n as u64;
        }
    } else {
        return Err("Content-Length required".to_string());
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok((hex::encode(hasher.finalize()), received))
}

fn read_small_body(stream: &mut TcpStream, leftover: &[u8], content_len: Option<u64>, is_chunked: bool, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut reader = std::io::Read::chain(std::io::Cursor::new(leftover), stream);
    let mut data = Vec::new();
    if is_chunked {
        let mut br = BufReader::new(reader);
        loop {
            let line = read_bounded_line(&mut br, 128)?;
            let sz = usize::from_str_radix(line.trim().split(';').next().unwrap_or("").trim(), 16).map_err(|_| "Invalid chunk".to_string())?;
            if sz == 0 { break; }
            let next = data.len().checked_add(sz).filter(|&n| n <= max_bytes).ok_or_else(|| "Payload too large".to_string())?;
            let start = data.len();
            data.resize(next, 0);
            br.read_exact(&mut data[start..]).map_err(|e| e.to_string())?;
            let mut crlf = [0u8; 2];
            br.read_exact(&mut crlf).map_err(|e| e.to_string())?;
            if crlf != *b"\r\n" { return Err("Malformed chunk terminator".to_string()); }
        }
    } else if let Some(len) = content_len {
        let n = usize::try_from(len).ok().filter(|&n| n <= max_bytes).ok_or_else(|| "Payload too large".to_string())?;
        data.resize(n, 0);
        reader.read_exact(&mut data).map_err(|e| e.to_string())?;
    }
    Ok(data)
}

fn compute_source_metrics(source: &TransferSource) -> Result<(u64, String), String> {
    let mut hasher = Sha256::new();
    match source {
        TransferSource::Memory(bytes) => { hasher.update(bytes.as_slice()); Ok((bytes.len() as u64, hex::encode(hasher.finalize()))) }
        TransferSource::File(path) => {
            if !path.is_file() { return Err(format!("源文件不存在：{}", path.display())); }
            let mut f = File::open(path).map_err(|e| e.to_string())?;
            let len = f.metadata().map(|m| m.len()).map_err(|e| e.to_string())?;
            let mut buf = [0u8; 128 * 1024];
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 { break; }
                hasher.update(&buf[..n]);
            }
            Ok((len, hex::encode(hasher.finalize())))
        }
    }
}

#[derive(Debug)]
struct AcceptLanSelfSignedCert;
impl ServerCertVerifier for AcceptLanSelfSignedCert {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], server_name: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let ok = matches!(server_name, ServerName::IpAddress(rustls::pki_types::IpAddr::V4(v4)) if {
            let ip = Ipv4Addr::from(*v4);
            ip.is_private() || ip.is_link_local() || ip.is_loopback()
        });
        if ok { Ok(ServerCertVerified::assertion()) } else { Err(rustls::Error::InvalidCertificate(rustls::CertificateError::NotValidForName)) }
    }
    fn verify_tls12_signature(&self, msg: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(msg, cert, dss, &rustls::crypto::ring::default_provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, msg: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(msg, cert, dss, &rustls::crypto::ring::default_provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
    }
}

fn lan_tls_config() -> Option<&'static Arc<rustls::ClientConfig>> {
    static TLS_CFG: OnceLock<Option<Arc<rustls::ClientConfig>>> = OnceLock::new();
    TLS_CFG.get_or_init(|| {
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions().ok()?.dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptLanSelfSignedCert)).with_no_client_auth();
        Some(Arc::new(cfg))
    }).as_ref()
}

fn build_lan_agent(connect_timeout: Duration, io_timeout: Duration) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new()
        .timeout_connect(connect_timeout).timeout_read(io_timeout).timeout_write(io_timeout)
        .try_proxy_from_env(false);
    if let Some(tls) = lan_tls_config() { b = b.tls_config(tls.clone()); }
    b.build()
}

fn read_ureq_body(resp: ureq::Response, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    resp.into_reader().take((max_bytes + 1) as u64).read_to_end(&mut out).map_err(|e| e.to_string())?;
    if out.len() > max_bytes { return Err("Response too large".to_string()); }
    Ok(out)
}

fn lan_post_json(agent: &ureq::Agent, scheme: &str, ip: Ipv4Addr, port: u16, path: &str, json_body: &[u8], auth_token: Option<&str>) -> Result<(u16, Vec<u8>), String> {
    let mut req = agent.post(&format!("{scheme}://{ip}:{port}{path}"))
        .set("Content-Type", "application/json")
        .set("Content-Length", &json_body.len().to_string());
    if let Some(tok) = auth_token.filter(|s| !s.is_empty()) { req = req.set("X-WallPull-Token", tok); }
    match req.send_bytes(json_body) {
        Ok(resp) => {
            let st = resp.status();
            let body = if st == 204 { Vec::new() } else { read_ureq_body(resp, 8 * 1024 * 1024)? };
            Ok((st, body))
        }
        Err(ureq::Error::Status(st, resp)) => Ok((st, read_ureq_body(resp, 1024 * 1024).unwrap_or_default())),
        Err(ureq::Error::Transport(t)) => Err(t.to_string()),
    }
}

enum ProbeOutcome { Found(LocalSendDeviceInfo, &'static str), HostAlivePortClosed, Unreachable }

fn probe_register_endpoint(agent: &ureq::Agent, ip: Ipv4Addr, port: u16, body: &[u8]) -> ProbeOutcome {
    match TcpStream::connect_timeout(&SocketAddr::V4(SocketAddrV4::new(ip, port)), Duration::from_millis(180)) {
        Ok(s) => drop(s),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return ProbeOutcome::HostAlivePortClosed,
        Err(_) => return ProbeOutcome::Unreachable,
    }
    for scheme in ["http", "https"] {
        if let Ok((200, bytes)) = lan_post_json(agent, scheme, ip, port, "/api/localsend/v2/register", body, None)
            && let Ok(info) = serde_json::from_slice::<LocalSendDeviceInfo>(&bytes)
        {
            return ProbeOutcome::Found(info, scheme);
        }
    }
    ProbeOutcome::HostAlivePortClosed
}

fn write_raw_json_response(stream: &mut TcpStream, status: u16, body: &[u8], keep_alive: bool) -> Result<(), String> {
    let reason = if status == 200 { "OK" } else { "Error" };
    let hdr = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: {}\r\n\r\n",
        body.len(), conn_hdr(keep_alive)
    );
    stream.write_all(hdr.as_bytes()).and_then(|()| stream.write_all(body)).and_then(|()| stream.flush()).map_err(|e| e.to_string())
}

fn write_json_response<T: Serialize>(stream: &mut TcpStream, status: u16, value: &T, keep_alive: bool) -> Result<(), String> {
    write_raw_json_response(stream, status, &serde_json::to_vec(value).map_err(|e| e.to_string())?, keep_alive)
}

fn write_binary_response(stream: &mut TcpStream, mime: &str, bytes: &[u8], keep_alive: bool) -> Result<(), String> {
    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: max-age=3600\r\nConnection: {}\r\n\r\n",
        bytes.len(), conn_hdr(keep_alive)
    );
    stream.write_all(hdr.as_bytes()).and_then(|()| stream.write_all(bytes)).and_then(|()| stream.flush()).map_err(|e| e.to_string())
}

fn write_json_error(stream: &mut TcpStream, status: u16, message: &str) -> Result<(), String> {
    write_json_error_code(stream, status, "", message)
}

fn write_json_error_code(stream: &mut TcpStream, status: u16, code: &str, message: &str) -> Result<(), String> {
    let body = if code.is_empty() { serde_json::json!({ "message": message }) } else { serde_json::json!({ "message": message, "code": code }) };
    write_json_response(stream, status, &body, false)
}

fn write_status_empty(stream: &mut TcpStream, status: u16, reason: &str) -> Result<(), String> {
    let hdr = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    stream.write_all(hdr.as_bytes()).and_then(|()| stream.flush()).map_err(|e| e.to_string())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = u8::from(a.len() != b.len());
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

fn authorize_request(state: &Arc<RwLock<HubRuntimeState>>, headers: &HashMap<String, String>, query: &HashMap<String, String>, expected_fp: Option<&str>) -> Option<String> {
    let tok = headers.get("x-wallpull-token").or_else(|| query.get("authToken")).map(|s| s.trim()).unwrap_or("");
    if tok.len() < 16 { return None; }
    let g = state.read().ok()?;
    let matches = |t: &TrustedLanPeer| !t.incoming_token.is_empty() && constant_time_eq(t.incoming_token.as_bytes(), tok.as_bytes());
    if let Some(fp) = expected_fp {
        return g.trusted_peers.get(fp).filter(|t| matches(t)).map(|t| t.fingerprint.clone());
    }
    g.trusted_peers.values().find(|t| matches(t)).map(|t| t.fingerprint.clone())
}

fn parse_query_params(raw: &str) -> HashMap<String, String> {
    raw.split('&').filter(|p| !p.is_empty()).map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (urlencoding::decode(k).map(|s| s.into_owned()).unwrap_or_else(|_| k.to_string()),
         urlencoding::decode(v).map(|s| s.into_owned()).unwrap_or_else(|_| v.to_string()))
    }).collect()
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn sanitize_incoming_filename(raw: &str) -> String {
    let base = Path::new(raw).file_name().and_then(|s| s.to_str()).unwrap_or("wallpull_item.bin");
    let cleaned: String = base.chars().map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() { return "wallpull_item.bin".to_string(); }
    let p = Path::new(trimmed);
    let mut stem: String = p.file_stem().and_then(|s| s.to_str()).unwrap_or("wallpull_item").trim().trim_end_matches(['.', ' ']).chars().take(64).collect();
    if stem.is_empty() { stem = "wallpull_item".to_string(); }
    if is_windows_reserved_name(&stem) { stem = format!("wp_{stem}"); }
    match p.extension().and_then(|e| e.to_str()).map(|e| e.trim().chars().take(12).collect::<String>()).filter(|e| !e.is_empty()) {
        Some(e) => format!("{stem}.{e}"),
        None => stem,
    }
}

pub fn mime_for_path(path: &Path, media_type: &str) -> String {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png", Some("jpg" | "jpeg") => "image/jpeg", Some("webp") => "image/webp",
        Some("gif") => "image/gif", Some("bmp") => "image/bmp", Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm", Some("mov") => "video/quicktime",
        _ if media_type == "video" => "video/mp4", _ => "application/octet-stream",
    }.to_string()
}

fn clean_alias(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() { "WallPull PC".to_string() } else { t.chars().take(48).collect() }
}

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }
fn generate_token() -> String { hex::encode(&next_entropy_bytes()[..12]) }
fn generate_hex_token_32() -> String { hex::encode(&next_entropy_bytes()[..16]) }

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wp_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mk_info(alias: &str, model: &str, dtype: &str, fp: &str, ch: Option<&str>) -> LocalSendDeviceInfo {
        LocalSendDeviceInfo {
            alias: alias.into(), version: "2.1".into(), device_model: Some(model.into()),
            device_type: Some(dtype.into()), fingerprint: fp.into(), port: Some(LOCALSEND_DEFAULT_PORT),
            protocol: Some("http".into()), download: dtype == "desktop", announce: None,
            wallpull_channel: ch.map(String::from),
        }
    }

    fn mk_trust(fp: &str, alias: &str, in_tok: &str, out_tok: &str, ip: &str, port: u16) -> TrustedLanPeer {
        TrustedLanPeer {
            fingerprint: fp.into(), alias: alias.into(), incoming_token: in_tok.into(),
            outgoing_token: out_tok.into(), last_ip: ip.into(), last_port: port,
        }
    }

    fn spawn_test_hub(tmp: &Path, name: &str) -> (Arc<LocalSendHub>, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hub = LocalSendHub::start(true, name, tmp.to_str().unwrap(), false, |_| {});
        hub.state.write().unwrap().port = port;
        let h = hub.clone();
        std::thread::spawn(move || run_http_accept_loop(h, listener));
        (hub, port)
    }

    #[test]
    fn byte_range_parser_handles_bounds() {
        assert_eq!(parse_byte_range("bytes=0-99", 500), Some((0, 99)));
        assert_eq!(parse_byte_range("bytes=100-", 500), Some((100, 499)));
        assert_eq!(parse_byte_range("bytes=-50", 500), Some((450, 499)));
        assert_eq!(parse_byte_range("bytes=500-600", 500), None);
    }

    #[test]
    fn localsend_v2_handshake_and_upload_roundtrip_with_sha256() {
        let tmp_dir = mk_tmp("ls_test");
        let (hub, port) = spawn_test_hub(&tmp_dir, "TestReceiver");
        let payload = vec![0x5Au8; 640 * 1024];
        let pin = hub.state.read().unwrap().pair_pin.clone();
        let peer = LocalSendPeer {
            fingerprint: "receiver-fp".into(), alias: "TestReceiver".into(), device_model: Some("WallPull iPad".into()),
            device_type: Some("mobile".into()), ip: "127.0.0.1".into(), port, protocol: "http".into(),
            download: true, is_wallpull_ipad: true, last_seen_ms: now_ms(), missed_probes: 0,
        };
        let files = vec![OutgoingTransferFile {
            id: "f1".into(), file_name: "hero.png".into(), mime_type: "image/png".into(),
            source: TransferSource::Memory(Arc::new(payload.clone())), wallpull_target: "vault".into(),
            wallpull_kind: "wallpaper".into(), wallpull_title: "Hero".into(), wallpull_resolution: Some("3840 × 2160".into()),
            wallpull_item_id: Some("item-hero".into()), wallpull_has_scene_layers: false, wallpull_content_rating: Some("Everyone".into()),
        }];

        let sender = LocalSendHub::start(true, "TestSender", tmp_dir.to_str().unwrap(), false, |_| {});
        assert!(matches!(sender.send_files_to_peer_with_progress(&peer, &files, |_| {}), Err(SendTransferError::PairingRequired)));
        sender.pair_with_peer(&peer, &pin).unwrap();
        assert!(sender.send_files_to_peer(&peer, &files).unwrap().contains("WallPull"));
        assert!(!tmp_dir.join("LocalSend接收").exists());

        let subdirs: Vec<PathBuf> = fs::read_dir(tmp_dir.join("ImportedWallpapers")).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        assert_eq!(subdirs.len(), 1);
        let dir = &subdirs[0];
        let name = dir.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("99") && name.chars().all(|c| c.is_ascii_digit()));
        let pj: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("project.json")).unwrap()).unwrap();
        assert_eq!(pj["title"], "Hero");
        assert_eq!(pj["file"], "hero.png");
        assert_eq!(fs::read(dir.join("hero.png")).unwrap(), payload);

        hub.stop();
        sender.stop();
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn wallpull_asset_serves_large_206_range_without_truncation() {
        let tmp_dir = mk_tmp("ls_range");
        let asset_path = tmp_dir.join("clip.mp4");
        let raw: Vec<u8> = (0..(720 * 1024)).map(|i| (i % 251) as u8).collect();
        fs::write(&asset_path, &raw).unwrap();
        let preview_path = tmp_dir.join("clip-480p.mp4");
        let prev_raw: Vec<u8> = (0..8192).map(|i| ((i * 3) % 251) as u8).collect();
        fs::write(&preview_path, &prev_raw).unwrap();

        let (hub, port) = spawn_test_hub(&tmp_dir, "Host");
        {
            let mut g = hub.state.write().unwrap();
            g.trusted_peers.insert("client-fp".into(), mk_trust("client-fp", "Client", "test-auth-token-1234567890", "test-out-token-1234567890", "127.0.0.1", port));
            let entry = CatalogEntry {
                id: "item-1".into(), workshop_id: "1".into(), title: "Clip".into(), media_type: "video".into(),
                resolution: Some("1920 × 1080".into()), duration: Some("0:10".into()), file_size: raw.len() as i64,
                color_bucket: None, file_name: "clip.mp4".into(), mime_type: "video/mp4".into(),
                content_rating: "Questionable".into(), has_preview_video: true, has_scene_layers: false,
                asset_count: 1, audio_tracks: Vec::new(), is_favorite: false,
                source_path: asset_path.to_string_lossy().into_owned(),
                asset_paths: vec![asset_path.to_string_lossy().into_owned()],
                preview_path: String::new(), preview_video_path: Some(preview_path.to_string_lossy().into_owned()),
                workshop_directory: String::new(),
            };
            g.catalog_by_id.insert("item-1".into(), entry.clone());
            g.catalog.push(entry);
        }

        let base = format!("http://127.0.0.1:{port}/api/localsend/v2/wallpull");
        assert!(matches!(ureq::get(&format!("{base}/asset?id=item-1")).call(), Err(ureq::Error::Status(401, _))));
        let resp = ureq::get(&format!("{base}/asset?id=item-1")).set("X-WallPull-Token", "test-auth-token-1234567890").set("Range", "bytes=100000-499999").call().unwrap();
        assert_eq!(resp.status(), 206);
        let mut got = Vec::new();
        resp.into_reader().read_to_end(&mut got).unwrap();
        assert_eq!(got, raw[100_000..500_000]);

        let prev_resp = ureq::get(&format!("{base}/preview-video?id=item-1")).set("X-WallPull-Token", "test-auth-token-1234567890").call().unwrap();
        assert_eq!(prev_resp.status(), 200);
        let mut prev_got = Vec::new();
        prev_resp.into_reader().read_to_end(&mut prev_got).unwrap();
        assert_eq!(prev_got, prev_raw);

        hub.stop();
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn wav_pcm16_writer_writes_valid_riff_header_and_base64() {
        let tmp_dir = mk_tmp("wav_test");
        let wav = tmp_dir.join("bgm.wav");
        write_wav_pcm16_from_samples(&wav, 2, 44100, [100i16, -200, 300, -400].into_iter()).unwrap();
        let bytes = fs::read(&wav).unwrap();
        assert_eq!((&bytes[0..4], &bytes[8..12], &bytes[36..40]), (&b"RIFF"[..], &b"WAVE"[..], &b"data"[..]));
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        assert_eq!(encode_base64(b"WallPull"), "V2FsbFB1bGw=");
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn rejects_non_wallpull_localsend_peers_on_channel() {
        let tmp_dir = mk_tmp("ch_test");
        let hub = LocalSendHub::start(true, "Host", tmp_dir.to_str().unwrap(), false, |_| {});
        let generic = mk_info("Desktop-LOCA", "Windows", "desktop", "loca-generic-fp", None);
        assert!(!upsert_peer(&hub.state, generic, "192.168.1.55".into(), None, None, false));
        assert!(hub.peers_snapshot().is_empty());

        let ipad = mk_info("My iPad", "WallPull iPad", "mobile", "wp-ipad-fp", Some(WALLPULL_LAN_CHANNEL));
        assert!(upsert_peer(&hub.state, ipad.clone(), "192.168.1.88".into(), None, None, false));
        hub.state.write().unwrap().trusted_peers.insert("wp-ipad-fp".into(), mk_trust("wp-ipad-fp", "My iPad", "in-tok", "out-tok", "192.168.1.88", LOCALSEND_DEFAULT_PORT));
        assert!(!upsert_peer(&hub.state, ipad.clone(), "192.168.1.250".into(), None, None, false));
        assert_eq!(hub.state.read().unwrap().peers["wp-ipad-fp"].ip, "192.168.1.88");
        hub.state.write().unwrap().peers.remove("wp-ipad-fp");
        assert!(!upsert_peer(&hub.state, ipad.clone(), "192.168.1.250".into(), None, None, false));
        assert!(!hub.state.read().unwrap().peers.contains_key("wp-ipad-fp"));
        assert!(upsert_peer(&hub.state, ipad.clone(), "192.168.1.88".into(), None, None, false));
        assert!(upsert_peer(&hub.state, ipad, "192.168.1.250".into(), None, None, true));
        assert_eq!(hub.state.read().unwrap().peers["wp-ipad-fp"].ip, "192.168.1.250");
        assert_eq!(hub.state.read().unwrap().trusted_peers["wp-ipad-fp"].last_ip, "192.168.1.250");
        assert_ne!(generate_token(), generate_token());
        assert_eq!(sanitize_incoming_filename("CON.png"), "wp_CON.png");
        assert!(hub.peers_snapshot()[0].is_wallpull_ipad);

        let pc2 = mk_info("Other PC", "WallPull Windows", "desktop", "wp-pc2-fp", Some(WALLPULL_LAN_CHANNEL));
        assert!(upsert_peer(&hub.state, pc2, "192.168.1.99".into(), None, None, false));
        assert!(!hub.state.read().unwrap().peers["wp-pc2-fp"].is_wallpull_ipad);

        {
            let mut g = hub.state.write().unwrap();
            let p = g.peers.get_mut("wp-ipad-fp").unwrap();
            p.missed_probes = 3;
            p.last_seen_ms = now_ms().saturating_sub(PEER_HEARTBEAT_STALE_MS + 1000);
        }
        assert_eq!(hub.peers_snapshot().len(), 1);
        hub.state.write().unwrap().peers.get_mut("wp-pc2-fp").unwrap().missed_probes = 2;
        touch_peer_by_ip(&hub.state, "192.168.1.99");
        assert_eq!(hub.state.read().unwrap().peers["wp-pc2-fp"].missed_probes, 0);

        let mut files = HashMap::new();
        files.insert("f1".into(), PendingUploadFile {
            dto: IncomingFileDto { id: "f1".into(), file_name: "a.png".into(), size: 10, file_type: "image/png".into(), sha256: None, preview: None, metadata: None },
            token: "tok".into(), claimed: false,
        });
        hub.state.write().unwrap().sessions.insert("sess-1".into(), UploadSession { sender_alias: "Test".into(), files, temp_paths: Vec::new(), created_at_ms: now_ms() });
        complete_session_file(&hub.state, "sess-1", "f1");
        assert!(!hub.state.read().unwrap().sessions.contains_key("sess-1"));
        assert!(read_bounded_line(&mut std::io::Cursor::new(vec![b'a'; 200]), 128).is_err());

        let lc = TcpListener::bind("127.0.0.1:0").unwrap();
        let cport = lc.local_addr().unwrap().port();
        let ch = std::thread::spawn(move || { let _ = TcpStream::connect(("127.0.0.1", cport)).unwrap().write_all(b"ffffffffffffffff\r\nabc\r\n"); });
        let (mut srv, _) = lc.accept().unwrap();
        assert!(read_small_body(&mut srv, b"", None, true, 1024).is_err());
        let _ = ch.join();

        hub.stop();
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn pair_rate_limit_and_cross_peer_hijack_and_claim_release_work() {
        let tmp_dir = mk_tmp("sec_test");
        let (hub, port) = spawn_test_hub(&tmp_dir, "SecHost");
        {
            let mut g = hub.state.write().unwrap();
            g.pair_pin = "1234".into();
            g.trusted_peers.insert("peer-a".into(), mk_trust("peer-a", "Peer A", "token-peer-a-0123456789abcdef", "out-a", "10.0.0.1", 53417));
            g.trusted_peers.insert("peer-b".into(), mk_trust("peer-b", "Peer B", "token-peer-b-0123456789abcdef", "out-b", "10.0.0.2", 53417));
        }
        let agent = build_lan_agent(Duration::from_secs(2), Duration::from_secs(5));
        let bad_pair = serde_json::to_vec(&serde_json::json!({
            "info": mk_info("Attacker", "WallPull iPad", "mobile", "atk-fp", Some(WALLPULL_LAN_CHANNEL)),
            "pin": "9999", "clientToken": "client-tok-0123456789abcdef",
        })).unwrap();
        for _ in 0..8 {
            assert_eq!(lan_post_json(&agent, "http", Ipv4Addr::LOCALHOST, port, "/api/localsend/v2/wallpull/pair", &bad_pair, None).unwrap().0, 401);
        }
        assert_eq!(lan_post_json(&agent, "http", Ipv4Addr::LOCALHOST, port, "/api/localsend/v2/wallpull/pair", &bad_pair, None).unwrap().0, 429);

        let prep_body = serde_json::to_vec(&serde_json::json!({
            "info": mk_info("Spoofed B", "WallPull iPad", "mobile", "peer-b", Some(WALLPULL_LAN_CHANNEL)),
            "files": { "f1": { "id": "f1", "fileName": "test.png", "size": 4, "fileType": "image/png", "sha256": "0".repeat(64) } },
        })).unwrap();
        let (prep_st, prep_bytes) = lan_post_json(&agent, "http", Ipv4Addr::LOCALHOST, port, "/api/localsend/v2/prepare-upload", &prep_body, Some("token-peer-a-0123456789abcdef")).unwrap();
        assert_eq!(prep_st, 200);
        assert_eq!(hub.state.read().unwrap().trusted_peers["peer-b"].last_ip, "10.0.0.2");

        let v: serde_json::Value = serde_json::from_slice(&prep_bytes).unwrap();
        let up_url = format!("http://127.0.0.1:{port}/api/localsend/v2/upload?sessionId={}&fileId=f1&token={}", v["sessionId"].as_str().unwrap(), v["files"]["f1"].as_str().unwrap());
        for _ in 0..2 {
            let err = agent.post(&up_url).set("X-WallPull-Token", "token-peer-a-0123456789abcdef").set("Content-Length", "4").send_bytes(b"abcd");
            assert!(matches!(err, Err(ureq::Error::Status(422, _))));
        }
        hub.stop();
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
