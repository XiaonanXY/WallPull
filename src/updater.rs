use crate::actions::{extract_release_tag_from_location, is_newer_version};
use crate::process_runner::CANCELLED_ERR;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const LATEST_WEB: &str = "https://github.com/XiaonanXY/WallPull/releases/latest";
const LATEST_API: &str = "https://api.github.com/repos/XiaonanXY/WallPull/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/XiaonanXY/WallPull/releases";
const DOWNLOAD_BASE: &str = "https://github.com/XiaonanXY/WallPull/releases/download";
const MIN_EXE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_EXE_BYTES: u64 = 256 * 1024 * 1024;
const TRUSTED_GITHUB_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReleaseInfo {
    pub has_update: bool,
    pub current_version: String,
    pub latest_tag: String,
    pub html_url: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub asset_size: Option<u64>,
    pub sha256_url: Option<String>,
    pub can_self_replace: bool,
    pub cannot_replace_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub stage: String,
    pub message: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: Option<f64>,
    pub bytes_per_second: u64,
}

fn is_old_backup_exe_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "wallpull.old.exe" || (lower.starts_with("wallpull.old.") && lower.ends_with(".exe"))
}

/// Removes leftover `WallPull.old*.exe` backups left by prior atomic self-updates.
pub fn cleanup_old_exe_on_startup() {
    let Ok(cur) = std::env::current_exe() else { return };
    let Some(dir) = cur.parent() else { return };
    let targets: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| is_old_backup_exe_name(e.file_name().to_str()?).then(|| e.path()))
        .collect();
    if targets.is_empty() { return; }
    std::thread::spawn(move || {
        for old in targets {
            for _ in 0..12 {
                if fs::remove_file(&old).is_ok() || !old.exists() { break; }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    });
}

fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return None; }
    let chosen = if trimmed.contains('=') {
        let mut https_val = None;
        let mut http_val = None;
        for part in trimmed.split(';').map(str::trim) {
            if let Some((k, v)) = part.split_once('=') {
                let v = v.trim();
                if v.is_empty() { continue; }
                if k.trim().eq_ignore_ascii_case("https") { https_val = Some(v); }
                else if k.trim().eq_ignore_ascii_case("http") { http_val = Some(v); }
            }
        }
        https_val.or(http_val)?
    } else {
        trimmed
    };
    if chosen.contains("://") { Some(chosen.to_string()) } else { Some(format!("http://{chosen}")) }
}

pub(crate) fn detect_system_proxy() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(val) = std::env::var(key) && !val.trim().is_empty() { return Some(val.trim().to_string()); }
    }
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings").ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").unwrap_or(0);
    if enabled == 0 { return None; }
    let server: String = key.get_value("ProxyServer").ok()?;
    parse_windows_proxy_server(&server)
}

/// Reads the Windows `ProxyServer` value even when `ProxyEnable == 0`, used strictly as a
/// last-resort fallback for local proxy clients if direct connections fail.
pub(crate) fn detect_inactive_registry_proxy() -> Option<String> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings").ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").unwrap_or(0);
    if enabled != 0 { return None; }
    let server: String = key.get_value("ProxyServer").ok()?;
    parse_windows_proxy_server(&server)
}

fn build_agent(timeout: Duration, redirects: u32) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(timeout).redirects(redirects);
    if let Some(proxy_url) = detect_system_proxy() && let Ok(proxy) = ureq::Proxy::new(&proxy_url) {
        b = b.proxy(proxy);
    }
    b.build()
}

pub fn is_trusted_github_url(raw: &str) -> bool {
    let Some(rest) = raw.trim().strip_prefix("https://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') { return false; }
    let host = match authority.split_once(':') {
        Some((h, "443")) => h,
        Some(_) => return false,
        None => authority,
    };
    TRUSTED_GITHUB_HOSTS.iter().any(|allowed| host.eq_ignore_ascii_case(allowed))
}

fn resolve_and_verify_redirect_hop(current_url: &str, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err("跳转缺少 Location 地址，已中止更新。".into());
    }
    let next = if loc.starts_with('/') {
        let rest = current_url.strip_prefix("https://").ok_or_else(|| "当前地址不受信任。".to_string())?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        format!("https://{authority}{loc}")
    } else {
        loc.to_string()
    };
    if !is_trusted_github_url(&next) {
        return Err("下载跳转到了不受信任的外部域名，已中止更新。".into());
    }
    Ok(next)
}

fn fetch_trusted_github(
    agent_no_redir: &ureq::Agent,
    head: bool,
    start_url: &str,
    ua: &str,
    max_hops: usize,
) -> Result<ureq::Response, String> {
    if !is_trusted_github_url(start_url) {
        return Err("更新下载地址不在受信任的 GitHub 官方域名范围内，已中止更新。".into());
    }
    let mut url = start_url.to_string();
    for _ in 0..max_hops {
        let req = if head { agent_no_redir.head(&url) } else { agent_no_redir.get(&url) };
        let resp = req
            .set("User-Agent", ua)
            .call()
            .map_err(|e| format!("连接 GitHub 失败，请检查网络或代理设置：{e}"))?;
        if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
            url = resolve_and_verify_redirect_hop(&url, resp.header("location").unwrap_or(""))?;
            continue;
        }
        if !(200..300).contains(&resp.status()) {
            return Err(format!("GitHub 返回异常状态码 {}。", resp.status()));
        }
        return Ok(resp);
    }
    Err("更新下载跳转次数过多，已中止更新。".into())
}

fn check_self_replace_capability() -> (bool, Option<String>) {
    let Ok(exe) = std::env::current_exe() else { return (false, Some("无法定位当前程序路径，请前往 GitHub 手动下载更新。".into())); };
    let Some(dir) = exe.parent() else { return (false, Some("当前程序目录不可写，请前往 GitHub 手动下载更新。".into())); };
    let probe = dir.join(format!(".wallpull_upd_probe_{}.tmp", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(f) => { drop(f); let _ = fs::remove_file(&probe); (true, None) }
        Err(_) => (false, Some("当前程序所在目录没有写入权限，可移至普通文件夹后使用云更新，或点击前往 GitHub 手动下载。".into())),
    }
}

fn parse_sha256_text(text: &str) -> Option<String> {
    let token = text.split_whitespace().next()?.trim();
    (token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())).then(|| token.to_ascii_lowercase())
}

#[derive(Default)]
struct PickedWindowsAssets {
    asset_name: Option<String>,
    download_url: Option<String>,
    asset_size: Option<u64>,
    sha256_url: Option<String>,
}

fn pick_windows_assets(assets: &[serde_json::Value]) -> PickedWindowsAssets {
    let mut best_exe: Option<(i32, String, String, Option<u64>)> = None;
    for a in assets {
        let Some(name) = a.get("name").and_then(|v| v.as_str()).map(str::trim) else { continue };
        let Some(url) = a.get("browser_download_url").and_then(|v| v.as_str()).map(str::trim) else { continue };
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".exe") || lower.contains("arm64") || !is_trusted_github_url(url) { continue; }
        let score = if lower == "wallpull.exe" { 100 } else if lower.contains("wallpull") { 80 } else { 40 };
        let size = a.get("size").and_then(|v| v.as_u64());
        if best_exe.as_ref().is_none_or(|b| score > b.0) {
            best_exe = Some((score, name.to_string(), url.to_string(), size));
        }
    }
    let sha256_url = best_exe.as_ref().and_then(|(_, exe_name, _, _)| {
        let exact = format!("{}.sha256", exe_name.to_ascii_lowercase());
        assets.iter().find_map(|a| {
            let name = a.get("name")?.as_str()?.trim();
            let url = a.get("browser_download_url")?.as_str()?.trim();
            let lower = name.to_ascii_lowercase();
            ((lower == exact || (lower.ends_with(".sha256") && lower.contains(".exe"))) && is_trusted_github_url(url)).then(|| url.to_string())
        })
    });
    match best_exe {
        Some((_, n, u, s)) => PickedWindowsAssets { asset_name: Some(n), download_url: Some(u), asset_size: s, sha256_url },
        None => PickedWindowsAssets::default(),
    }
}

fn probe_web_asset(agent_no_redir: &ureq::Agent, url: &str, ua: &str) -> Option<Option<u64>> {
    fetch_trusted_github(agent_no_redir, true, url, ua, 5)
        .ok()
        .map(|resp| resp.header("content-length").and_then(|v| v.trim().parse::<u64>().ok()))
}

pub fn fetch_latest_release(current_version: &str) -> Result<UpdateReleaseInfo, String> {
    const NO_REL: &str = "暂未在 GitHub Releases 找到已发布版本，请稍后再试。";
    const NET_ERR: &str = "无法连接到 GitHub 检查更新，请检查网络或代理设置后重试。";

    let ua = format!("WallPull/{current_version}");
    let (can_self_replace, cannot_replace_reason) = check_self_replace_capability();
    let no_redir = build_agent(Duration::from_secs(8), 0);

    let (mut tag, mut html_url) = match no_redir.head(LATEST_WEB).set("User-Agent", &ua).call() {
        Ok(resp) if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) => {
            let loc = resp.header("location").unwrap_or("");
            if let Some(pair) = extract_release_tag_from_location(loc) { pair }
            else if loc.trim().split(['?', '#']).next().unwrap_or("").trim_end_matches('/').ends_with("/releases") {
                return Err(NO_REL.to_string());
            } else {
                return Err("GitHub 返回了无法识别的版本跳转地址，请前往发布页查看。".to_string());
            }
        }
        Err(ureq::Error::Status(404, _)) => return Err(NO_REL.to_string()),
        Err(ureq::Error::Transport(_)) => return Err(NET_ERR.to_string()),
        Err(ureq::Error::Status(c, _)) => return Err(format!("检查更新失败（GitHub 返回状态码 {c}），请稍后再试。")),
        _ => return Err(NO_REL.to_string()),
    };

    let (mut notes, mut published_at, mut picked) = (String::new(), None, PickedWindowsAssets::default());
    if is_newer_version(&tag, current_version) {
        let api_agent = build_agent(Duration::from_secs(8), 5);
        if let Ok(resp) = api_agent.get(LATEST_API).set("User-Agent", &ua).set("Accept", "application/vnd.github+json").call()
            && let Ok(body) = resp.into_json::<serde_json::Value>()
            && let Some(api_tag) = body.get("tag_name").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
        {
            tag = api_tag.to_string();
            if let Some(u) = body.get("html_url").and_then(|v| v.as_str()).map(str::trim).filter(|s| s.starts_with("https://")) {
                html_url = u.to_string();
            }
            notes = body.get("body").and_then(|v| v.as_str()).unwrap_or("").trim().chars().take(6000).collect();
            published_at = body.get("published_at").and_then(|v| v.as_str()).map(str::to_string);
            let assets = body.get("assets").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]);
            picked = pick_windows_assets(assets);
        }
        if picked.download_url.is_none() {
            let exe_url = format!("{DOWNLOAD_BASE}/{tag}/WallPull.exe");
            if let Some(sz) = probe_web_asset(&no_redir, &exe_url, &ua) {
                let sha_cand = format!("{DOWNLOAD_BASE}/{tag}/WallPull.exe.sha256");
                let sha256_url = probe_web_asset(&no_redir, &sha_cand, &ua).map(|_| sha_cand);
                picked = PickedWindowsAssets {
                    asset_name: Some("WallPull.exe".into()),
                    download_url: Some(exe_url),
                    asset_size: sz,
                    sha256_url,
                };
            }
        }
    }
    if html_url.is_empty() { html_url = RELEASES_PAGE.to_string(); }
    Ok(UpdateReleaseInfo {
        has_update: is_newer_version(&tag, current_version),
        current_version: current_version.to_string(),
        latest_tag: tag,
        html_url,
        notes,
        published_at,
        asset_name: picked.asset_name,
        download_url: picked.download_url,
        asset_size: picked.asset_size,
        sha256_url: picked.sha256_url,
        can_self_replace,
        cannot_replace_reason,
    })
}

fn atomic_swap_exe(current_exe: &Path, staged_exe: &Path) -> Result<PathBuf, String> {
    let dir = current_exe.parent().ok_or_else(|| "无法定位程序所在目录。".to_string())?;
    let backup = dir.join(format!("WallPull.old.{}.exe", std::process::id()));
    if backup.exists() { let _ = fs::remove_file(&backup); }
    if let Err(e) = fs::rename(current_exe, &backup) {
        let _ = fs::remove_file(staged_exe);
        return Err(format!("无法备份当前程序以执行替换：{e}"));
    }
    if let Err(err) = fs::rename(staged_exe, current_exe) {
        let _ = fs::rename(&backup, current_exe);
        let _ = fs::remove_file(staged_exe);
        return Err(format!("写入新版本程序失败，已自动回滚：{err}"));
    }
    Ok(backup)
}

fn resolve_required_sha256_url(download_url: &str, sha256_url: Option<&str>) -> Result<String, String> {
    let url = sha256_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{download_url}.sha256"));
    if !is_trusted_github_url(&url) {
        return Err("校验文件地址不受信任，已中止更新。".into());
    }
    Ok(url)
}

pub fn download_and_apply_update(
    download_url: &str,
    sha256_url: Option<&str>,
    expected_size: Option<u64>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(UpdateProgress),
) -> Result<PathBuf, String> {
    if !is_trusted_github_url(download_url) {
        return Err("更新下载地址不在受信任的 GitHub 官方域名范围内，已中止更新。".into());
    }
    let required_sha_url = resolve_required_sha256_url(download_url, sha256_url)?;
    let current_exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
    let exe_dir = current_exe.parent().ok_or_else(|| "当前程序目录无效。".to_string())?;
    let staged = exe_dir.join(format!(".WallPull.update.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&staged);

    let no_redir = build_agent(Duration::from_secs(30), 0);
    let ua = format!("WallPull/{}", env!("CARGO_PKG_VERSION"));

    on_progress(UpdateProgress {
        stage: "connecting".into(), message: "正在连接 GitHub Releases 下载服务器…".into(),
        downloaded_bytes: 0, total_bytes: expected_size.unwrap_or(0), percent: Some(0.0), bytes_per_second: 0,
    });

    let resp = fetch_trusted_github(&no_redir, false, download_url, &ua, 8)?;
    let total_bytes = resp.header("content-length").and_then(|v| v.trim().parse::<u64>().ok()).or(expected_size).unwrap_or(0);
    if total_bytes > MAX_EXE_BYTES { return Err("更新文件体积超出安全上限，已中止下载。".into()); }

    let mut reader = resp.into_reader();
    let mut out = File::create(&staged).map_err(|e| format!("无法在程序目录创建临时更新文件（可能缺少写入权限）：{e}"))?;
    let (mut hasher, mut buf, mut downloaded, mut first_two) = (Sha256::new(), vec![0u8; 64 * 1024], 0u64, [0u8; 2]);
    let (started, mut last_emit) = (Instant::now(), Instant::now());

    let download_res: Result<(), String> = (|| {
        loop {
            if cancel.load(Ordering::SeqCst) { return Err(CANCELLED_ERR.to_string()); }
            let n = reader.read(&mut buf).map_err(|e| format!("下载更新流中断：{e}"))?;
            if n == 0 { break; }
            if downloaded < 2 {
                for (idx, &b) in buf[..n].iter().enumerate() {
                    let pos = downloaded as usize + idx;
                    if pos < 2 { first_two[pos] = b; }
                }
            }
            downloaded = downloaded.saturating_add(n as u64);
            if downloaded > MAX_EXE_BYTES { return Err("更新文件体积超出安全上限，已中止下载。".into()); }
            out.write_all(&buf[..n]).map_err(|e| format!("写入更新临时文件失败：{e}"))?;
            hasher.update(&buf[..n]);

            if last_emit.elapsed() >= Duration::from_millis(90) {
                last_emit = Instant::now();
                let secs = started.elapsed().as_secs_f64().max(0.05);
                let bps = (downloaded as f64 / secs) as u64;
                let pct = (total_bytes > 0).then(|| ((downloaded as f64 / total_bytes as f64) * 100.0).min(99.5));
                on_progress(UpdateProgress {
                    stage: "downloading".into(), message: "正在从 GitHub 下载新版本…".into(),
                    downloaded_bytes: downloaded, total_bytes, percent: pct, bytes_per_second: bps,
                });
            }
        }
        out.sync_all().map_err(|e| format!("刷新更新文件到磁盘失败：{e}"))
    })();
    drop(out);

    if let Err(err) = download_res {
        let _ = fs::remove_file(&staged);
        return Err(err);
    }
    if downloaded < MIN_EXE_BYTES || first_two != *b"MZ" {
        let _ = fs::remove_file(&staged);
        return Err("下载的更新包不是有效的 Windows 可执行程序，已自动丢弃。".into());
    }

    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_file(&staged);
        return Err(CANCELLED_ERR.to_string());
    }
    let actual_sha = hex::encode(hasher.finalize());
    on_progress(UpdateProgress {
        stage: "verifying".into(), message: "正在校验 SHA-256 文件完整性…".into(),
        downloaded_bytes: downloaded, total_bytes: downloaded, percent: Some(99.7), bytes_per_second: 0,
    });
    let sha_resp = fetch_trusted_github(&no_redir, false, &required_sha_url, &ua, 8)
        .map_err(|e| { let _ = fs::remove_file(&staged); format!("拉取必填 SHA-256 校验文件失败，已中止替换：{e}") })?;
    let sha_txt = sha_resp.into_string().unwrap_or_default();
    let Some(expected_sha) = parse_sha256_text(&sha_txt) else {
        let _ = fs::remove_file(&staged);
        return Err("GitHub SHA-256 校验文件格式异常，已中止替换。".into());
    };
    if !expected_sha.eq_ignore_ascii_case(&actual_sha) {
        let _ = fs::remove_file(&staged);
        return Err("新版本 SHA-256 完整性校验不匹配，已自动删除损坏文件。".into());
    }

    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_file(&staged);
        return Err(CANCELLED_ERR.to_string());
    }
    on_progress(UpdateProgress {
        stage: "applying".into(), message: "校验通过，正在原地替换并重启 WallPull…".into(),
        downloaded_bytes: downloaded, total_bytes: downloaded, percent: Some(100.0), bytes_per_second: 0,
    });
    atomic_swap_exe(&current_exe, &staged)?;
    Ok(current_exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_github_url_rejects_spoofed_hosts_and_http() {
        assert!(is_trusted_github_url("https://github.com/XiaonanXY/WallPull/releases/download/v1.0.7/WallPull.exe"));
        assert!(is_trusted_github_url("https://objects.githubusercontent.com/github-production-release-asset/abc"));
        assert!(is_trusted_github_url("https://release-assets.githubusercontent.com/file"));
        assert!(!is_trusted_github_url("http://github.com/XiaonanXY/WallPull/releases/download/v1.0.7/WallPull.exe"));
        assert!(!is_trusted_github_url("https://evil-github.com/WallPull.exe"));
        assert!(!is_trusted_github_url("https://github.com.evil.org/WallPull.exe"));
        assert!(!is_trusted_github_url("https://github.com@evil.org/WallPull.exe"));
        assert!(!is_trusted_github_url("https://github.com:8443/WallPull.exe"));
    }

    #[test]
    fn parses_windows_proxy_and_sha256_formats() {
        assert_eq!(parse_windows_proxy_server("127.0.0.1:7897").as_deref(), Some("http://127.0.0.1:7897"));
        assert_eq!(parse_windows_proxy_server("http=127.0.0.1:8080;https=127.0.0.1:8443").as_deref(), Some("http://127.0.0.1:8443"));
        assert_eq!(parse_windows_proxy_server("   "), None);
        let digest = "a".repeat(64);
        assert_eq!(parse_sha256_text(&format!("{digest}  WallPull.exe\r\n")).as_deref(), Some(digest.as_str()));
        assert_eq!(parse_sha256_text("short"), None);
    }

    #[test]
    fn atomic_swap_replaces_and_keeps_backup() {
        let dir = std::env::temp_dir().join(format!("wallpull_upd_swap_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cur = dir.join("WallPull.exe");
        let staged = dir.join(".WallPull.update.tmp");
        fs::write(&cur, b"OLD_BINARY").unwrap();
        fs::write(&staged, b"NEW_BINARY").unwrap();
        let backup = atomic_swap_exe(&cur, &staged).unwrap();
        assert_eq!(fs::read(&cur).unwrap(), b"NEW_BINARY");
        assert_eq!(fs::read(&backup).unwrap(), b"OLD_BINARY");
        assert!(is_old_backup_exe_name(backup.file_name().unwrap().to_str().unwrap()));
        assert!(!staged.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redirect_hop_and_mandatory_sha256_url_are_enforced() {
        assert!(resolve_and_verify_redirect_hop(
            "https://github.com/XiaonanXY/WallPull/releases/download/v1.0.7/WallPull.exe",
            "https://evil.example/WallPull.exe"
        ).is_err());
        assert_eq!(
            resolve_and_verify_redirect_hop(
                "https://github.com/XiaonanXY/WallPull/releases/latest",
                "/XiaonanXY/WallPull/releases/tag/v1.0.8"
            ).unwrap(),
            "https://github.com/XiaonanXY/WallPull/releases/tag/v1.0.8"
        );
        assert_eq!(
            resolve_required_sha256_url("https://github.com/XiaonanXY/WallPull/releases/download/v1.0.7/WallPull.exe", None).unwrap(),
            "https://github.com/XiaonanXY/WallPull/releases/download/v1.0.7/WallPull.exe.sha256"
        );
        assert!(resolve_required_sha256_url(
            "https://github.com/XiaonanXY/WallPull/releases/download/v1.0.7/WallPull.exe",
            Some("https://evil.example/a.sha256")
        ).is_err());
    }
}
