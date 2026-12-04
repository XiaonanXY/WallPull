use crate::models::{
    CachedVisualFingerprint, DuplicateGroupMemberPayload, DuplicateGroupPayload, WallpaperItem,
    WallpaperPayloadItem, canonical_path_key, parse_pixel_count,
};
use image::{DynamicImage, imageops::FilterType};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_COLOR_DIST_SQ: f32 = 42.0 * 42.0;
const MIH_BANDS: [(u32, u64); 9] = [(0, 0x7F), (7, 0x7F), (14, 0x7F), (21, 0x7F), (28, 0x7F), (35, 0x7F), (42, 0x7F), (49, 0x7F), (56, 0xFF)];

#[derive(Clone)]
struct VisualFingerprint<'a> {
    item: &'a WallpaperItem, d_hash: u64, a_hash: u64,
    mean_r: f32, mean_g: f32, mean_b: f32, luma_range: u8, exact_digest: Option<String>, pixel_count: i64,
}

pub struct DuplicateScanResult { pub groups: Vec<DuplicateGroupPayload>, pub total_reclaimable_bytes: i64, pub scanned_count: usize }

pub fn analyze_duplicates<F: Fn(&WallpaperItem) -> Option<WallpaperPayloadItem>>(all_items: &[WallpaperItem], build_payload: F) -> DuplicateScanResult {
    let mut by_dir: HashMap<String, &WallpaperItem> = HashMap::with_capacity(all_items.len());
    for item in all_items {
        let dir_key = canonical_path_key(&item.workshop_directory);
        if dir_key.is_empty() { continue; }
        by_dir.entry(format!("{}|{dir_key}", item.workshop_id)).and_modify(|cur| {
            if (parse_pixel_count(item.resolution.as_deref()), effective_size(item)) > (parse_pixel_count(cur.resolution.as_deref()), effective_size(cur)) {
                *cur = item;
            }
        }).or_insert(item);
    }

    let distinct: Vec<&WallpaperItem> = by_dir.into_values().collect();
    let scanned_count = distinct.len();
    if scanned_count < 2 { return DuplicateScanResult { groups: Vec::new(), total_reclaimable_bytes: 0, scanned_count }; }

    let valid: Vec<VisualFingerprint<'_>> = distinct.par_iter().filter_map(|&item| {
        let c = item.visual_fingerprint.clone().or_else(|| compute_fingerprint_only(item))?;
        Some(VisualFingerprint {
            item, d_hash: c.d_hash, a_hash: c.a_hash, mean_r: c.mean_r, mean_g: c.mean_g, mean_b: c.mean_b,
            luma_range: c.luma_range, exact_digest: c.exact_digest, pixel_count: parse_pixel_count(item.resolution.as_deref()),
        })
    }).collect();
    if valid.len() < 2 { return DuplicateScanResult { groups: Vec::new(), total_reclaimable_bytes: 0, scanned_count }; }

    let mut parent: Vec<usize> = (0..valid.len()).collect();

    // Stage 1: O(N) exact-file bucketing + parallel Rayon full SHA-256 only for collision buckets.
    let mut exact_buckets: HashMap<(i64, &str), Vec<usize>> = HashMap::new();
    for (idx, fp) in valid.iter().enumerate() {
        if fp.item.file_size > 0 && let Some(dig) = fp.exact_digest.as_deref() {
            exact_buckets.entry((fp.item.file_size, dig)).or_default().push(idx);
        }
    }
    let exact_paths: Vec<&str> = exact_buckets.values().filter(|b| b.len() >= 2)
        .flat_map(|b| b.iter().map(|&i| valid[i].item.source_path.as_str())).collect::<HashSet<_>>().into_iter().collect();
    let full_hashes: HashMap<&str, Option<String>> = exact_paths.par_iter().map(|&p| (p, try_full_sha256(Path::new(p)))).collect();

    for bucket in exact_buckets.values().filter(|b| b.len() >= 2) {
        let mut by_full: HashMap<&str, usize> = HashMap::new();
        for &idx in bucket {
            if let Some(Some(hash)) = full_hashes.get(valid[idx].item.source_path.as_str()) {
                if let Some(&first) = by_full.get(hash.as_str()) { uf_union(&mut parent, first, idx); }
                else { by_full.insert(hash.as_str(), idx); }
            }
        }
    }

    // Stage 2: Lossless 9-band Multi-Index Hashing (MIH) on 64-bit d_hash (pigeonhole guarantees 100% recall for popcount <= 8).
    let mut tables: [Vec<Vec<usize>>; 9] = std::array::from_fn(|b| vec![Vec::new(); if b == 8 { 256 } else { 128 }]);
    for (idx, fp) in valid.iter().enumerate() {
        if fp.luma_range < 14 { continue; }
        for (band_idx, &(shift, mask)) in MIH_BANDS.iter().enumerate() {
            let slot = ((fp.d_hash >> shift) & mask) as usize;
            for &other in &tables[band_idx][slot] {
                if uf_find(&mut parent, idx) != uf_find(&mut parent, other) && is_perceptual_match(&valid[idx], &valid[other]) {
                    uf_union(&mut parent, other, idx);
                }
            }
            tables[band_idx][slot].push(idx);
        }
    }

    let mut clusters: HashMap<usize, Vec<&VisualFingerprint<'_>>> = HashMap::new();
    for (i, item) in valid.iter().enumerate() { clusters.entry(uf_find(&mut parent, i)).or_default().push(item); }

    let (mut groups, mut total_reclaimable) = (Vec::new(), 0i64);
    for mut cluster in clusters.into_values().filter(|c| c.len() >= 2) {
        cluster.sort_by_cached_key(|fp| {
            std::cmp::Reverse((fp.pixel_count, fp.item.audio_paths.as_ref().is_some_and(|v| !v.is_empty()), fp.item.file_size, fp.item.folder_size))
        });
        let mut remaining = cluster;
        while remaining.len() >= 2 {
            let anchor = remaining[0];
            let (mut direct_cluster, mut next_remaining) = (vec![anchor], Vec::new());
            for cur in remaining.into_iter().skip(1) {
                if is_exact_match(anchor, cur, &full_hashes) || is_perceptual_match(anchor, cur) { direct_cluster.push(cur); }
                else { next_remaining.push(cur); }
            }
            remaining = next_remaining;
            if direct_cluster.len() < 2 { continue; }
            let (mut members, mut group_reclaimable) = (Vec::with_capacity(direct_cluster.len()), 0i64);
            for cur in &direct_cluster {
                let Some(payload_item) = build_payload(cur.item) else { continue };
                let is_keep = members.is_empty();
                let (sim, reason) = if is_keep { (100, "最高规格 · 推荐保留".to_string()) } else {
                    group_reclaimable += effective_size(cur.item);
                    describe_match(anchor, cur, &full_hashes)
                };
                members.push(DuplicateGroupMemberPayload { item: payload_item, recommended_keep: is_keep, similarity_percent: sim, match_reason: reason });
            }
            if members.len() >= 2 {
                total_reclaimable += group_reclaimable;
                groups.push(DuplicateGroupPayload { group_id: format!("dup-{}", anchor.item.workshop_id), reclaimable_bytes: group_reclaimable, members });
            }
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse((g.reclaimable_bytes, g.members.len())));
    DuplicateScanResult { groups, total_reclaimable_bytes: total_reclaimable, scanned_count }
}

#[inline]
fn effective_size(item: &WallpaperItem) -> i64 { if item.folder_size > 0 { item.folder_size } else { item.file_size } }
fn uf_find(parent: &mut [usize], mut x: usize) -> usize { while parent[x] != x { parent[x] = parent[parent[x]]; x = parent[x]; } x }
#[inline]
fn uf_union(parent: &mut [usize], a: usize, b: usize) { let (ra, rb) = (uf_find(parent, a), uf_find(parent, b)); if ra != rb { parent[rb] = ra; } }

fn is_exact_match(a: &VisualFingerprint<'_>, b: &VisualFingerprint<'_>, full_hashes: &HashMap<&str, Option<String>>) -> bool {
    a.exact_digest.is_some() && a.item.file_size > 0 && a.item.file_size == b.item.file_size && a.exact_digest == b.exact_digest
        && matches!((full_hashes.get(a.item.source_path.as_str()).and_then(Option::as_ref), full_hashes.get(b.item.source_path.as_str()).and_then(Option::as_ref)), (Some(ha), Some(hb)) if ha == hb)
}

#[inline]
fn is_perceptual_match(a: &VisualFingerprint<'_>, b: &VisualFingerprint<'_>) -> bool {
    if a.luma_range < 14 || b.luma_range < 14 || (a.d_hash ^ b.d_hash).count_ones() > 8 || (a.a_hash ^ b.a_hash).count_ones() > 10 { return false; }
    let (dr, dg, db) = (a.mean_r - b.mean_r, a.mean_g - b.mean_g, a.mean_b - b.mean_b);
    dr * dr + dg * dg + db * db < MAX_COLOR_DIST_SQ
}

fn describe_match(anchor: &VisualFingerprint<'_>, cand: &VisualFingerprint<'_>, full_hashes: &HashMap<&str, Option<String>>) -> (i32, String) {
    if is_exact_match(anchor, cand, full_hashes) { return (100, "完全相同源文件".into()); }
    let sim = (100.0 - ((anchor.d_hash ^ cand.d_hash).count_ones() as f64 / 64.0 * 100.0)).round().clamp(0.0, 99.0) as i32;
    let reason = if cand.pixel_count > 0 && anchor.pixel_count > cand.pixel_count { format!("疑似低清晰度版本（{sim}% 相似）") }
        else if anchor.item.item_type != cand.item.item_type { format!("动/静双版本近似（{sim}% 相似）") }
        else { format!("画面高度相似（{sim}%）") };
    (sim, reason)
}

pub fn classify_color_bucket_from_image(img: &DynamicImage) -> String {
    let small = img.resize_exact(16, 16, FilterType::Triangle).to_rgb8();
    let data = small.as_raw();
    let pixel_count = (data.len() / 3).max(1) as f32;
    let mut counts = [("dark", 0.0f32), ("light", 0.0), ("blue", 0.0), ("purple", 0.0), ("green", 0.0), ("warm", 0.0)];
    let (mut total_luma, mut chroma_pixels) = (0.0f32, 0.0f32);
    for rgb in data.as_chunks::<3>().0 {
        let (r, g, b) = (rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let (delta, l) = (max - min, (max + min) * 0.5);
        total_luma += l;
        let denom = if l > 0.5 { 2.0 - max - min } else { max + min };
        let sat = if denom > 0.0 { delta / denom } else { 0.0 };
        if delta < 0.12 || sat < 0.16 {
            if l < 0.28 { counts[0].1 += 1.0; } else if l > 0.78 { counts[1].1 += 1.0; }
            continue;
        }
        chroma_pixels += 1.0;
        let hue = if (max - r).abs() < f32::EPSILON { ((g - b) / delta + if g < b { 6.0 } else { 0.0 }) * 60.0 }
            else if (max - g).abs() < f32::EPSILON { ((b - r) / delta + 2.0) * 60.0 }
            else { ((r - g) / delta + 4.0) * 60.0 };
        let slot = if !(55.0..335.0).contains(&hue) { 5 } else if hue < 168.0 { 4 } else if hue < 252.0 { 2 } else { 3 };
        counts[slot].1 += 1.25;
    }
    let avg_luma = total_luma / pixel_count;
    if chroma_pixels < pixel_count * 0.22 {
        if avg_luma < 0.34 { return "dark".into(); }
        if avg_luma > 0.72 { return "light".into(); }
    }
    counts.into_iter().filter(|(_, v)| *v > 0.0).max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(if avg_luma < 0.4 { "dark" } else { "light" }, |(k, _)| k).into()
}

pub fn build_visual_fingerprint_from_image(img: &DynamicImage, exact_digest: Option<String>) -> CachedVisualFingerprint {
    let small = img.resize_exact(9, 8, FilterType::Triangle).to_rgb8();
    let raw = small.as_raw();
    let (mut luma, mut sum_r, mut sum_g, mut sum_b, mut sum_l, mut min_l, mut max_l) = ([0.0f32; 72], 0.0f32, 0.0, 0.0, 0.0, 255.0f32, 0.0f32);
    for y in 0..8 {
        for x in 0..9 {
            let i = (y * 9 + x) * 3;
            let (r, g, b) = (raw[i] as f32, raw[i + 1] as f32, raw[i + 2] as f32);
            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            luma[y * 9 + x] = lum;
            if x < 8 { sum_r += r; sum_g += g; sum_b += b; sum_l += lum; min_l = min_l.min(lum); max_l = max_l.max(lum); }
        }
    }
    let (mean_l, mut d_hash, mut a_hash) = (sum_l / 64.0, 0u64, 0u64);
    for y in 0..8 {
        for x in 0..8 {
            let (bit, cur) = (1u64 << (y * 8 + x), luma[y * 9 + x]);
            if cur > luma[y * 9 + x + 1] { d_hash |= bit; }
            if cur >= mean_l { a_hash |= bit; }
        }
    }
    CachedVisualFingerprint {
        d_hash, a_hash, mean_r: sum_r / 64.0, mean_g: sum_g / 64.0, mean_b: sum_b / 64.0,
        luma_range: (max_l - min_l).round().clamp(0.0, 255.0) as u8, exact_digest,
    }
}

pub fn compute_visual_profile_from_image(img: &DynamicImage, source_path: Option<&Path>) -> (String, CachedVisualFingerprint) {
    let exact_digest = source_path.filter(|p| p.is_file()).and_then(try_prefix_digest);
    (classify_color_bucket_from_image(img), build_visual_fingerprint_from_image(img, exact_digest))
}

pub fn compute_visual_profile(image_path: &Path, source_path: Option<&Path>) -> Option<(String, CachedVisualFingerprint)> {
    Some(compute_visual_profile_from_image(&image::open(image_path).ok()?, source_path))
}

fn compute_fingerprint_only(item: &WallpaperItem) -> Option<CachedVisualFingerprint> {
    let image_path = if Path::new(&item.preview_path).is_file() { &item.preview_path }
        else if item.item_type == "image" && Path::new(&item.source_path).is_file() { &item.source_path }
        else { return None };
    let img = image::open(image_path).ok()?;
    let exact_digest = Path::new(&item.source_path).is_file().then(|| try_prefix_digest(Path::new(&item.source_path))).flatten();
    Some(build_visual_fingerprint_from_image(&img, exact_digest))
}

fn sha256_file_limit(path: &Path, limit: Option<usize>) -> Option<String> {
    let (mut f, mut buf, mut hasher, mut total) = (File::open(path).ok()?, [0u8; 64 * 1024], Sha256::new(), 0usize);
    loop {
        let want = limit.map_or(buf.len(), |lim| lim.saturating_sub(total).min(buf.len()));
        if want == 0 { break; }
        let n = f.read(&mut buf[..want]).ok()?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
        total += n;
    }
    if limit.is_some() && total == 0 { return None; }
    Some(hex::encode_upper(hasher.finalize()))
}
fn try_full_sha256(path: &Path) -> Option<String> { sha256_file_limit(path, None) }
fn try_prefix_digest(path: &Path) -> Option<String> { sha256_file_limit(path, Some(65536)) }

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn solid_dynamic(r: u8, g: u8, b: u8) -> DynamicImage { DynamicImage::ImageRgba8(RgbaImage::from_pixel(24, 24, Rgba([r, g, b, 255]))) }
    fn mock_item(id: &str, res: &str, fp: CachedVisualFingerprint) -> WallpaperItem {
        WallpaperItem {
            id: id.into(), workshop_id: id.into(), title: id.into(), item_type: "image".into(),
            preview_path: "nonexistent.png".into(), source_path: "nonexistent.png".into(),
            workshop_directory: format!("C:\\ws\\{id}"), original_type: "image".into(), resolution: Some(res.into()),
            duration: None, file_size: 1000, asset_paths: None, has_preview: false, preview_video_path: None,
            folder_size: 2000, audio_paths: None, color_bucket: Some("blue".into()), visual_fingerprint: Some(fp), subscribed_at: 0,
        }
    }
    fn mock_payload(w: &WallpaperItem) -> Option<WallpaperPayloadItem> {
        Some(WallpaperPayloadItem {
            id: w.id.clone(), workshop_id: w.workshop_id.clone(), title: w.title.clone(), item_type: w.item_type.clone(),
            original_type: w.original_type.clone(), preview_url: None, preview_video_url: None, media_url: String::new(),
            asset_urls: Vec::new(), resolution: w.resolution.clone(), duration: None, file_size: w.file_size, folder_size: w.folder_size,
            audio_tracks: Vec::new(), has_audio: false, has_preview: false, has_scene_layers: false, can_run_original: false,
            asset_count: 1, content_rating: "Everyone".into(), tags: Vec::new(), customizable_count: 0,
            is_archived_offline: false, is_slimmable_mp4: false, color_bucket: w.color_bucket.clone(), subscribed_at: w.subscribed_at,
        })
    }

    #[test]
    fn classify_color_buckets_matches_expected_palette() {
        for (rgb, exp) in [((18, 18, 22), "dark"), ((242, 242, 246), "light"), ((128, 128, 128), "light"), ((40, 120, 240), "blue"), ((150, 70, 235), "purple"), ((55, 200, 110), "green"), ((240, 125, 50), "warm")] {
            assert_eq!(classify_color_bucket_from_image(&solid_dynamic(rgb.0, rgb.1, rgb.2)), exp);
        }
    }

    #[test]
    fn analyze_duplicates_reuses_persisted_visual_fingerprint() {
        let fp = CachedVisualFingerprint { d_hash: 0x1234_5678_9abc_def0, a_hash: 0x0fed_cba9_8765_4321, mean_r: 120.0, mean_g: 90.0, mean_b: 200.0, luma_range: 64, exact_digest: None };
        let res = analyze_duplicates(&[mock_item("101", "3840 × 2160", fp.clone()), mock_item("102", "1920 × 1080", fp)], mock_payload);
        assert_eq!((res.groups.len(), res.groups[0].members.len(), res.groups[0].members[0].recommended_keep, res.groups[0].members[0].item.id.as_str()), (1, 2, true, "101"));
    }

    #[test]
    fn transitive_chain_excludes_unrelated_tail_member() {
        let fp = |d| CachedVisualFingerprint { d_hash: d, a_hash: 0, mean_r: 100.0, mean_g: 100.0, mean_b: 100.0, luma_range: 80, exact_digest: None };
        let res = analyze_duplicates(&[mock_item("A", "3840 × 2160", fp(0)), mock_item("B", "2560 × 1440", fp(0b11_1111)), mock_item("C", "1920 × 1080", fp(0b11_1111_1111))], mock_payload);
        assert_eq!(res.groups.len(), 1);
        assert_eq!(res.groups[0].members.iter().map(|m| m.item.id.as_str()).collect::<Vec<_>>(), vec!["A", "B"]);

        let res2 = analyze_duplicates(&[mock_item("A", "3840 × 2160", fp(0)), mock_item("B", "2560 × 1440", fp(0b11_1111)), mock_item("C", "1920 × 1080", fp(0b11_1111_1111)), mock_item("D", "1280 × 720", fp(0b11_1111_1110))], mock_payload);
        let mut sets: Vec<Vec<&str>> = res2.groups.iter().map(|g| g.members.iter().map(|m| m.item.id.as_str()).collect()).collect();
        sets.sort();
        assert_eq!(sets, vec![vec!["A", "B"], vec!["C", "D"]]);
    }

    #[test]
    fn mih_finds_8bit_scattered_match_across_2000_items_fast() {
        let mut items: Vec<WallpaperItem> = (0..2000u64).map(|i| {
            let mut z = i.wrapping_add(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            let h = z ^ (z >> 31);
            mock_item(&format!("w{i}"), "1920 × 1080", CachedVisualFingerprint { d_hash: h, a_hash: h, mean_r: (i % 250) as f32, mean_g: 80.0, mean_b: 120.0, luma_range: 64, exact_digest: None })
        }).collect();
        let base_h = items[0].visual_fingerprint.as_ref().unwrap().d_hash;
        let mask = (1u64 << 0) | (1 << 7) | (1 << 14) | (1 << 21) | (1 << 28) | (1 << 35) | (1 << 42) | (1 << 49);
        items.push(mock_item("w0_dup", "3840 × 2160", CachedVisualFingerprint { d_hash: base_h ^ mask, a_hash: base_h ^ mask, mean_r: 0.0, mean_g: 80.0, mean_b: 120.0, luma_range: 64, exact_digest: None }));
        let res = analyze_duplicates(&items, mock_payload);
        assert!(res.groups.iter().any(|g| { let ids: Vec<&str> = g.members.iter().map(|m| m.item.id.as_str()).collect(); ids.contains(&"w0") && ids.contains(&"w0_dup") }));
    }
}
