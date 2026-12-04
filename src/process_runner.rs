use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject};
use windows::Win32::System::Threading::WaitForSingleObject;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const CANCELLED_ERR: &str = "__CANCELLED__";
static CHILD_JOB_HANDLE: OnceLock<Option<usize>> = OnceLock::new();

fn global_child_job() -> Option<HANDLE> {
    let raw = *CHILD_JOB_HANDLE.get_or_init(|| unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else { return None };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32).is_err() {
            let _ = CloseHandle(job);
            return None;
        }
        Some(job.0 as usize)
    });
    raw.map(|ptr| HANDLE(ptr as *mut std::ffi::c_void))
}

pub(crate) fn assign_child_to_job(child: &Child) {
    if let Some(job) = global_child_job() {
        // SAFETY: `job` is a valid process-lifetime Job handle and child handle is live.
        unsafe { let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())); }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FfmpegProgressTick { pub out_time_secs: f64, pub total_size_bytes: Option<i64>, pub speed_factor: Option<f64> }

pub fn remove_file_with_retry(path: &Path) {
    for attempt in 0..6 {
        if !path.exists() || fs::remove_file(path).is_ok() { return; }
        if attempt < 5 { std::thread::sleep(Duration::from_millis(35)); }
    }
}

pub fn os_args<I: IntoIterator<Item = S>, S: AsRef<OsStr>>(items: I) -> Vec<OsString> {
    items.into_iter().map(|s| s.as_ref().to_os_string()).collect()
}

fn spawn_hidden(program: &Path, args: &[OsString], dir: Option<&Path>, stdout: Stdio, stderr: Stdio) -> Result<(Child, String), String> {
    let tool = program.file_name().and_then(|n| n.to_str()).unwrap_or("外部工具").to_string();
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW).args(args).stdin(Stdio::null()).stdout(stdout).stderr(stderr);
    if let Some(d) = dir { cmd.current_dir(d); }
    let child = cmd.spawn().map_err(|e| format!("启动 {tool} 失败：{e}"))?;
    assign_child_to_job(&child);
    Ok((child, tool))
}

/// Event-driven Win32 `WaitForSingleObject` child monitor (zero 25ms busy-spin, instant exit wakeup).
fn wait_monitored<F: FnMut()>(child: &mut Child, tool: &str, timeout: Duration, cancel: Option<&AtomicBool>, poll_slice_ms: u32, mut on_poll: F) -> Result<ExitStatus, String> {
    let (start, handle) = (Instant::now(), HANDLE(child.as_raw_handle()));
    loop {
        on_poll();
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            let _ = child.kill(); let _ = child.wait();
            return Err(CANCELLED_ERR.into());
        }
        let elapsed = start.elapsed();
        if elapsed >= timeout {
            let _ = child.kill(); let _ = child.wait();
            return Err(format!("{tool} 执行超时。"));
        }
        let rem_ms = timeout.saturating_sub(elapsed).as_millis().min(u32::MAX as u128) as u32;
        let wait_ms = if poll_slice_ms > 0 { rem_ms.min(poll_slice_ms) } else { rem_ms };
        // SAFETY: `handle` is borrowed from `child` which remains alive and unwaited during the call.
        if unsafe { WaitForSingleObject(handle, wait_ms) } == WAIT_OBJECT_0 {
            return child.wait().map_err(|e| format!("等待 {tool} 失败：{e}"));
        }
    }
}

fn parse_out_time_hms(raw: &str) -> Option<f64> {
    let mut p = raw.trim().split(':');
    let (h, m, s): (f64, f64, f64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    Some((h * 3600.0 + m * 60.0 + s).max(0.0))
}

pub fn run_ffmpeg_progress<F: FnMut(FfmpegProgressTick)>(program: &Path, args: &[OsString], current_dir: Option<&Path>, timeout: Duration, cancel: Option<&AtomicBool>, mut on_tick: F) -> Result<bool, String> {
    let mut full_args = os_args(["-nostats", "-progress", "pipe:1"]);
    full_args.extend(args.iter().cloned());
    let (mut child, tool) = spawn_hidden(program, &full_args, current_dir, Stdio::piped(), Stdio::null())?;
    let stdout_pipe = child.stdout.take();
    let (tx, rx) = mpsc::channel::<FfmpegProgressTick>();
    let reader = std::thread::spawn(move || {
        let Some(pipe) = stdout_pipe else { return };
        let (mut cur, mut saw_us) = (FfmpegProgressTick::default(), false);
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            let Some((k, v)) = line.trim().split_once('=') else { continue };
            match k {
                "out_time_us" => if let Ok(us) = v.trim().parse::<f64>() { cur.out_time_secs = (us / 1e6).max(0.0); saw_us = true; },
                "out_time_ms" if !saw_us => if let Ok(us) = v.trim().parse::<f64>() { cur.out_time_secs = (us / 1e6).max(0.0); },
                "out_time" if !saw_us => if let Some(s) = parse_out_time_hms(v) { cur.out_time_secs = s; },
                "total_size" => if let Ok(sz) = v.trim().parse::<i64>() && sz > 0 { cur.total_size_bytes = Some(sz); },
                "speed" => if let Ok(sp) = v.trim().trim_end_matches('x').parse::<f64>() && sp > 0.0 { cur.speed_factor = Some(sp); },
                "progress" => { let _ = tx.send(cur); saw_us = false; if v.trim() == "end" { break; } }
                _ => {}
            }
        }
    });
    let (mut last_emit, mut latest) = (None::<Instant>, None::<FfmpegProgressTick>);
    let status = wait_monitored(&mut child, &tool, timeout, cancel, 50, || {
        while let Ok(t) = rx.try_recv() { latest = Some(t); }
        if let Some(tick) = latest && last_emit.is_none_or(|t| t.elapsed() >= Duration::from_millis(75)) {
            on_tick(tick); latest = None; last_emit = Some(Instant::now());
        }
    })?;
    let _ = reader.join();
    while let Ok(t) = rx.try_recv() { latest = Some(t); }
    if let Some(tick) = latest { on_tick(tick); }
    Ok(status.success())
}

pub fn run_status(program: &Path, args: &[OsString], current_dir: Option<&Path>, timeout: Duration, cancel: Option<&AtomicBool>) -> Result<bool, String> {
    let (mut child, tool) = spawn_hidden(program, args, current_dir, Stdio::null(), Stdio::null())?;
    Ok(wait_monitored(&mut child, &tool, timeout, cancel, if cancel.is_some() { 50 } else { 0 }, || {})?.success())
}

pub fn run_output(program: &Path, args: &[OsString], current_dir: Option<&Path>, timeout: Duration, cancel: Option<&AtomicBool>) -> Result<Output, String> {
    const MAX_CAPTURE_BYTES: u64 = 4 * 1024 * 1024;
    let (mut child, tool) = spawn_hidden(program, args, current_dir, Stdio::piped(), Stdio::piped())?;
    let spawn_reader = |pipe: Option<Box<dyn Read + Send>>| std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(r) = pipe { let _ = r.take(MAX_CAPTURE_BYTES).read_to_end(&mut buf); }
        buf
    });
    let out_t = spawn_reader(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err_t = spawn_reader(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let status = wait_monitored(&mut child, &tool, timeout, cancel, if cancel.is_some() { 50 } else { 0 }, || {})?;
    Ok(Output { status, stdout: out_t.join().unwrap_or_default(), stderr: err_t.join().unwrap_or_default() })
}
