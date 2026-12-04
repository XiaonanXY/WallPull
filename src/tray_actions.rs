use crate::models::WallpaperItem;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEED_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn next_random_seed() -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64);
    nanos ^ SEED_COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0xBF58_476D_1CE4_E5B9)
}

pub fn pick_random_wallpaper<'a>(
    wallpapers: &'a HashMap<String, WallpaperItem>, favorite_ids: &[String], favorites_only: bool, last_id: Option<&str>, seed: u64,
) -> Option<&'a WallpaperItem> {
    let fav_set: HashSet<&str> = favorite_ids.iter().map(String::as_str).collect();
    let mut candidates: Vec<&WallpaperItem> = wallpapers.values().filter(|w| !favorites_only || fav_set.contains(w.id.as_str())).collect();
    if candidates.is_empty() { return None; }
    candidates.sort_by(|a, b| a.id.cmp(&b.id));
    if candidates.len() >= 2 && let Some(prev) = last_id {
        let filtered: Vec<&WallpaperItem> = candidates.iter().copied().filter(|w| w.id != prev).collect();
        if !filtered.is_empty() { candidates = filtered; }
    }
    Some(candidates[(seed as usize) % candidates.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_item(id: &str) -> WallpaperItem {
        WallpaperItem {
            id: id.into(), workshop_id: id.into(), title: format!("Title {id}"), item_type: "image".into(),
            preview_path: String::new(), source_path: String::new(), workshop_directory: String::new(),
            original_type: "image".into(), resolution: Some("1920x1080".into()), duration: None, file_size: 100,
            asset_paths: None, has_preview: false, preview_video_path: None, folder_size: 100,
            audio_paths: None, color_bucket: None, visual_fingerprint: None, subscribed_at: 0,
        }
    }

    #[test]
    fn random_picker_handles_empty_last_id_favorites_and_singleton() {
        assert!(pick_random_wallpaper(&HashMap::new(), &[], false, None, 0).is_none());
        let map = HashMap::from([("a".into(), fake_item("a")), ("b".into(), fake_item("b"))]);
        for seed in 0..8 { assert_eq!(pick_random_wallpaper(&map, &[], false, Some("a"), seed).unwrap().id, "b"); }
        let favs = vec!["b".to_string()];
        for seed in 0..5 { assert_eq!(pick_random_wallpaper(&map, &favs, true, None, seed).unwrap().id, "b"); }
        assert!(pick_random_wallpaper(&map, &[], true, None, 0).is_none());
        let single = HashMap::from([("only".into(), fake_item("only"))]);
        assert_eq!(pick_random_wallpaper(&single, &[], false, Some("only"), 3).unwrap().id, "only");
    }
}
