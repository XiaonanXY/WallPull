#![cfg_attr(not(test), windows_subsystem = "windows")]

mod actions;
mod boss_curtain;
mod boss_key;
mod bridge;
mod clipboard;
mod duplicates;
mod image_capture;
mod live_scene;
mod localsend;
mod media;
mod models;
mod pkg;
mod process_runner;
mod scanner;
mod scene_card_cache;
mod scene_preview;
mod scene_studio;
mod settings;
mod tex;
mod tray;
mod tray_actions;
mod tray_menu;
mod updater;
mod upscaler;
mod we_bridge;
mod window;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

#[used]
#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
pub static NvOptimusEnablement: u32 = 0x0000_0001;

#[used]
#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
pub static AmdPowerXpressRequestHighPerformance: i32 = 1;

fn run_bench_studio(target: &str) -> Result<(), String> {
    let input = PathBuf::from(target);
    let scene_pkg = if input.is_dir() {
        input.join("scene.pkg")
    } else {
        input
    };
    if !scene_pkg.is_file() {
        return Err(format!("找不到 scene.pkg：{}", scene_pkg.display()));
    }

    let t0 = Instant::now();
    let session = scene_studio::open_studio_session(&scene_pkg)
        .ok_or_else(|| "open_studio_session 返回 None".to_string())?;
    let open_ms = t0.elapsed().as_millis();

    let default_set: HashSet<usize> = session
        .manifest
        .layers
        .iter()
        .filter(|l| l.default_visible)
        .map(|l| l.index)
        .collect();
    let tmp_dir = std::env::temp_dir();
    let p1 = tmp_dir.join(format!("wallpull_bench_1_{}.png", std::process::id()));
    let p2 = tmp_dir.join(format!("wallpull_bench_2_{}.png", std::process::id()));

    let t1 = Instant::now();
    let r1 = session.render_subset_to_png(&p1, &default_set, 1920, true, false)?;
    let preview_ms = t1.elapsed().as_millis();

    let mut toggle_set: HashSet<usize> = session
        .manifest
        .layers
        .iter()
        .take((session.manifest.layers.len() / 2).max(1))
        .map(|l| l.index)
        .collect();
    if toggle_set.is_empty() && !session.manifest.layers.is_empty() {
        toggle_set.insert(0);
    }
    let t2 = Instant::now();
    let r2 = session.render_subset_to_png(&p2, &toggle_set, 1440, true, false)?;
    let subset_ms = t2.elapsed().as_millis();

    let _ = std::fs::remove_file(&p1);
    let _ = std::fs::remove_file(&p2);

    println!(
        "BENCH_STUDIO_OK open_ms={open_ms} preview_ms={preview_ms} preview_dim={}x{} has_pixels={} layers={} groups={} subset_ms={subset_ms} subset_dim={}x{} subset_pixels={}",
        r1.width,
        r1.height,
        r1.has_pixels,
        session.manifest.layers.len(),
        session.manifest.groups.len(),
        r2.width,
        r2.height,
        r2.has_pixels
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--render-live-scene-pool") {
        if let Err(e) = scene_preview::render_live_pool(std::io::stdin(), std::io::stdout().lock()) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--render-live-scene") {
        let res = args.get(2).ok_or_else(|| "缺少壁纸项目目录。".to_owned()).and_then(|dir| {
            let (mut assets, mut props, mut max_edge, mut idx) = (None, None, 0u32, 3);
            while idx < args.len() {
                if args[idx] == "--props-file" && let Some(p) = args.get(idx + 1) {
                    props = Some(Path::new(p));
                    idx += 2;
                    continue;
                } else if args[idx] == "--max-edge" && let Some(v) = args.get(idx + 1) {
                    if let Ok(parsed) = v.parse::<u32>() && parsed > 0 {
                        max_edge = parsed;
                    }
                    idx += 2;
                    continue;
                } else if assets.is_none() {
                    assets = Some(Path::new(&args[idx]));
                }
                idx += 1;
            }
            scene_preview::render_live_frames(Path::new(dir), assets, props, max_edge, std::io::stdin().lock(), std::io::stdout().lock())
        });
        if let Err(e) = res { eprintln!("{e}"); std::process::exit(1); }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--record-live-scene") {
        let res = args.get(2).ok_or_else(|| "缺少壁纸项目目录。".to_owned()).and_then(|dir| {
            let (mut assets, mut props, mut idx) = (None, None, 3);
            let (mut max_width, mut max_height, mut fps, mut total_frames, mut warmup_frames, mut flip_vertical) = (1920u32, 1080u32, 60u32, 360u32, 60u32, true);
            while idx < args.len() {
                match args[idx].as_str() {
                    "--assets" if idx + 1 < args.len() => { assets = Some(Path::new(&args[idx + 1])); idx += 2; }
                    "--props-file" if idx + 1 < args.len() => { props = Some(Path::new(&args[idx + 1])); idx += 2; }
                    "--width" if idx + 1 < args.len() => { max_width = args[idx + 1].parse().unwrap_or(1920); idx += 2; }
                    "--height" if idx + 1 < args.len() => { max_height = args[idx + 1].parse().unwrap_or(1080); idx += 2; }
                    "--fps" if idx + 1 < args.len() => { fps = args[idx + 1].parse().unwrap_or(60); idx += 2; }
                    "--frames" if idx + 1 < args.len() => { total_frames = args[idx + 1].parse().unwrap_or(360); idx += 2; }
                    "--warmup" if idx + 1 < args.len() => { warmup_frames = args[idx + 1].parse().unwrap_or(60); idx += 2; }
                    "--no-flip" => { flip_vertical = false; idx += 1; }
                    _ => { idx += 1; }
                }
            }
            scene_preview::record_scene_frames(
                Path::new(dir), assets, props,
                scene_preview::RecordSceneSpec { max_width, max_height, fps, total_frames, warmup_frames, flip_vertical },
                std::io::stdout().lock(),
            )
        });
        if let Err(e) = res { eprintln!("{e}"); std::process::exit(1); }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--bench-studio") {
        let Some(target) = args.get(pos + 1) else {
            eprintln!("Usage: WallPull --bench-studio <workshop_dir_or_scene_pkg>");
            std::process::exit(1);
        };
        if let Err(err) = run_bench_studio(target) {
            eprintln!("BENCH_STUDIO_ERR: {err}");
            std::process::exit(1);
        }
        return;
    }

    let self_test = args.iter().any(|a| a == "--self-test");
    if !self_test {
        updater::cleanup_old_exe_on_startup();
    }
    // SAFETY: Initialize COM STA on main thread and only uninitialize if initialization succeeded.
    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();

    if let Err(err) = window::run_app(self_test) {
        eprintln!("WallPull failed to start: {err}");
    }

    if com_ok {
        unsafe {
            CoUninitialize();
        }
    }
}
