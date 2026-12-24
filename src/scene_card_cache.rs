use crate::actions::{LiveSceneRecorderChild, spawn_live_scene_recorder};
use crate::live_scene::scene_properties_path;
use crate::media::{find_executable, sanitize_cache_key};
use crate::models::{WallpaperItem, clean_path_str};
use crate::process_runner::{assign_child_to_job, drain_pipe_bounded};
use crate::settings::cache_root;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CARD_CLIP_MAX_EDGE: u32 = 1024;
const CARD_CLIP_FPS: u32 = 30;
const CARD_CLIP_FRAMES: u32 = 120;
const CARD_CLIP_WARMUP: u32 = 15;
const CARD_CLIP_WORKERS: usize = 2;
const CARD_CLIP_SUFFIX: &str = "-card-v2.mp4";
static TMP_CLIP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn scene_card_clips_dir() -> PathBuf {
    cache_root().join("scene-card-clips")
}

pub fn scene_card_clip_path(workshop_id: &str, workshop_dir: &Path) -> Option<PathBuf> {
    if workshop_id.trim().is_empty() {
        return None;
    }
    let manifest = [workshop_dir.join("scene.pkg"), workshop_dir.join("scene.json")]
        .into_iter()
        .find(|p| p.is_file())?;
    let meta = fs::metadata(&manifest).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let props_sig = scene_properties_path(workshop_id)
        .and_then(|p| fs::metadata(p).ok())
        .map(|pm| {
            let pmtime = pm
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis());
            format!("-p{}-{pmtime}", pm.len())
        })
        .unwrap_or_default();
    Some(scene_card_clips_dir().join(format!(
        "{}-{}-{mtime}{props_sig}{CARD_CLIP_SUFFIX}",
        sanitize_cache_key(workshop_id),
        meta.len()
    )))
}

pub fn existing_scene_card_clip(workshop_id: &str, workshop_dir: &Path) -> Option<String> {
    let path = scene_card_clip_path(workshop_id, workshop_dir)?;
    let meta = fs::metadata(&path).ok()?;
    (meta.is_file() && meta.len() >= 2048).then(|| clean_path_str(&path))
}

pub fn invalidate_scene_card_clip(workshop_id: &str) {
    let prefix = format!("{}-", sanitize_cache_key(workshop_id));
    let Ok(rd) = fs::read_dir(scene_card_clips_dir()) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(&prefix) && name.ends_with(CARD_CLIP_SUFFIX) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn encode_scene_card_clip(
    item: &WallpaperItem,
    dest: &Path,
    ffmpeg: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let Some(parent) = dest.parent() else {
        return Err("无效的卡片视频缓存路径。".to_string());
    };
    fs::create_dir_all(parent).map_err(|e| format!("无法创建卡片缓存目录：{e}"))?;

    let LiveSceneRecorderChild {
        mut worker,
        mut stdout,
        err_buf: _w_err,
        mut err_handle,
        width,
        height,
    } = spawn_live_scene_recorder(
        item,
        CARD_CLIP_MAX_EDGE,
        CARD_CLIP_MAX_EDGE,
        CARD_CLIP_FPS,
        CARD_CLIP_FRAMES,
        CARD_CLIP_WARMUP,
        Duration::from_secs(20),
        cancel,
        "卡片缓存",
    )?;

    let tmp = parent.join(format!(
        ".tmp_{}_{}_{}.mp4",
        std::process::id(),
        TMP_CLIP_SEQ.fetch_add(1, Ordering::Relaxed),
        sanitize_cache_key(&item.workshop_id)
    ));

    let mut ff_cmd = Command::new(ffmpeg);
    ff_cmd
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .arg("-s")
        .arg(format!("{width}x{height}"))
        .arg("-r")
        .arg(CARD_CLIP_FPS.to_string())
        .args([
            "-i", "pipe:0", "-an", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "24",
            "-threads", "2", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
        ])
        .arg(&tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut ff = match ff_cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = worker.kill();
            let _ = worker.wait();
            if let Some(h) = err_handle.take() {
                let _ = h.join();
            }
            return Err(format!("启动 FFmpeg 失败：{e}"));
        }
    };
    assign_child_to_job(&ff);
    let (_ff_err, ff_err_handle) = drain_pipe_bounded(ff.stderr.take(), 2048);

    let frame_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "卡片帧尺寸溢出。".to_string())?;
    let mut frame_buf = vec![0u8; frame_bytes];
    let mut frames_written = 0u32;

    let pipe_res: Result<(), String> = (|| {
        let mut ff_in = ff.stdin.take().ok_or("无法打开 FFmpeg 输入管道。")?;
        for _ in 0..CARD_CLIP_FRAMES {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消".to_string());
            }
            if stdout.read_exact(&mut frame_buf).is_err() {
                break;
            }
            if ff_in.write_all(&frame_buf).is_err() {
                break;
            }
            frames_written += 1;
        }
        let _ = ff_in.flush();
        Ok(())
    })();

    let _ = worker.kill();
    let _ = worker.wait();
    if let Some(h) = err_handle.take() {
        let _ = h.join();
    }
    let ff_ok = ff.wait().is_ok_and(|s| s.success());
    if let Some(h) = ff_err_handle {
        let _ = h.join();
    }

    if pipe_res.is_err()
        || !ff_ok
        || frames_written < 24
        || fs::metadata(&tmp).map_or(true, |m| m.len() < 2048)
    {
        let _ = fs::remove_file(&tmp);
        return Err(pipe_res.err().unwrap_or_else(|| "卡片视频缓存生成失败。".to_string()));
    }

    if fs::rename(&tmp, dest).is_err() {
        let _ = fs::remove_file(dest);
        if let Err(e) = fs::rename(&tmp, dest) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("落盘卡片视频缓存失败：{e}"));
        }
    }
    Ok(())
}

struct ClipQueueState {
    queue: VecDeque<(WallpaperItem, PathBuf)>,
    in_flight: HashSet<String>,
    failed: HashSet<String>,
    stop: bool,
}

pub struct SceneCardClipQueue {
    shared: Arc<(Mutex<ClipQueueState>, Condvar)>,
    cancel: Arc<AtomicBool>,
    workers_started: bool,
}

impl SceneCardClipQueue {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(ClipQueueState {
                    queue: VecDeque::new(),
                    in_flight: HashSet::new(),
                    failed: HashSet::new(),
                    stop: false,
                }),
                Condvar::new(),
            )),
            cancel: Arc::new(AtomicBool::new(false)),
            workers_started: false,
        }
    }

    pub fn ensure_started(&mut self, on_ready: Arc<dyn Fn(String, PathBuf) + Send + Sync>) {
        if self.workers_started {
            return;
        }
        self.workers_started = true;
        for idx in 0..CARD_CLIP_WORKERS {
            let shared = self.shared.clone();
            let cancel = self.cancel.clone();
            let cb = on_ready.clone();
            let _ = std::thread::Builder::new()
                .name(format!("wallpull-card-clip-{idx}"))
                .spawn(move || loop {
                    let job = {
                        let (mtx, cv) = &*shared;
                        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
                        while st.queue.is_empty() && !st.stop {
                            st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                        if st.stop {
                            return;
                        }
                        st.queue.pop_front()
                    };
                    let Some((item, dest)) = job else { continue };
                    let id = item.id.clone();
                    let ok = if dest.is_file() && fs::metadata(&dest).is_ok_and(|m| m.len() >= 2048) {
                        true
                    } else if let Some(ffmpeg) = find_executable("ffmpeg.exe") {
                        encode_scene_card_clip(&item, &dest, &ffmpeg, &cancel).is_ok()
                    } else {
                        false
                    };
                    {
                        let (mtx, _) = &*shared;
                        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
                        st.in_flight.remove(&id);
                        if !ok && !st.stop {
                            st.failed.insert(id.clone());
                        }
                    }
                    if ok && !cancel.load(Ordering::Acquire) {
                        cb(id, dest);
                    }
                });
        }
    }

    pub fn enqueue(&self, item: WallpaperItem, high_priority: bool) {
        if find_executable("ffmpeg.exe").is_none() {
            return;
        }
        let Some(dest) = scene_card_clip_path(&item.workshop_id, Path::new(&item.workshop_directory)) else {
            return;
        };
        if dest.is_file() && fs::metadata(&dest).is_ok_and(|m| m.len() >= 2048) {
            return;
        }
        let (mtx, cv) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        if st.stop || st.failed.contains(&item.id) {
            return;
        }
        if st.in_flight.contains(&item.id) {
            if high_priority
                && let Some(pos) = st.queue.iter().position(|(w, _)| w.id == item.id)
                && pos > 0
                && let Some(entry) = st.queue.remove(pos)
            {
                st.queue.push_front(entry);
            }
            return;
        }
        st.in_flight.insert(item.id.clone());
        if high_priority {
            st.queue.push_front((item, dest));
        } else {
            st.queue.push_back((item, dest));
        }
        cv.notify_one();
    }

    pub fn forget_item(&self, id: &str) {
        let (mtx, _) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        st.failed.remove(id);
    }

    pub fn reset_failures(&self) {
        let (mtx, _) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        st.failed.clear();
    }

    pub fn shutdown(&self) {
        self.cancel.store(true, Ordering::Release);
        let (mtx, cv) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        st.stop = true;
        st.queue.clear();
        cv.notify_all();
    }
}
